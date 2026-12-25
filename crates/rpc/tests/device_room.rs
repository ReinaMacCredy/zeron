#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{
    Request as WsRequest, Response as WsResponse,
};

use zeron_rpc::device_room::{
    CLIENT_CLOSED, CLIENT_GONE, HOST_CLOSED, HOST_OFFLINE, NUDGE_KIND, RELAY_KIND,
};
use zeron_rpc::{
    DeviceFrameHeader, DeviceLink, HostRelay, HostRelayConfig, LinkCache, LinkCacheConfig,
    RpcError, RpcReply, RpcService, StaticToken, TokenError, TokenSource, decode_device_frame,
    device_room_ws_url, encode_device_frame, methods,
};

enum Out {
    Frame(Vec<u8>),
    Close,
}

#[derive(Default)]
struct RelayState {
    nudge_acks: Vec<serde_json::Value>,
    host: Option<mpsc::UnboundedSender<Out>>,
    clients: HashMap<String, mpsc::UnboundedSender<Out>>,
    blackhole_host_bound: bool,
    largest_host_message: usize,
    /// Bytes a second the relay takes from the host: its uplink. 0 is no limit.
    host_uplink: u64,
    dials: usize,
    /// This many of the next clients join a room that never hears them.
    deaf_dials: usize,
    /// Each client loses its socket with its first call after the dial's own check.
    cuts_with_a_call: bool,
    /// The host's socket is dead and the room has not noticed, so the next one takes its place without a word to the
    /// clients (edge/src/device-room.ts, webSocketClose).
    host_lost_unnoticed: bool,
}

struct FakeRelay {
    port: u16,
    state: Arc<Mutex<RelayState>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeRelay {
    async fn start() -> FakeRelay {
        let socket = tokio::net::TcpSocket::new_v4().expect("socket");
        // Left to itself Linux grows this to megabytes, all of it ahead of what `host_uplink` paces.
        socket.set_recv_buffer_size(64 << 10).expect("receive buffer");
        socket.bind("127.0.0.1:0".parse().unwrap()).expect("bind");
        let listener = socket.listen(1024).expect("listen");
        let port = listener.local_addr().expect("addr").port();
        let state = Arc::new(Mutex::new(RelayState::default()));
        let accept_state = state.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(handle_socket(stream, accept_state.clone()));
            }
        });
        FakeRelay { port, state, task }
    }

    fn edge_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn host_connected(&self) -> bool {
        self.state.lock().expect("lock").host.is_some()
    }

    async fn wait_host_connected(&self) {
        wait_until(|| self.host_connected()).await;
    }

    fn set_blackhole_host_bound(&self, on: bool) {
        self.state.lock().expect("lock").blackhole_host_bound = on;
    }

    fn cut_clients(&self) {
        for client in self.state.lock().expect("lock").clients.values() {
            let _ = client.send(Out::Close);
        }
    }

    fn lose_host_unnoticed(&self) {
        let mut st = self.state.lock().expect("lock");
        st.host_lost_unnoticed = true;
        let _ = st.host.as_ref().expect("host connected").send(Out::Close);
    }

    fn nudge(&self, chat_id: &str) {
        self.nudge_receipt(chat_id, None);
    }

    fn nudge_receipt(&self, chat_id: &str, token: Option<&str>) {
        let header = DeviceFrameHeader::new(chat_id, NUDGE_KIND);
        let payload = serde_json::json!({ "chatId": chat_id, "token": token }).to_string();
        let frame = encode_device_frame(&header, payload.as_bytes()).expect("encode nudge");
        let state = self.state.lock().expect("lock");
        state
            .host
            .as_ref()
            .expect("host connected")
            .send(Out::Frame(frame))
            .expect("send");
    }
}

fn relay_error(code: &str) -> Vec<u8> {
    serde_json::json!({ "error": code })
        .to_string()
        .into_bytes()
}

async fn handle_socket(stream: tokio::net::TcpStream, state: Arc<Mutex<RelayState>>) {
    let mut uri = String::new();
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
        max_message_size: Some(1 << 30),
        max_frame_size: Some(1 << 30),
        ..Default::default()
    };
    let ws = match tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        |req: &WsRequest, res: WsResponse| {
            uri = req.uri().to_string();
            Ok(res)
        },
        Some(config),
    )
    .await
    {
            Ok(ws) => ws,
            Err(_) => return,
        };
    let query: HashMap<String, String> = uri
        .split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let is_host = query.get("role").map(String::as_str) == Some("host");
    let conn_id = query
        .get("connId")
        .cloned()
        .unwrap_or_else(|| "anon".into());

    let (mut sink, mut ws_stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Out>();
    let mut deaf = false;
    let mut asked = 0;
    {
        let mut st = state.lock().expect("lock");
        if is_host {
            if let Some(old) = st.host.take() {
                let _ = old.send(Out::Close);
            }
            st.host = Some(tx.clone());
        } else {
            st.dials += 1;
            deaf = st.deaf_dials > 0;
            st.deaf_dials = st.deaf_dials.saturating_sub(1);
            st.clients.insert(conn_id.clone(), tx.clone());
        }
    }

    let writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            match out {
                Out::Frame(bytes) => {
                    if sink.send(WsMessage::Binary(bytes)).await.is_err() {
                        break;
                    }
                }
                Out::Close => {
                    let _ = sink.send(WsMessage::Close(None)).await;
                    break;
                }
            }
        }
    });

    while let Some(message) = ws_stream.next().await {
        let bytes = match message {
            Ok(WsMessage::Binary(bytes)) => bytes,
            Ok(WsMessage::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        };
        let Ok((header, payload)) = decode_device_frame(&bytes) else {
            break;
        };
        let uplink = state.lock().expect("lock").host_uplink;
        if is_host && uplink > 0 {
            tokio::time::sleep(Duration::from_secs_f64(bytes.len() as f64 / uplink as f64)).await;
        }
        let mut st = state.lock().expect("lock");
        if is_host {
            st.largest_host_message = st.largest_host_message.max(bytes.len());
        }
        if !is_host {
            if st.blackhole_host_bound || deaf {
                continue;
            }
            asked += usize::from(header.k == "rpc");
            if st.cuts_with_a_call && asked > 1 {
                let _ = tx.send(Out::Close);
                continue;
            }
            match &st.host {
                Some(host) => {
                    let mut routed = DeviceFrameHeader::new(header.s, header.k);
                    routed.from = Some(conn_id.clone());
                    let _ = host.send(Out::Frame(
                        encode_device_frame(&routed, &payload).expect("encode"),
                    ));
                }
                None => {
                    let bounce = DeviceFrameHeader::new(header.s, RELAY_KIND);
                    let _ = tx.send(Out::Frame(
                        encode_device_frame(&bounce, &relay_error(HOST_OFFLINE)).expect("encode"),
                    ));
                }
            }
            continue;
        }
        if header.k == "nudgeAck" {
            st.nudge_acks
                .push(serde_json::from_slice(&payload).unwrap());
            continue;
        }
        let Some(to) = header.to else { continue };
        match st.clients.get(&to) {
            Some(client) => {
                let stripped = DeviceFrameHeader::new(header.s, header.k);
                let _ = client.send(Out::Frame(
                    encode_device_frame(&stripped, &payload).expect("encode"),
                ));
            }
            None => {
                let bounce = DeviceFrameHeader::new(header.s, RELAY_KIND).with_to(to);
                let _ = tx.send(Out::Frame(
                    encode_device_frame(&bounce, &relay_error(CLIENT_GONE)).expect("encode"),
                ));
            }
        }
    }

    {
        let mut st = state.lock().expect("lock");
        if is_host && st.host_lost_unnoticed {
            st.host_lost_unnoticed = false;
        } else if is_host {
            if st.host.as_ref().is_some_and(|h| h.same_channel(&tx)) {
                st.host = None;
            }
            for client in st.clients.values() {
                let header = DeviceFrameHeader::new("", RELAY_KIND);
                let _ = client.send(Out::Frame(
                    encode_device_frame(&header, &relay_error(HOST_CLOSED)).expect("encode"),
                ));
            }
        } else {
            st.clients.remove(&conn_id);
            if let Some(host) = &st.host {
                let mut header = DeviceFrameHeader::new("", RELAY_KIND);
                header.from = Some(conn_id.clone());
                let _ = host.send(Out::Frame(
                    encode_device_frame(&header, &relay_error(CLIENT_CLOSED)).expect("encode"),
                ));
            }
        }
    }
    writer.abort();
}

struct TestService {
    label: String,
    active_streams: Arc<AtomicUsize>,
}

impl TestService {
    fn new(label: &str) -> Arc<Self> {
        Arc::new(Self {
            label: label.into(),
            active_streams: Arc::new(AtomicUsize::new(0)),
        })
    }
}

struct StreamGuard(Arc<AtomicUsize>);

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Two-byte characters that gzip shrinks by a quarter, so that a big answer stays one on the wire.
fn noise(bytes: usize) -> String {
    let mut state = 1u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        char::from_u32(0x100 + (state >> 22)).unwrap()
    })
    .take(bytes / 2)
    .collect()
}

#[async_trait]
impl RpcService for TestService {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        match method {
            methods::LIST_HARNESSES => Ok(RpcReply::Value(serde_json::json!([]))),
            "Echo" => Ok(RpcReply::Value(
                serde_json::json!({ "host": self.label, "params": params }),
            )),
            "Big" => {
                let bytes = params.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                Ok(RpcReply::Value(serde_json::json!(noise(bytes))))
            }
            "Count" => {
                let n = params.get("n").and_then(|v| v.as_u64()).unwrap_or(0);
                Ok(RpcReply::Stream(
                    futures::stream::iter((0..n).map(|i| serde_json::json!(i))).boxed(),
                ))
            }
            // The newest of a value that changes every 10 ms, as a watch over the engine's session list is.
            "Newest" => {
                let bytes = params.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let (tx, rx) = tokio::sync::watch::channel(0u64);
                tokio::spawn(async move {
                    for n in 1.. {
                        if tx.send(n).is_err() {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                });
                let started = std::time::Instant::now();
                Ok(RpcReply::Stream(
                    futures::stream::unfold(rx, move |mut rx| async move {
                        rx.changed().await.ok()?;
                        let n = *rx.borrow_and_update();
                        let at = started.elapsed().as_millis() as u64;
                        Some((serde_json::json!({ "n": n, "at": at, "fill": noise(bytes) }), rx))
                    })
                    .boxed(),
                ))
            }
            "Never" => {
                self.active_streams.fetch_add(1, Ordering::SeqCst);
                let guard = StreamGuard(self.active_streams.clone());
                Ok(RpcReply::Stream(
                    futures::stream::poll_fn(move |_| {
                        let _keep = &guard;
                        std::task::Poll::Pending
                    })
                    .boxed(),
                ))
            }
            other => Err(RpcError::UnknownMethod(other.into())),
        }
    }
}

async fn wait_until(mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached within 5s");
}

fn relay_config(edge_url: &str, retry_ms: u64) -> HostRelayConfig {
    let mut config =
        HostRelayConfig::new(edge_url, "dev-a", Arc::new(StaticToken("test-user".into())));
    config.retry = Duration::from_millis(retry_ms);
    config
}

fn cache(edge_url: &str) -> Arc<LinkCache> {
    let mut config = LinkCacheConfig::new(edge_url, Arc::new(StaticToken("test-user".into())));
    config.cooldown_base = Duration::from_millis(100);
    config.cooldown_max = Duration::from_millis(400);
    config.probe_timeout = Duration::from_millis(1_500);
    LinkCache::new(config)
}

fn noop_nudge() -> zeron_rpc::NudgeHandler {
    Arc::new(|_| true)
}

struct RecoveringToken {
    value: Mutex<Option<String>>,
    unavailable: AtomicBool,
    changes: tokio::sync::watch::Sender<u64>,
}

impl RecoveringToken {
    fn new(value: Option<&str>) -> Self {
        let (changes, _) = tokio::sync::watch::channel(0);
        Self {
            value: Mutex::new(value.map(str::to_string)),
            unavailable: AtomicBool::new(false),
            changes,
        }
    }

    fn replace(&self, value: &str) {
        self.unavailable.store(false, Ordering::SeqCst);
        *self.value.lock().expect("lock") = Some(value.into());
        self.changes
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    }

    fn clear(&self) {
        self.unavailable.store(false, Ordering::SeqCst);
        *self.value.lock().expect("lock") = None;
        self.changes
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    }

    fn fail_temporarily(&self) {
        self.unavailable.store(true, Ordering::SeqCst);
        self.changes
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    }
}

#[async_trait]
impl TokenSource for RecoveringToken {
    async fn token(&self) -> Result<String, TokenError> {
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(TokenError::TemporarilyUnavailable(
                "resolver unavailable".into(),
            ));
        }
        self.value
            .lock()
            .expect("lock")
            .clone()
            .ok_or(TokenError::SignedOut)
    }

    fn subscribe(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        Some(self.changes.subscribe())
    }
}

#[tokio::test]
async fn token_recovery_wakes_a_signed_out_host_relay_immediately() {
    let relay = FakeRelay::start().await;
    let token = Arc::new(RecoveringToken::new(None));
    let mut config = HostRelayConfig::new(relay.edge_url(), "dev-a", token.clone());
    config.retry = Duration::from_secs(120);
    let _host = HostRelay::spawn(config, TestService::new("host-a"), noop_nudge());
    tokio::task::yield_now().await;
    assert!(!relay.host_connected());

    token.replace("test-user");

    relay.wait_host_connected().await;
}

#[tokio::test]
async fn sign_out_closes_a_live_host_relay_immediately() {
    let relay = FakeRelay::start().await;
    let token = Arc::new(RecoveringToken::new(Some("test-user")));
    let mut config = HostRelayConfig::new(relay.edge_url(), "dev-a", token.clone());
    config.retry = Duration::from_secs(120);
    let _host = HostRelay::spawn(config, TestService::new("host-a"), noop_nudge());
    relay.wait_host_connected().await;

    token.clear();

    wait_until(|| !relay.host_connected()).await;
}

#[tokio::test]
async fn temporary_token_failure_keeps_live_host_and_peer_connections() {
    let relay = FakeRelay::start().await;
    let token = Arc::new(RecoveringToken::new(Some("test-user")));
    let _host = HostRelay::spawn(
        HostRelayConfig::new(relay.edge_url(), "dev-a", token.clone()),
        TestService::new("host-a"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let links = LinkCache::new(LinkCacheConfig::new(relay.edge_url(), token.clone()));
    let client = links
        .client("dev-a")
        .await
        .expect("initial peer connection");

    token.fail_temporarily();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        relay.host_connected(),
        "a refresh failure is not a sign-out"
    );
    client
        .call("Echo", serde_json::json!({}))
        .await
        .expect("live peer survives");
    links
        .client("dev-a")
        .await
        .expect("cached peer is not revoked");

    token.replace("fresh-token");
    client
        .call("Echo", serde_json::json!({}))
        .await
        .expect("peer survives recovery");
}

#[tokio::test]
async fn token_rotation_does_not_interrupt_a_live_peer_link() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host-a"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;

    let token = Arc::new(RecoveringToken::new(Some("old-token")));
    let links = LinkCache::new(LinkCacheConfig::new(relay.edge_url(), token.clone()));
    let client = links.client("dev-a").await.expect("client dials");
    token.replace("new-token");
    tokio::time::sleep(Duration::from_millis(20)).await;

    let echoed = client
        .call("Echo", serde_json::json!({ "after": "refresh" }))
        .await
        .expect("live link survives token rotation");
    assert_eq!(echoed["params"]["after"], "refresh");
}

struct NearAtHand;

#[async_trait]
impl zeron_rpc::DirectWay for NearAtHand {
    async fn call(
        &self,
        _: &str,
        method: &str,
        _: &serde_json::Value,
    ) -> Option<Result<serde_json::Value, RpcError>> {
        if method == "Hangs" {
            std::future::pending::<()>().await;
        }
        Some(Ok(serde_json::json!(method)))
    }
}

#[tokio::test]
async fn sign_out_closes_cached_peer_links() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host-a"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;

    let token = Arc::new(RecoveringToken::new(Some("test-user")));
    let links = LinkCache::new(LinkCacheConfig::new(relay.edge_url(), token.clone()));
    let client = links.client("dev-a").await.expect("client dials");
    client
        .call("Echo", serde_json::json!({ "before": "sign-out" }))
        .await
        .expect("link is live before sign-out");

    links.set_direct(Arc::new(NearAtHand));
    let file = async |method: &str| {
        let answer = links.call_direct("dev-a", method, &serde_json::Value::Null);
        tokio::time::timeout(Duration::from_secs(5), answer).await
    };
    assert!(file("Answered").await.unwrap().is_some());

    // More than the cache's channel holds between two looks, as a phone's rooms coming back at once do.
    for _ in 0..8 {
        zeron_sync::wake::notify_online();
    }
    let (under_way, ()) = tokio::join!(file("Hangs"), async { token.clear() });
    assert_eq!(under_way.unwrap().map(|_| ()), None, "the direct way ends too");
    assert!(file("Answered").await.unwrap().is_none());

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if client
                .call("Echo", serde_json::json!({ "after": "sign-out" }))
                .await
                .is_err()
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cached peer link survived sign-out");
    assert!(
        links.client("dev-a").await.is_err(),
        "signed-out cache must not redial"
    );
}

#[tokio::test]
async fn relay_serves_multiple_clients_end_to_end() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;

    let links = cache(&relay.edge_url());
    let a = links.client("dev-a").await.expect("client a dials");
    let b = links.client("dev-a").await.expect("client b reuses/dials");

    let echoed = a
        .call("Echo", serde_json::json!({ "who": "a" }))
        .await
        .expect("echo a");
    assert_eq!(echoed["host"], "host-a");
    assert_eq!(echoed["params"]["who"], "a");

    let mut items = b
        .subscribe("Count", serde_json::json!({ "n": 3 }))
        .await
        .expect("count");
    let mut seen = Vec::new();
    while let Some(v) = items.recv().await {
        seen.push(v);
    }
    assert_eq!(
        seen,
        vec![
            serde_json::json!(0),
            serde_json::json!(1),
            serde_json::json!(2)
        ]
    );

    let (x, y) = tokio::join!(
        a.call("Echo", serde_json::json!(1)),
        a.call("Echo", serde_json::json!(2))
    );
    assert_eq!(x.expect("x")["params"], serde_json::json!(1));
    assert_eq!(y.expect("y")["params"], serde_json::json!(2));
}

#[tokio::test]
async fn client_disconnect_tears_down_virtual_conn() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let active = service.active_streams.clone();
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;

    let url = device_room_ws_url(&relay.edge_url(), "dev-a", "client", Some("conn-x"), "t");
    let link = DeviceLink::connect(&url).await.expect("link connects");
    let client = link.client();
    let _items = client
        .subscribe("Never", serde_json::Value::Null)
        .await
        .expect("subscribe");
    wait_until(|| active.load(Ordering::SeqCst) == 1).await;

    drop(link);
    wait_until(|| active.load(Ordering::SeqCst) == 0).await;
}

#[tokio::test]
async fn host_offline_fails_fast_and_cools_down() {
    let relay = FakeRelay::start().await;
    let links = cache(&relay.edge_url());

    let Err(err) = links.client("dev-a").await else {
        panic!("dial must fail with no host")
    };
    let message = err.to_string();
    assert!(
        message.contains("readiness check"),
        "expected readiness failure, got: {message}"
    );

    let Err(err) = links.client("dev-a").await else {
        panic!("must fail fast while cooling")
    };
    assert!(err.to_string().contains("backing off"), "got: {err}");

    // Whoever gives up early takes neither the dial nor its cooldown from the others.
    let others = cache(&relay.edge_url());
    assert!(tokio::time::timeout(Duration::from_millis(200), others.client("dev-a")).await.is_err());
    let Err(err) = others.client("dev-a").await else {
        panic!("there is no host")
    };
    assert!(err.to_string().contains("backing off after 1"), "got: {err}");

    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let client = links.client("dev-a").await.expect("dials after cooldown");
    assert_eq!(
        client
            .call("Echo", serde_json::json!({}))
            .await
            .expect("echo")["host"],
        "host-a"
    );
}

async fn back_after_a_drop(relay: &FakeRelay, lost_dials: usize) -> Duration {
    // The limits of the shipping app.
    let token = Arc::new(StaticToken("test-user".into()));
    let links = LinkCache::new(LinkCacheConfig::new(relay.edge_url(), token));
    let client = links.client("dev-a").await.expect("dials");
    let _watch = client.subscribe("Never", serde_json::json!({})).await.expect("a watch");
    let mut ups = links.link_ups();
    ups.borrow_and_update();
    relay.state.lock().unwrap().deaf_dials = lost_dials;
    relay.cut_clients();
    let dropped = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(20), ups.changed())
        .await
        .expect("nobody dialed again")
        .unwrap();
    let back = dropped.elapsed();
    println!("back {back:?} after a drop, with {lost_dials} dials lost");
    let client = links.client("dev-a").await.expect("the link");
    assert!(client.call("Echo", serde_json::json!(1)).await.is_ok());
    back
}

#[tokio::test]
async fn a_dropped_link_in_use_is_dialed_again_at_once_and_a_lost_dial_costs_seconds() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;

    let back = back_after_a_drop(&relay, 0).await;
    assert!(back < Duration::from_secs(1), "back after {back:?}");
    let back = back_after_a_drop(&relay, 1).await;
    assert!(back < Duration::from_secs(5), "back after {back:?} with the first dial lost");
}

#[tokio::test]
async fn a_lost_redial_is_followed_by_one_to_a_device_that_is_there_or_waited_for() {
    use zeron_rpc::PeerLiveness::{self, Dark, Live, Unknown};
    let dials = async |later: PeerLiveness, waited_for: bool| {
        let relay = FakeRelay::start().await;
        let service = TestService::new("host-a");
        let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
        relay.wait_host_connected().await;
        let there = Arc::new(Mutex::new(Live));
        let reads = there.clone();
        let mut config = LinkCacheConfig::new(relay.edge_url(), Arc::new(StaticToken("t".into())));
        config.liveness = Some(Arc::new(move |_: &str| *reads.lock().unwrap()));
        let links = LinkCache::new(config);
        let client = links.client("dev-a").await.expect("dials");
        client.call("Echo", serde_json::json!(1)).await.expect("in use");

        relay.state.lock().unwrap().deaf_dials = 1;
        relay.cut_clients();
        tokio::time::sleep(Duration::from_millis(500)).await;
        if waited_for {
            let links = links.clone();
            tokio::spawn(async move { links.client("dev-a").await.map(|_| ()) });
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        *there.lock().unwrap() = later;
        tokio::time::sleep(Duration::from_secs(4)).await;
        relay.state.lock().unwrap().dials
    };
    let dials = tokio::join!(
        dials(Live, false),
        dials(Unknown, false),
        dials(Unknown, true),
        dials(Dark, true),
    );
    assert_eq!(dials, (3, 2, 3, 2), "the first, the one that was lost, and what followed it");
}

#[tokio::test]
async fn a_room_that_drops_every_link_is_not_dialed_without_end() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;
    relay.state.lock().unwrap().cuts_with_a_call = true;

    let links = cache(&relay.edge_url());
    let mut ups = links.link_ups();
    // As the app's watches do, which start again with each link that comes up.
    let uses = async {
        loop {
            let client = links.client("dev-a").await.expect("dials");
            ups.borrow_and_update();
            let _ = client.call("Echo", serde_json::json!(1)).await;
            ups.changed().await.unwrap();
        }
    };
    let used: Result<(), _> = tokio::time::timeout(Duration::from_secs(2), uses).await;
    assert!(used.is_err());
    let dials = relay.state.lock().unwrap().dials;
    assert_eq!(dials, 2, "the first, and one by itself");
}

#[tokio::test]
async fn a_dial_nobody_waits_for_opens_no_link_once_all_were_closed() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let links = cache(&relay.edge_url());
    for still_asks in [false, true] {
        relay.state.lock().unwrap().deaf_dials = 1;
        let asking = links.clone();
        let asked = tokio::spawn(async move { asking.client("dev-a").await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(300)).await;
        if !still_asks {
            asked.abort();
        }
        links.close_all();
        tokio::time::sleep(Duration::from_secs(5)).await;
        let open = relay.state.lock().unwrap().clients.len();
        assert_eq!(open, usize::from(still_asks));
    }
}

#[tokio::test]
async fn presence_reset_clears_cooldown_immediately() {
    let relay = FakeRelay::start().await;
    let mut config =
        LinkCacheConfig::new(relay.edge_url(), Arc::new(StaticToken("test-user".into())));
    config.cooldown_base = Duration::from_secs(120);
    config.cooldown_max = Duration::from_secs(120);
    config.probe_timeout = Duration::from_millis(1_500);
    let links = LinkCache::new(config);

    assert!(links.client("dev-a").await.is_err(), "no host: dial fails");
    let Err(err) = links.client("dev-a").await else {
        panic!("must fail fast while cooling")
    };
    assert!(err.to_string().contains("backing off"), "got: {err}");

    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;
    links.reset_cooldown("dev-a");
    let client = links.client("dev-a").await.expect("dials after reset");
    assert_eq!(
        client
            .call("Echo", serde_json::json!({}))
            .await
            .expect("echo")["host"],
        "host-a"
    );
}

#[tokio::test]
async fn host_supersede_drops_old_links_and_recovers() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;

    let links = cache(&relay.edge_url());
    let client = links.client("dev-a").await.expect("dials");
    assert!(client.call("Echo", serde_json::json!({})).await.is_ok());

    let rogue_url = device_room_ws_url(&relay.edge_url(), "dev-a", "host", None, "t");
    let (rogue_ws, _) = tokio_tungstenite::connect_async(&rogue_url)
        .await
        .expect("rogue joins");
    let (_, mut rogue_stream) = rogue_ws.split();
    loop {
        match rogue_stream.next().await {
            Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
            Some(Ok(_)) => {}
        }
    }
    relay.wait_host_connected().await;

    let err = client
        .call("Echo", serde_json::json!({}))
        .await
        .expect_err("old link dead");
    assert!(
        matches!(err, RpcError::Closed | RpcError::Transport(_)),
        "got: {err}"
    );

    let recovered = loop {
        match links.client("dev-a").await {
            Ok(c) => break c,
            Err(_) => tokio::time::sleep(Duration::from_millis(120)).await,
        }
    };
    let echoed = recovered
        .call("Echo", serde_json::json!({}))
        .await
        .expect("echo");
    assert_eq!(echoed["host"], "host-a");
}

#[tokio::test]
async fn nudges_reach_the_host_callback() {
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let on_nudge: zeron_rpc::NudgeHandler = Arc::new(move |chat_id| tx.send(chat_id).is_ok());
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, on_nudge);
    relay.wait_host_connected().await;

    relay.nudge("chat-42");
    let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("nudge delivered")
        .expect("channel open");
    assert_eq!(got, "chat-42");
}

#[tokio::test]
#[ignore = "needs a running edge (set ZERON_EDGE_WS)"]
async fn live_edge_relay_round_trip() {
    let Ok(edge_url) = std::env::var("ZERON_EDGE_WS") else {
        panic!("set ZERON_EDGE_WS to the edge base URL (e.g. http://127.0.0.1:26640)");
    };
    let token = std::env::var("ZERON_EDGE_TOKEN").unwrap_or_else(|_| "relay-live-test".into());
    let device_id = format!("relay-live-{}", uuid::Uuid::new_v4());

    let service = TestService::new("live-host");
    let mut config = HostRelayConfig::new(
        edge_url.clone(),
        device_id.clone(),
        Arc::new(StaticToken(token.clone())),
    );
    config.retry = Duration::from_millis(500);
    let _host = HostRelay::spawn(config, service, noop_nudge());

    let mut cache_config = LinkCacheConfig::new(edge_url, Arc::new(StaticToken(token)));
    cache_config.probe_timeout = Duration::from_secs(5);
    let links = LinkCache::new(cache_config);

    let client = loop {
        match links.client(&device_id).await {
            Ok(client) => break client,
            Err(err) => {
                eprintln!("dial retry: {err}");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    };
    let echoed = client
        .call("Echo", serde_json::json!({ "live": true }))
        .await
        .expect("echo");
    assert_eq!(echoed["host"], "live-host");
    assert_eq!(echoed["params"]["live"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn zombie_relay_path_trips_the_echo_deadline() {
    let _liveness = LIVENESS.lock().await;
    zeron_rpc::device_room::set_client_liveness_for_tests(
        Duration::from_millis(100),
        Duration::from_millis(600),
    );
    let relay = FakeRelay::start().await;
    let service = TestService::new("host-a");
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;

    let url = device_room_ws_url(&relay.edge_url(), "dev-a", "client", Some("c-echo"), "tok");
    let link = DeviceLink::connect(&url).await.expect("client link dials");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!link.is_closed(), "echoing link must stay open");

    relay.set_blackhole_host_bound(true);
    wait_until(|| link.is_closed()).await;
    assert_eq!(
        link.closed().borrow().as_deref(),
        Some("host echo silent"),
        "the zombie path must be ruled dead by the echo deadline"
    );
    zeron_rpc::device_room::set_client_liveness_for_tests(Duration::ZERO, Duration::ZERO);
}

#[tokio::test]
async fn nudge_ack_requires_durable_acceptance_and_echoes_the_exact_token() {
    let relay = FakeRelay::start().await;
    let accept = Arc::new(AtomicBool::new(false));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let callback: zeron_rpc::NudgeHandler = Arc::new({
        let accept = accept.clone();
        move |id| {
            let _ = tx.send(id);
            accept.load(Ordering::SeqCst)
        }
    });
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        callback,
    );
    relay.wait_host_connected().await;
    relay.nudge_receipt("chat", Some("receipt-v1"));
    rx.recv().await.unwrap();
    assert!(relay.state.lock().unwrap().nudge_acks.is_empty());
    accept.store(true, Ordering::SeqCst);
    relay.nudge_receipt("chat", Some("receipt-v2"));
    tokio::time::timeout(Duration::from_secs(3), async {
        while relay.state.lock().unwrap().nudge_acks.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        relay.state.lock().unwrap().nudge_acks[0],
        serde_json::json!({"chatId":"chat","token":"receipt-v2"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_huge_reply_crosses_the_relay_in_pieces() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let links = cache(&relay.edge_url());
    let client = links.client("dev-a").await.expect("dial");

    let bytes = 40usize << 20;
    let reply = client
        .call("Big", serde_json::json!({ "bytes": bytes }))
        .await
        .expect("the whole reply arrives");
    assert_eq!(reply.as_str().unwrap().len(), bytes);
    let largest = relay.state.lock().unwrap().largest_host_message;
    assert!(
        largest <= 1 << 20,
        "a {largest}-byte message reached the relay"
    );

    let echoed = client
        .call("Echo", serde_json::json!(1))
        .await
        .expect("echo");
    assert_eq!(echoed["params"], 1);
}

/// The liveness knobs are the process's: a test that turns them and one that loads a link take turns.
static LIVENESS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_host_uplink_carries_small_answers_past_big_ones_and_only_the_newest_of_a_watch() {
    let _liveness = LIVENESS.lock().await;
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let links = [0, 1, 2].map(|_| cache(&relay.edge_url()));
    let watcher = links[0].client("dev-a").await.expect("dial");
    let reader = links[1].client("dev-a").await.expect("dial");
    let uploader = links[2].client("dev-a").await.expect("dial");
    relay.state.lock().unwrap().host_uplink = 400_000;

    let started = std::time::Instant::now();
    let mut watch = watcher
        .subscribe("Newest", serde_json::json!({ "bytes": 80_000 }))
        .await
        .expect("watch");
    let big = tokio::spawn({
        let reader = reader.clone();
        async move { reader.call("Big", serde_json::json!({ "bytes": 1_600_000 })).await }
    });
    let watched = tokio::spawn(async move {
        let (mut last, mut stalest) = (0, 0);
        while started.elapsed() < Duration::from_secs(4) {
            let item = watch.recv().await.expect("an item");
            let n = item["n"].as_u64().unwrap();
            assert!(n > last, "in order: {n} after {last}");
            last = n;
            stalest = stalest.max(started.elapsed().as_millis() as u64 - item["at"].as_u64().unwrap());
        }
        stalest
    });
    let mut slowest = Duration::ZERO;
    while started.elapsed() < Duration::from_secs(4) {
        let asked = std::time::Instant::now();
        uploader.call("Echo", serde_json::json!(1)).await.expect("echo");
        slowest = slowest.max(asked.elapsed());
    }
    let stalest = watched.await.unwrap();
    // About 0.9 s of either is what the loopback's own buffers hold.
    assert!(slowest < Duration::from_millis(1_800), "an acknowledgement waited {slowest:?} behind the big answers");
    assert!(stalest < 2_000, "a watch showed a value {stalest} ms old");
    assert_eq!(big.await.unwrap().expect("whole").as_str().unwrap().len(), 1_600_000);
}

#[tokio::test]
async fn one_calls_timeout_leaves_the_link_to_the_calls_still_on_it() {
    let _liveness = LIVENESS.lock().await;
    let relay = FakeRelay::start().await;
    let service = TestService::new("host");
    let streams = service.active_streams.clone();
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), service, noop_nudge());
    relay.wait_host_connected().await;
    let links = cache(&relay.edge_url());
    let mut other = links
        .client("dev-a")
        .await
        .expect("dial")
        .subscribe("Never", serde_json::json!({}))
        .await
        .expect("a stream over the same link");
    wait_until(|| streams.load(Ordering::SeqCst) == 1).await;
    links.invalidate("dev-a");
    assert!(
        tokio::time::timeout(Duration::from_millis(500), other.recv()).await.is_err(),
        "the other call lost its link"
    );
    assert_eq!(streams.load(Ordering::SeqCst), 1);

    // A link that is dead is still replaced, by its silence.
    relay.set_blackhole_host_bound(true);
    links.invalidate("dev-a");
    assert!(
        tokio::time::timeout(Duration::from_secs(10), other.recv()).await.expect("closed in seconds").is_none()
    );
}

#[tokio::test]
async fn a_dials_readiness_check_does_not_wait_for_the_host_to_list_its_agents() {
    struct Busy;
    #[async_trait]
    impl RpcService for Busy {
        async fn handle(&self, method: &str, _: serde_json::Value) -> Result<RpcReply, RpcError> {
            assert_eq!(method, methods::LIST_HARNESSES, "only what was asked");
            std::future::pending().await
        }
    }
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), Arc::new(Busy), noop_nudge());
    relay.wait_host_connected().await;
    cache(&relay.edge_url()).client("dev-a").await.expect("the link is up");
}

async fn raw_client(
    relay: &FakeRelay,
    conn: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let url = device_room_ws_url(&relay.edge_url(), "dev-a", "client", Some(conn), "t");
    tokio_tungstenite::connect_async(url)
        .await
        .expect("raw dial")
        .0
}

async fn raw_call(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    id: u64,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    let request = serde_json::json!({ "id": id, "method": method, "params": params });
    let frame = encode_device_frame(
        &DeviceFrameHeader::new("rpc", "rpc"),
        request.to_string().as_bytes(),
    )
    .unwrap();
    ws.send(WsMessage::Binary(frame)).await.unwrap();
    loop {
        let message = tokio::time::timeout(Duration::from_secs(20), ws.next())
            .await
            .expect("a reply in time")
            .expect("socket open")
            .expect("frame within this client's caps");
        let WsMessage::Binary(bytes) = message else {
            continue;
        };
        let (header, payload) = decode_device_frame(&bytes).unwrap();
        assert_eq!(header.k, "rpc", "this client only understands plain frames");
        let reply: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        if reply["id"] == id {
            return reply;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_cant_reassemble_keeps_its_link_when_a_reply_is_too_big() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let mut old = raw_client(&relay, "old-client").await;

    let fits = raw_call(&mut old, 1, "Big", serde_json::json!({ "bytes": 2 << 20 })).await;
    assert_eq!(fits["ok"].as_str().unwrap().len(), 2 << 20);

    let too_big = raw_call(&mut old, 2, "Big", serde_json::json!({ "bytes": 20 << 20 })).await;
    assert!(
        too_big["err"].as_str().unwrap().contains("too large"),
        "{too_big}"
    );

    let echoed = raw_call(&mut old, 3, "Echo", serde_json::json!(1)).await;
    assert_eq!(echoed["ok"]["params"], 1);
}

#[tokio::test]
async fn clients_hear_of_a_new_host_session_the_room_says_nothing_about() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(
        relay_config(&relay.edge_url(), 100),
        TestService::new("host"),
        noop_nudge(),
    );
    relay.wait_host_connected().await;
    let links = cache(&relay.edge_url());
    let client = links.client("dev-a").await.unwrap();
    let mut watch = client
        .subscribe_scoped("Never", serde_json::json!({}))
        .await
        .unwrap();
    let mut older = raw_client(&relay, "older-client").await;
    raw_call(&mut older, 1, "Echo", serde_json::json!(1)).await;

    relay.lose_host_unnoticed();
    let ended = tokio::time::timeout(Duration::from_secs(5), watch.recv()).await;
    assert!(ended.expect("the watch ends, to be asked again").is_none());
    let again = links.client("dev-a").await.unwrap();
    assert!(again.call("Echo", serde_json::json!(2)).await.is_ok());

    // An app from before reads past the word, and its link goes on.
    let WsMessage::Binary(word) = older.next().await.unwrap().unwrap() else {
        panic!("a frame");
    };
    assert_eq!(decode_device_frame(&word).unwrap().0.k, "session");
    let echoed = raw_call(&mut older, 2, "Echo", serde_json::json!(3)).await;
    assert_eq!(echoed["ok"]["params"], 3);
}

#[tokio::test]
async fn a_client_from_before_packed_answers_gets_the_pieces_it_knows() {
    let relay = FakeRelay::start().await;
    let _host = HostRelay::spawn(relay_config(&relay.edge_url(), 100), TestService::new("host"), noop_nudge());
    relay.wait_host_connected().await;
    let mut old = raw_client(&relay, "old-client").await;
    for (id, method, params) in [
        (1, methods::LIST_HARNESSES, serde_json::json!({ "readinessProbe": true })),
        (2, "Big", serde_json::json!({ "bytes": 100_000 })),
    ] {
        let request = serde_json::json!({ "id": id, "method": method, "params": params });
        let header = DeviceFrameHeader::new("rpc.chunks", "rpc");
        let frame = encode_device_frame(&header, request.to_string().as_bytes()).unwrap();
        old.send(WsMessage::Binary(frame)).await.unwrap();
    }
    let mut joined = Vec::new();
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), old.next()).await.unwrap().unwrap().unwrap();
        let (header, payload) = decode_device_frame(&message.into_data()).unwrap();
        if header.k != "rpc-chunk" {
            continue;
        }
        joined.extend(payload);
        match header.s.as_str() {
            "more" => {}
            "last" => break,
            other => panic!("it does not know {other}"),
        }
    }
    let reply: serde_json::Value = serde_json::from_slice(&joined).unwrap();
    assert_eq!(reply["ok"], noise(100_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_big_frame_from_an_older_host_does_not_end_the_link() {
    let relay = FakeRelay::start().await;
    let url = device_room_ws_url(&relay.edge_url(), "dev-a", "host", None, "t");
    let (mut host, _) = tokio_tungstenite::connect_async_with_config(
        url,
        Some(tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
            max_frame_size: Some(1 << 30),
            max_message_size: Some(1 << 30),
            ..Default::default()
        }),
        false,
    )
    .await
    .expect("host dial");
    relay.wait_host_connected().await;
    tokio::spawn(async move {
        while let Some(Ok(message)) = host.next().await {
            let WsMessage::Binary(bytes) = message else {
                continue;
            };
            let (header, payload) = decode_device_frame(&bytes).unwrap();
            if header.k != "rpc" {
                continue;
            }
            let request: serde_json::Value = serde_json::from_slice(&payload).unwrap();
            let reply = serde_json::json!({
                "id": request["id"],
                "ok": "x".repeat(20 << 20),
            });
            let frame = encode_device_frame(
                &DeviceFrameHeader::new("rpc", "rpc").with_to(header.from.unwrap()),
                reply.to_string().as_bytes(),
            )
            .unwrap();
            host.send(WsMessage::Binary(frame)).await.unwrap();
        }
    });
    let url = device_room_ws_url(
        &relay.edge_url(),
        "dev-a",
        "client",
        Some("new-client"),
        "t",
    );
    let link = DeviceLink::connect(&url).await.expect("dial");
    let reply = link
        .client()
        .call("Anything", serde_json::json!({}))
        .await
        .expect("the frame arrives");
    assert_eq!(reply.as_str().unwrap().len(), 20 << 20);
    assert!(!link.is_closed());
}
