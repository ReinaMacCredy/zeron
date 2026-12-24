use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::{RpcClient, RpcError, RpcService, serve_connection};

pub(crate) mod outbox;
use outbox::{Outbox, Urgent};

pub const RELAY_KIND: &str = " relay";
pub const NUDGE_KIND: &str = "nudge";
pub const RPC_KIND: &str = "rpc";

const RPC_CHUNKS_STREAM: &str = "rpc.chunks";
const RPC_CHUNK_KIND: &str = "rpc-chunk";
const CHUNK_MORE: &str = "more";
const CHUNK_LAST: &str = "last";
/// The pieces up to this one are one gzip stream.
const CHUNK_LAST_GZIP: &str = "last-gz";
/// Between that and the request the piece is for, when the device said it tells them apart: `more:17`.
const CHUNK_OF: char = ':';
const RPC_CHUNK_BYTES: usize = outbox::PIECE_BYTES;
const MAX_UNCHUNKED_REPLY_BYTES: usize = (16 << 20) - 4096;
const MAX_REASSEMBLED_BYTES: usize = 512 << 20;
/// No [`crate::Unwanted`] is longer, so a request of any size is not parsed for one.
const UNWANTED_BYTES: usize = 64;

pub const HOST_OFFLINE: &str = "host_offline";
pub const HOST_CLOSED: &str = "host_closed";
pub const CLIENT_GONE: &str = "client_gone";
pub const CLIENT_CLOSED: &str = "client_closed";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const PING_INTERVAL: Duration = Duration::from_secs(10);
const SILENCE_LEASE: Duration = Duration::from_secs(25);
const ECHO_KIND: &str = "echo";
/// From a host to those its last session served. Apps from before 2026-12-24 read past it.
const SESSION_KIND: &str = "session";
/// A device's own echo carries nothing.
const ECHO_PAYLOAD_MAX: usize = 128;
const ECHO_DEADLINE: Duration = Duration::from_secs(20);
/// How long a link may stay silent once something says it may be dead.
const CHECK_PATIENCE: Duration = Duration::from_secs(8);

static CLIENT_PING_MS: AtomicU64 = AtomicU64::new(0);
static CLIENT_ECHO_DEADLINE_MS: AtomicU64 = AtomicU64::new(0);

pub const READINESS_PROBE_PARAM: &str = "readinessProbe";
/// Beside it: this device unpacks. A host from before ignores it and sends plain pieces.
const UNPACKS_PARAM: &str = "gzip";
/// And this one joins the pieces of several answers at once.
const JOINS_PARAM: &str = "pieceIds";

fn readiness_probe() -> serde_json::Value {
    serde_json::json!({ READINESS_PROBE_PARAM: true, UNPACKS_PARAM: true, JOINS_PARAM: true })
}

pub fn is_liveness_probe(method: &str, params: &serde_json::Value) -> bool {
    method == crate::methods::ENGINE_READY
        || (method == crate::methods::LIST_HARNESSES
            && params.get(READINESS_PROBE_PARAM) == Some(&serde_json::Value::Bool(true)))
}

#[doc(hidden)]
pub fn set_client_liveness_for_tests(ping: Duration, echo_deadline: Duration) {
    CLIENT_PING_MS.store(ping.as_millis() as u64, Ordering::Relaxed);
    CLIENT_ECHO_DEADLINE_MS.store(echo_deadline.as_millis() as u64, Ordering::Relaxed);
}

fn client_ping_interval() -> Duration {
    match CLIENT_PING_MS.load(Ordering::Relaxed) {
        0 => PING_INTERVAL,
        ms => Duration::from_millis(ms),
    }
}

fn client_echo_deadline() -> Duration {
    match CLIENT_ECHO_DEADLINE_MS.load(Ordering::Relaxed) {
        0 => ECHO_DEADLINE,
        ms => Duration::from_millis(ms),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceFrameHeader {
    pub s: String,
    pub k: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, rename = "fromDevice", skip_serializing_if = "Option::is_none")]
    pub from_device: Option<String>,
}

impl DeviceFrameHeader {
    pub fn new(s: impl Into<String>, k: impl Into<String>) -> Self {
        Self {
            s: s.into(),
            k: k.into(),
            to: None,
            from: None,
            from_device: None,
        }
    }

    pub fn with_to(mut self, conn_id: impl Into<String>) -> Self {
        self.to = Some(conn_id.into());
        self
    }
}

pub fn encode_device_frame(
    header: &DeviceFrameHeader,
    payload: &[u8],
) -> Result<Vec<u8>, RpcError> {
    let json = serde_json::to_vec(header)
        .map_err(|e| RpcError::Transport(format!("encode frame header: {e}")))?;
    let mut out = Vec::with_capacity(json.len() + payload.len() + 5);
    let mut n = json.len();
    loop {
        let mut byte = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&json);
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn decode_device_frame(bytes: &[u8]) -> Result<(DeviceFrameHeader, Vec<u8>), RpcError> {
    let bad = |m: &str| RpcError::Transport(format!("device frame: {m}"));
    let mut offset = 0usize;
    let mut len: usize = 0;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(offset).ok_or_else(|| bad("truncated uleb128"))?;
        offset += 1;
        if shift >= 32 {
            return Err(bad("uleb128 overflow"));
        }
        len |= ((byte & 0x7f) as usize) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    let header_end = offset
        .checked_add(len)
        .ok_or_else(|| bad("header length overflow"))?;
    let header_bytes = bytes
        .get(offset..header_end)
        .ok_or_else(|| bad("truncated header"))?;
    let header: DeviceFrameHeader =
        serde_json::from_slice(header_bytes).map_err(|e| bad(&format!("bad header JSON: {e}")))?;
    Ok((header, bytes[header_end..].to_vec()))
}

pub fn relay_error_code(payload: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct RelayError {
        error: String,
    }
    serde_json::from_slice::<RelayError>(payload)
        .ok()
        .map(|e| e.error)
}

pub fn device_room_ws_url(
    edge_url: &str,
    device_id: &str,
    role: &str,
    conn_id: Option<&str>,
    token: &str,
) -> String {
    let ws_base = edge_url.replacen("http", "ws", 1);
    let ws_base = ws_base.trim_end_matches('/');
    let conn = conn_id.map(|c| format!("&connId={c}")).unwrap_or_default();
    format!("{ws_base}/device/{device_id}/ws?role={role}{conn}&token={token}")
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("signed out")]
    SignedOut,
    #[error("access token temporarily unavailable: {0}")]
    TemporarilyUnavailable(String),
}

impl From<TokenError> for zeron_sync::SyncError {
    fn from(error: TokenError) -> Self {
        match error {
            TokenError::SignedOut => Self::Auth("signed out".into()),
            TokenError::TemporarilyUnavailable(reason) => Self::TemporarilyUnavailable(reason),
        }
    }
}

#[async_trait]
pub trait TokenSource: Send + Sync + 'static {
    async fn token(&self) -> Result<String, TokenError>;

    fn subscribe(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        None
    }
}

async fn token_changed(changes: &mut Option<tokio::sync::watch::Receiver<u64>>) {
    match changes {
        Some(changes) => {
            let _ = changes.changed().await;
        }
        None => std::future::pending::<()>().await,
    }
}

pub struct StaticToken(pub String);

#[async_trait]
impl TokenSource for StaticToken {
    async fn token(&self) -> Result<String, TokenError> {
        Ok(self.0.clone())
    }
}

pub type NudgeHandler = Arc<dyn Fn(String) -> bool + Send + Sync>;

pub struct HostRelayConfig {
    pub edge_url: String,
    pub device_id: String,
    pub token: Arc<dyn TokenSource>,
    pub retry: Duration,
    pub max_jitter: Duration,
    pub on_connected: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl HostRelayConfig {
    pub fn new(
        edge_url: impl Into<String>,
        device_id: impl Into<String>,
        token: Arc<dyn TokenSource>,
    ) -> Self {
        Self {
            edge_url: edge_url.into(),
            device_id: device_id.into(),
            token,
            retry: Duration::from_secs(5),
            max_jitter: Duration::from_secs(2),
            on_connected: None,
        }
    }
}

struct RelayGuard {
    inner: Arc<dyn RpcService>,
    device: Option<String>,
    conn: String,
    outbox: Arc<Outbox>,
}

#[async_trait::async_trait]
impl RpcService for RelayGuard {
    async fn handle(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<crate::RpcReply, RpcError> {
        if crate::proven_device_allowed(method) {
            if let Some(refused) = crate::proven_device_refusal(method, self.device.as_deref()) {
                return Err(refused);
            }
        } else {
            crate::refuse_peer(method, &params)?;
        }
        // Every dial waits on this answer and none reads it.
        if method == crate::methods::LIST_HARNESSES && is_liveness_probe(method, &params) {
            let says = |what: &str| params.get(what) == Some(&serde_json::Value::Bool(true));
            self.outbox
                .announce(&self.conn, says(UNPACKS_PARAM), says(JOINS_PARAM));
            return Ok(crate::RpcReply::Value(serde_json::json!([])));
        }
        let caller = crate::Caller::Peer { device: self.device.clone() };
        let reply = crate::with_caller(caller, self.inner.handle(method, params)).await?;
        Ok(match (reply, crate::caller::request()) {
            (crate::RpcReply::Stream(stream), Some(id)) => {
                crate::RpcReply::Stream(self.outbox.paced(&self.conn, id, stream))
            }
            (reply, _) => reply,
        })
    }
}

pub struct HostRelay {
    task: tokio::task::JoinHandle<()>,
}

impl HostRelay {
    pub fn spawn(
        config: HostRelayConfig,
        service: Arc<dyn RpcService>,
        on_nudge: NudgeHandler,
    ) -> Self {
        let task = tokio::spawn(async move {
            let mut wake = zeron_sync::wake::subscribe();
            let mut online = zeron_sync::wake::subscribe_online();
            let mut token_changes = config.token.subscribe();
            let mut delay = HOST_REJOIN_MIN;
            let mut conns = Conns::new();
            loop {
                match config.token.token().await {
                    Ok(token) => {
                        let url = device_room_ws_url(
                            &config.edge_url,
                            &config.device_id,
                            "host",
                            None,
                            &token,
                        );
                        let url = format!("{url}&nudgeAck=1");
                        let started = tokio::time::Instant::now();
                        let outcome = {
                            let session =
                                host_session(&url, &service, &on_nudge, config.on_connected.as_ref(), &mut conns);
                            tokio::pin!(session);
                            loop {
                                tokio::select! {
                                    outcome = &mut session => break outcome,
                                    _ = token_changed(&mut token_changes) => {
                                        if matches!(config.token.token().await, Err(TokenError::SignedOut)) {
                                            break Ok("credentials removed");
                                        }
                                    }
                                }
                            }
                        };
                        conns.values_mut().for_each(|conn| *conn = None);
                        let healthy = started.elapsed() >= HOST_HEALTHY_SESSION;
                        match outcome {
                            Ok(reason) => {
                                tracing::info!(
                                    reason,
                                    lasted_s = started.elapsed().as_secs(),
                                    "device-room: host session ended; reconnecting"
                                );
                                delay = HOST_REJOIN_MIN;
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "device-room: host session failed");
                                delay = if healthy {
                                    HOST_REJOIN_MIN
                                } else {
                                    (delay * 2).min(config.retry)
                                };
                            }
                        }
                    }
                    Err(TokenError::SignedOut) => {
                        delay = config.retry;
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "device-room: token unavailable; retrying");
                        delay = (delay * 2).min(config.retry);
                    }
                }
                while online.try_recv().is_ok() {}
                tokio::select! {
                    _ = tokio::time::sleep(delay + jitter(config.max_jitter)) => {}
                    _ = wake.recv() => { delay = HOST_REJOIN_MIN; }
                    _ = online.recv() => { delay = HOST_REJOIN_MIN; }
                    _ = token_changed(&mut token_changes) => { delay = HOST_REJOIN_MIN; }
                }
            }
        });
        Self { task }
    }
}

impl Drop for HostRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const HOST_REJOIN_MIN: Duration = Duration::from_millis(250);
const DIAL_ATTEMPTS: u32 = 3;
const DIAL_RETRY_SPACING: Duration = Duration::from_millis(1500);
/// A good dial answers in under a second.
const DIAL_PATIENCE: Duration = Duration::from_secs(3);
const HOST_HEALTHY_SESSION: Duration = Duration::from_secs(30);

fn jitter(max: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis(u64::from(nanos) % (max.as_millis() as u64).max(1))
}

struct VirtualConn {
    in_tx: mpsc::Sender<String>,
    device: Option<String>,
}

/// Everyone the host has served and does not know to be gone, with what serves them in the open session.
type Conns = HashMap<String, Option<VirtualConn>>;

/// Shorter answers cross in one frame that gzip would hardly shrink.
const PACK_FROM: usize = 4 << 10;
/// Packing takes about 7 ms a megabyte: more than that is done off the async threads.
const PACK_ASIDE_FROM: usize = 1 << 20;

/// The text back when gzip does not make it smaller.
fn pack(text: String) -> Result<Vec<u8>, String> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    match gzip.write_all(text.as_bytes()).and_then(|()| gzip.finish()) {
        Ok(packed) if packed.len() < text.len() => Ok(packed),
        _ => Err(text),
    }
}

fn unpack(packed: &[u8]) -> std::io::Result<String> {
    let mut text = String::new();
    GzDecoder::new(packed)
        .take(MAX_REASSEMBLED_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_REASSEMBLED_BYTES {
        return Err(std::io::Error::other("too large"));
    }
    Ok(text)
}

fn is_piece(frame: &[u8]) -> bool {
    decode_device_frame(frame).is_ok_and(|(header, _)| header.k == RPC_CHUNK_KIND)
}

fn piece(conn_id: &str, s: &str, of: Option<u64>, bytes: &[u8]) -> Result<Vec<u8>, RpcError> {
    let s = of.map_or(s.to_owned(), |id| format!("{s}{CHUNK_OF}{id}"));
    encode_device_frame(
        &DeviceFrameHeader::new(s, RPC_CHUNK_KIND).with_to(conn_id),
        bytes,
    )
}

fn pieces(
    conn_id: &str,
    answer: &[u8],
    last: &str,
    of: Option<u64>,
) -> Result<Vec<Vec<u8>>, RpcError> {
    let count = answer.len().div_ceil(RPC_CHUNK_BYTES);
    answer
        .chunks(RPC_CHUNK_BYTES)
        .enumerate()
        .map(|(index, bytes)| {
            let s = if index + 1 == count { last } else { CHUNK_MORE };
            piece(conn_id, s, of, bytes)
        })
        .collect()
}

fn reply_frames(
    conn_id: &str,
    chunks: bool,
    text: String,
    of: Option<u64>,
) -> Result<Vec<Vec<u8>>, RpcError> {
    let frame = |s: &str, k: &str, payload: &[u8]| {
        encode_device_frame(&DeviceFrameHeader::new(s, k).with_to(conn_id), payload)
    };
    if text.len() > RPC_CHUNK_BYTES && chunks {
        return pieces(conn_id, text.as_bytes(), CHUNK_LAST, of);
    }
    if text.len() > MAX_UNCHUNKED_REPLY_BYTES {
        #[derive(Deserialize)]
        struct Id {
            id: u64,
        }
        let id = serde_json::from_str::<Id>(&text)
            .map_err(|e| RpcError::Transport(format!("oversized reply without an id: {e}")))?
            .id;
        let refusal = serde_json::to_string(&crate::ServerFrame {
            id,
            err: Some(format!(
                "reply of {} MiB is too large for this device's Zeron over the relay; update it",
                text.len() >> 20
            )),
            ..Default::default()
        })
        .map_err(|e| RpcError::Transport(format!("encode refusal: {e}")))?;
        return Ok(vec![frame(RPC_KIND, RPC_KIND, refusal.as_bytes())?]);
    }
    Ok(vec![frame(RPC_KIND, RPC_KIND, text.as_bytes())?])
}

fn make_virtual_conn(
    service: Arc<dyn RpcService>,
    conn_id: String,
    device: Option<String>,
    chunks: bool,
    outbox: Arc<Outbox>,
) -> VirtualConn {
    outbox.open(&conn_id);
    let service: Arc<dyn RpcService> = Arc::new(RelayGuard {
        inner: service,
        device: device.clone(),
        conn: conn_id.clone(),
        outbox: outbox.clone(),
    });
    let (in_tx, in_rx) = mpsc::channel::<String>(256);
    let (srv_out_tx, mut srv_out_rx) = mpsc::channel::<String>(256);
    tokio::spawn(serve_connection(service, srv_out_tx, in_rx));
    tokio::spawn(async move {
        while let Some(text) = srv_out_rx.recv().await {
            let answers = outbox::answers(text.as_bytes());
            let packed = if text.len() <= PACK_FROM || !chunks || !outbox.takes_gzip(&conn_id) {
                Err(text)
            } else if text.len() <= PACK_ASIDE_FROM {
                pack(text)
            } else {
                match tokio::task::spawn_blocking(move || pack(text)).await {
                    Ok(packed) => packed,
                    Err(_) => return,
                }
            };
            let of = answers
                .map(|answers| answers.id)
                .filter(|_| outbox.takes_ids(&conn_id));
            let frames = match packed {
                Ok(packed) => pieces(&conn_id, &packed, CHUNK_LAST_GZIP, of),
                Err(text) => reply_frames(&conn_id, chunks, text, of),
            };
            match frames {
                Ok(frames) => {
                    if !outbox.push(&conn_id, frames, answers, of.is_some()).await {
                        return;
                    }
                }
                Err(err) => {
                    tracing::error!(error = %err, "device-room: frame encode failed");
                    if let Some(answers) = answers {
                        outbox.settle(&conn_id, answers.id);
                    }
                }
            }
        }
    });
    VirtualConn { in_tx, device }
}

async fn host_session(
    url: &str,
    service: &Arc<dyn RpcService>,
    on_nudge: &NudgeHandler,
    on_connected: Option<&Arc<dyn Fn() + Send + Sync>>,
    conns: &mut Conns,
) -> Result<&'static str, RpcError> {
    let (ws, _) = zeron_sync::dial::connect_link(url)
        .await
        .map_err(|e| RpcError::Transport(format!("device room unreachable: {e}")))?;
    tracing::info!("device-room: host connected");
    if let Some(on_connected) = on_connected {
        on_connected();
    }
    Ok(serve_room(ws, service, on_nudge, conns).await)
}

/// Until the socket ends. The words say how.
async fn serve_room<S>(
    ws: zeron_sync::socket::Connection<S>,
    service: &Arc<dyn RpcService>,
    on_nudge: &NudgeHandler,
    conns: &mut Conns,
) -> &'static str
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let outbox = Outbox::new();
    let _session = outbox::Session(outbox.clone());
    // A room that puts this session in the place of the last tells them nothing, and what they wait for, their
    // watches too, went with it.
    for conn in conns.keys() {
        let header = DeviceFrameHeader::new(SESSION_KIND, SESSION_KIND).with_to(conn);
        if let Ok(frame) = encode_device_frame(&header, &[]) {
            outbox.urgent(Urgent::Session(conn.clone()), frame);
        }
    }
    let (out_tx, out_rx) = mpsc::channel::<WsMessage>(1);
    let (in_tx, mut in_rx) = mpsc::channel::<WsMessage>(1);
    let (ask, heard) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
    let feed = async {
        while let Ok(room) = out_tx.reserve().await {
            let frame = tokio::select! {
                biased;
                _ = ask.notified() => WsMessage::Text("ping".into()),
                frame = outbox.next() => WsMessage::Binary(frame),
            };
            room.send(frame);
        }
    };
    let transport = zeron_sync::socket::pump_with_timing(
        ws,
        out_rx,
        in_tx,
        |frame| frame,
        Some,
        PING_INTERVAL,
        SILENCE_LEASE,
    );
    let dispatch = async {
        while let Some(frame) = in_rx.recv().await {
            heard.notify_waiters();
            if let WsMessage::Binary(bytes) = frame {
                handle_host_frame(&bytes, conns, service, &outbox, on_nudge).await;
            }
        }
    };
    let mut restored = zeron_sync::wake::subscribe_path_restored();
    let silent_after_a_change = async {
        while !ended(&restored.recv().await) {
            let answer = heard.notified();
            ask.notify_one();
            if tokio::time::timeout(CHECK_PATIENCE, answer).await.is_err() {
                return;
            }
        }
        std::future::pending().await
    };
    tokio::select! {
        _ = transport => "the room or the network ended the socket",
        _ = dispatch => "frames from the room could no longer be read",
        _ = feed => "answers could no longer be sent",
        _ = silent_after_a_change => "nothing came from the room after the network was back",
    }
}

fn binary_frame(frame: WsMessage) -> Option<Vec<u8>> {
    match frame {
        WsMessage::Binary(bytes) => Some(bytes),
        _ => None,
    }
}

async fn handle_host_frame(
    bytes: &[u8],
    conns: &mut Conns,
    service: &Arc<dyn RpcService>,
    outbox: &Arc<Outbox>,
    on_nudge: &NudgeHandler,
) {
    let (header, payload) = match decode_device_frame(bytes) {
        Ok(frame) => frame,
        Err(err) => {
            tracing::warn!(error = %err, "device-room: malformed frame — skipping");
            return;
        }
    };
    if header.k == RELAY_KIND {
        let code = relay_error_code(&payload).unwrap_or_default();
        if let Some(conn_id) = header.from.as_deref().or(header.to.as_deref()) {
            tracing::debug!(conn = %conn_id, %code, "device-room: client conn torn down");
            conns.remove(conn_id);
            outbox.close(conn_id);
        }
        return;
    }
    if header.k == ECHO_KIND {
        if let Some(from) = header.from
            && payload.len() <= ECHO_PAYLOAD_MAX
        {
            let reply = DeviceFrameHeader::new(ECHO_KIND, ECHO_KIND).with_to(from.clone());
            match encode_device_frame(&reply, &payload) {
                Ok(frame) => outbox.urgent(Urgent::Echo(from), frame),
                Err(err) => tracing::error!(error = %err, "device-room: echo encode failed"),
            }
        }
        return;
    }
    if header.k == NUDGE_KIND && header.from.is_none() {
        #[derive(Deserialize, Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Nudge {
            chat_id: String,
            #[serde(default)]
            token: Option<String>,
        }
        match serde_json::from_slice::<Nudge>(&payload) {
            Ok(nudge) => {
                if on_nudge(nudge.chat_id.clone()) && nudge.token.is_some() {
                    if let Ok(frame) = encode_device_frame(
                        &DeviceFrameHeader::new(&nudge.chat_id, "nudgeAck"),
                        &payload,
                    ) {
                        outbox.urgent(Urgent::Nudge(nudge.chat_id), frame);
                    }
                }
            }
            Err(_) => tracing::warn!("device-room: malformed nudge — ignoring"),
        }
        return;
    }
    if header.k != RPC_KIND {
        return;
    }
    let Some(from) = header.from else {
        return;
    };
    if payload.len() <= UNWANTED_BYTES
        && let Ok(answer) = serde_json::from_slice::<crate::Unwanted>(&payload)
        && answer.unwanted
    {
        outbox.unwanted(&from, answer.id);
        return;
    }
    let device = header.from_device;
    let chunks = header.s == RPC_CHUNKS_STREAM;
    let conn = conns.entry(from.clone()).or_default().get_or_insert_with(|| {
        make_virtual_conn(
            service.clone(),
            from,
            device.clone(),
            chunks,
            outbox.clone(),
        )
    });
    if conn.device != device {
        tracing::warn!("device-room: a conn's verified device changed; dropping the frame");
        return;
    }
    let text = String::from_utf8_lossy(&payload).into_owned();
    if conn.in_tx.send(text).await.is_err() {
        tracing::warn!("device-room: virtual conn dispatch loop gone");
    }
}

pub struct DeviceLink {
    client: Arc<RpcClient>,
    closed_rx: watch::Receiver<Option<String>>,
    pump: tokio::task::JoinHandle<()>,
    last_used: Arc<Mutex<tokio::time::Instant>>,
    check: Arc<tokio::sync::Notify>,
}

impl DeviceLink {
    pub async fn connect(url: &str) -> Result<Self, RpcError> {
        Self::connect_seen(url).await.map(|(link, _)| link)
    }

    async fn connect_seen(url: &str) -> Result<(Self, Option<String>), RpcError> {
        let (ws, headers) = zeron_sync::dial::connect_link(url)
            .await
            .map_err(|e| RpcError::Transport(format!("device room unreachable: {e}")))?;
        let stamped = headers
            .get("x-zeron-caller-device")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok((Self::from_socket(ws), stamped))
    }

    fn from_socket<S>(ws: zeron_sync::socket::Connection<S>) -> Self
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(1);
        let (wire_in, mut wire_out) = mpsc::channel::<Vec<u8>>(1);
        let (out_tx, mut out_rx) = mpsc::channel::<String>(256);
        let (in_tx, in_rx) = mpsc::channel::<String>(256);
        let (closed_tx, closed_rx) = watch::channel::<Option<String>>(None);
        let last_used = Arc::new(Mutex::new(tokio::time::Instant::now()));
        let used = last_used.clone();
        let check = Arc::new(tokio::sync::Notify::new());
        let checked = check.clone();
        let client = Arc::new(RpcClient::new(out_tx, in_rx).telling_unwanted());
        let shared = client.shared();
        let calls = Arc::downgrade(&client);

        let pump = tokio::spawn(async move {
            let transport = zeron_sync::socket::pump_with_timing(
                ws,
                wire_rx,
                wire_in,
                WsMessage::Binary,
                binary_frame,
                client_ping_interval(),
                SILENCE_LEASE,
            );
            let protocol = async {
                let mut ping = zeron_sync::wake::beat_interval(client_ping_interval());
                let mut last_echo = tokio::time::Instant::now();
                let mut echo_seen = false;
                // By request, and without one from a host that sends one big answer at a time.
                let mut reassembling: HashMap<Option<u64>, Vec<u8>> = HashMap::new();
                let echo_frame =
                    encode_device_frame(&DeviceFrameHeader::new(ECHO_KIND, ECHO_KIND), &[])
                        .unwrap_or_default();
                // Written out of turn with reading: an answer already here must not lose to the
                // deadline while a slice of a picture is still going out.
                let mut outgoing = std::collections::VecDeque::from([echo_frame.clone()]);
                let mut echo_waits = true;
                let mut answer_by = None;
                loop {
                    let deadline = last_echo + client_echo_deadline();
                    let deadline = answer_by.map_or(deadline, |by| deadline.min(by));
                    tokio::select! {
                        room = wire_tx.reserve(), if !outgoing.is_empty() => {
                            let Ok(room) = room else {
                                break "connection lost".to_string();
                            };
                            if let Some(frame) = outgoing.pop_front() {
                                room.send(frame);
                            }
                            echo_waits = false;
                        }
                        frame = out_rx.recv(), if outgoing.len() < 2 => match frame {
                            Some(text) => {
                                *lock(&used) = tokio::time::Instant::now();
                                let header = DeviceFrameHeader::new(RPC_CHUNKS_STREAM, RPC_KIND);
                                let encoded = match encode_device_frame(&header, text.as_bytes()) {
                                    Ok(bytes) => bytes,
                                    Err(err) => {
                                        tracing::error!(error = %err, "device-room: frame encode failed");
                                        continue;
                                    }
                                };
                                outgoing.push_back(encoded);
                            }
                            None => {
                                break "closed".to_string();
                            }
                        },
                        message = wire_out.recv() => match message {
                            Some(bytes) => {
                                answer_by = None;
                                match decode_device_frame(&bytes) {
                                    Ok((header, payload)) if header.k == RELAY_KIND => {
                                        let code = relay_error_code(&payload)
                                            .unwrap_or_else(|| "relay error".into());
                                        tracing::info!(%code, "device-room: link down");
                                        break code;
                                    }
                                    Ok((header, payload)) if header.k == RPC_KIND => {
                                        last_echo = tokio::time::Instant::now();
                                        *lock(&used) = last_echo;
                                        let text = String::from_utf8_lossy(&payload).into_owned();
                                        if in_tx.send(text).await.is_err() {
                                            break "client dropped".to_string();
                                        }
                                    }
                                    Ok((header, payload)) if header.k == RPC_CHUNK_KIND => {
                                        last_echo = tokio::time::Instant::now();
                                        let (s, of) = match header.s.split_once(CHUNK_OF) {
                                            Some((s, id)) => (s, id.parse().ok()),
                                            None => (header.s.as_str(), None),
                                        };
                                        if of.is_some_and(|id| calls.upgrade().is_none_or(|client| !client.waits_for(id))) {
                                            reassembling.remove(&of);
                                            continue;
                                        }
                                        let held: usize = reassembling.values().map(Vec::len).sum();
                                        if held + payload.len() > MAX_REASSEMBLED_BYTES {
                                            break "reply too large".to_string();
                                        }
                                        reassembling.entry(of).or_default().extend_from_slice(&payload);
                                        // Fewer than that, and one that was ready would be among them.
                                        let in_line = of.is_none() || reassembling.len() >= outbox::BIG_TURNS;
                                        shared.piece_came(of, in_line);
                                        if s != CHUNK_LAST && s != CHUNK_LAST_GZIP {
                                            continue;
                                        }
                                        let whole = reassembling.remove(&of).unwrap_or_default();
                                        let text = if s == CHUNK_LAST {
                                            String::from_utf8_lossy(&whole).into_owned()
                                        } else {
                                            match unpack(&whole) {
                                                Ok(text) => text,
                                                Err(err) => break format!("an answer did not unpack: {err}"),
                                            }
                                        };
                                        if in_tx.send(text).await.is_err() {
                                            break "client dropped".to_string();
                                        }
                                    }
                                    // All that was asked here is lost, and what this device said it understands:
                                    // whoever still asks gets a new link.
                                    Ok((header, _)) if header.k == SESSION_KIND => {
                                        break "the host began a new session".to_string();
                                    }
                                    Ok((header, _)) if header.k == ECHO_KIND => {
                                        last_echo = tokio::time::Instant::now();
                                        echo_seen = true;
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        tracing::warn!(error = %err, "device-room: malformed frame");
                                    }
                                }
                            }
                            None => {
                                break "connection lost".to_string();
                            }
                        },
                        _ = ping.tick() => {
                            if !echo_waits {
                                outgoing.push_front(echo_frame.clone());
                                echo_waits = true;
                            }
                        }
                        _ = checked.notified() => {
                            if !echo_waits {
                                outgoing.push_front(echo_frame.clone());
                                echo_waits = true;
                            }
                            answer_by = Some(tokio::time::Instant::now() + CHECK_PATIENCE);
                        }
                        _ = tokio::time::sleep_until(deadline), if echo_seen && wire_out.is_empty() => {
                            tracing::warn!("device-room: host echo silent past deadline; link suspect");
                            break "host echo silent".to_string();
                        }
                    }
                }
            };
            let reason = tokio::select! {
                _ = transport => "connection lost".to_string(),
                reason = protocol => reason,
            };
            // A silent watch is use up to its end. Read while `in_tx` lives: without it the client lets go
            // of its calls.
            if calls.upgrade().is_some_and(|client| client.outstanding() > 0) {
                *lock(&used) = tokio::time::Instant::now();
            }
            let _ = closed_tx.send(Some(reason));
        });

        Self {
            client,
            closed_rx,
            pump,
            last_used,
            check,
        }
    }

    fn idle_for(&self, quiet: Duration) -> bool {
        self.client.outstanding() == 0 && lock(&self.last_used).elapsed() >= quiet
    }

    pub fn client(&self) -> Arc<RpcClient> {
        self.client.clone()
    }

    pub fn is_closed(&self) -> bool {
        self.closed_rx.borrow().is_some()
    }

    pub fn closed(&self) -> watch::Receiver<Option<String>> {
        self.closed_rx.clone()
    }
}

impl Drop for DeviceLink {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerLiveness {
    Live,
    Dark,
    Unknown,
}

pub type PeerLivenessProbe = Arc<dyn Fn(&str) -> PeerLiveness + Send + Sync>;

pub struct LinkCacheConfig {
    pub edge_url: String,
    pub token: Arc<dyn TokenSource>,
    pub cooldown_base: Duration,
    pub cooldown_max: Duration,
    pub probe_timeout: Duration,
    pub liveness: Option<PeerLivenessProbe>,
    pub caller_proof: Option<CallerProofFn>,
}

#[derive(Clone, Debug)]
pub struct CallerProof {
    pub device: String,
    pub key: String,
    pub signature: String,
}

pub type CallerProofFn = Arc<dyn Fn(&str, &str, i64) -> Option<CallerProof> + Send + Sync>;

pub fn caller_proof_message(target: &str, conn_id: &str, ts: i64) -> String {
    format!("zeron-device-link:v1:{target}:{conn_id}:{ts}")
}

fn caller_query(proof: &CallerProof, ts: i64) -> String {
    let safe = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !(safe(&proof.device) && safe(&proof.key) && safe(&proof.signature)) {
        return String::new();
    }
    format!(
        "&callerDevice={}&callerKey={}&callerTs={ts}&callerProof={}",
        proof.device, proof.key, proof.signature
    )
}

impl LinkCacheConfig {
    pub fn new(edge_url: impl Into<String>, token: Arc<dyn TokenSource>) -> Self {
        Self {
            edge_url: edge_url.into(),
            token,
            cooldown_base: Duration::from_secs(5),
            cooldown_max: Duration::from_secs(60),
            probe_timeout: Duration::from_secs(10),
            liveness: None,
            caller_proof: None,
        }
    }
}

const LINK_IDLE_CLOSE: Duration = Duration::from_secs(300);
const LINK_IDLE_SWEEP: Duration = Duration::from_secs(60);
/// A link that carried something this lately is dialed again by itself when it drops.
const LINK_IN_USE: Duration = Duration::from_secs(60);
/// A room that keeps dropping its links would otherwise be dialed without end: each dial succeeds, so no
/// cooldown ever starts.
const REDIAL_SPACING: Duration = Duration::from_secs(10);

const FAILURE_DECAY: Duration = Duration::from_secs(600);

#[derive(Default)]
struct DialState {
    failures: u32,
    last_failure: Option<Instant>,
    cooldown_until: Option<Instant>,
}

/// A burst of events only lags the channel: taking that for its end left the cache deaf for good, with
/// neither dead links nor dial waits cleared again.
fn ended(event: &Result<(), tokio::sync::broadcast::error::RecvError>) -> bool {
    matches!(event, Err(tokio::sync::broadcast::error::RecvError::Closed))
}

/// Another way to a device than its room, for calls that carry files. `None`: the room takes this one.
#[async_trait]
pub trait DirectWay: Send + Sync {
    async fn call(
        &self,
        device: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Option<Result<serde_json::Value, RpcError>>;
}

pub struct LinkCache {
    config: LinkCacheConfig,
    direct: std::sync::OnceLock<Arc<dyn DirectWay>>,
    revoked: watch::Sender<bool>,
    links: Mutex<HashMap<String, Arc<DeviceLink>>>,
    /// How often [`Self::close_all`] was called.
    closes: AtomicU64,
    linked: Arc<tokio::sync::Notify>,
    dialed: watch::Sender<u64>,
    dial_state: Mutex<HashMap<String, DialState>>,
    dial_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    redialed: Mutex<HashMap<String, tokio::time::Instant>>,
}

impl Drop for LinkCache {
    fn drop(&mut self) {
        self.linked.notify_one();
    }
}

impl LinkCache {
    pub fn new(config: LinkCacheConfig) -> Arc<Self> {
        let cache = Arc::new(Self {
            config,
            direct: std::sync::OnceLock::new(),
            revoked: watch::channel(false).0,
            links: Mutex::new(HashMap::new()),
            closes: AtomicU64::new(0),
            linked: Arc::new(tokio::sync::Notify::new()),
            dialed: watch::channel(0).0,
            dial_state: Mutex::new(HashMap::new()),
            dial_locks: Mutex::new(HashMap::new()),
            redialed: Mutex::new(HashMap::new()),
        });
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(Self::close_idle_links(
                Arc::downgrade(&cache),
                cache.linked.clone(),
            ));
        }
        if tokio::runtime::Handle::try_current().is_ok() {
            let weak = Arc::downgrade(&cache);
            tokio::spawn(async move {
                let mut wake = zeron_sync::wake::subscribe();
                let mut online = zeron_sync::wake::subscribe_online();
                let mut restored = zeron_sync::wake::subscribe_path_restored();
                let mut token_changes = weak
                    .upgrade()
                    .and_then(|cache| cache.config.token.subscribe());
                loop {
                    tokio::select! {
                        result = wake.recv() => {
                            if ended(&result) { return; }
                            let Some(cache) = weak.upgrade() else { return };
                            lock(&cache.links).clear();
                            lock(&cache.dial_state).clear();
                            tracing::info!("peer: links + cooldowns cleared after wake");
                        }
                        result = online.recv() => {
                            if ended(&result) { return; }
                            let Some(cache) = weak.upgrade() else { return };
                            lock(&cache.dial_state).clear();
                        }
                        result = restored.recv() => {
                            if ended(&result) { return; }
                            let Some(cache) = weak.upgrade() else { return };
                            cache.check_all();
                        }
                        _ = token_changed(&mut token_changes) => {
                            let Some(cache) = weak.upgrade() else { return };
                            let signed_out = match cache.config.token.token().await {
                                Ok(_) => false,
                                Err(TokenError::SignedOut) => true,
                                Err(TokenError::TemporarilyUnavailable(_)) => continue,
                            };
                            if signed_out {
                                cache.revoked.send_replace(true);
                                lock(&cache.links).clear();
                            } else {
                                cache.revoked.send_replace(false);
                            }
                            lock(&cache.dial_state).clear();
                            if signed_out {
                                tracing::info!("peer: credentials removed; links closed");
                            } else {
                                tracing::info!("peer: dial cooldowns cleared after token refresh");
                            }
                        }
                    }
                }
            });
        }
        cache
    }

    pub async fn client(self: &Arc<Self>, device_id: &str) -> Result<Arc<RpcClient>, RpcError> {
        let asker = Arc::new(());
        self.client_for(device_id, Arc::downgrade(&asker)).await
    }

    /// `asker` lives as long as somebody waits for it.
    async fn client_for(
        self: &Arc<Self>,
        device_id: &str,
        asker: Weak<()>,
    ) -> Result<Arc<RpcClient>, RpcError> {
        if *self.revoked.borrow() {
            return Err(RpcError::Transport("not signed in".into()));
        }
        if let Some(link) = self.cached(device_id) {
            return Ok(link.client());
        }
        if let Some(probe) = &self.config.liveness
            && probe(device_id) == PeerLiveness::Dark
        {
            return Err(RpcError::Transport(format!(
                "peer {device_id}: device is offline (no recent presence)"
            )));
        }
        // Its own task: a caller that stops waiting leaves the dial to the others who wait for it.
        let (cache, device) = (self.clone(), device_id.to_owned());
        tokio::spawn(async move { cache.dial_up(&device, asker).await })
            .await
            .map_err(|e| RpcError::Transport(format!("peer {device_id}: the dial broke off: {e}")))?
    }

    async fn dial_up(
        self: Arc<Self>,
        device_id: &str,
        asker: Weak<()>,
    ) -> Result<Arc<RpcClient>, RpcError> {
        let closes = self.closes.load(Ordering::Acquire);
        let dial_lock = {
            let mut locks = lock(&self.dial_locks);
            if locks.len() > 64 {
                locks.retain(|_, l| Arc::strong_count(l) > 1);
            }
            locks.entry(device_id.to_string()).or_default().clone()
        };
        let _guard = dial_lock.lock().await;
        if let Some(link) = self.cached(device_id) {
            return Ok(link.client());
        }
        if let Some(message) = self.cooling(device_id) {
            return Err(RpcError::Transport(message));
        }
        // The map holds the lock and so does this dial. More are callers in line behind it.
        let waited_for = || asker.strong_count() > 0 || Arc::strong_count(&dial_lock) > 2;
        let link = self
            .first_to_answer(device_id, waited_for)
            .await
            .inspect_err(|_| self.note_failure(device_id))?;
        lock(&self.dial_state).remove(device_id);
        let mut links = lock(&self.links);
        if *self.revoked.borrow() {
            return Err(RpcError::Transport("not signed in".into()));
        }
        if asker.strong_count() == 0 && self.closes.load(Ordering::Acquire) != closes {
            return Err(RpcError::Closed);
        }
        links.insert(device_id.to_string(), link.clone());
        drop(links);
        self.linked.notify_one();
        self.dialed.send_modify(|links| *links = links.wrapping_add(1));
        self.spawn_evictor(device_id.to_string(), &link);
        tracing::info!(device = %device_id, "peer: connected via device room");
        Ok(link.client())
    }

    /// A lost dial is silent until its limit, so the next one starts beside it, and the first to prove
    /// itself is kept. None follows the first to a device that has gone, nor, while nobody waits for it, to one
    /// that is not known to be there.
    async fn first_to_answer(
        &self,
        device_id: &str,
        waited_for: impl Fn() -> bool,
    ) -> Result<Arc<DeviceLink>, RpcError> {
        let mut dials = FuturesUnordered::new();
        let (mut started, mut most) = (0, DIAL_ATTEMPTS);
        let mut failed = None;
        let mut next = tokio::time::Instant::now();
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(next), if started < most => {
                    let there = self.config.liveness.as_ref().map_or(PeerLiveness::Live, |probe| probe(device_id));
                    let gone = there == PeerLiveness::Dark || there == PeerLiveness::Unknown && !waited_for();
                    if started > 0 && gone {
                        tracing::info!(device = %device_id, started, ?there, "peer: no further dial");
                        most = started;
                    } else {
                        dials.push(self.dial(device_id));
                        started += 1;
                        next = tokio::time::Instant::now() + DIAL_PATIENCE;
                    }
                }
                Some(dialed) = dials.next() => match dialed {
                    Ok(link) => return Ok(link),
                    Err(err) => {
                        tracing::info!(device = %device_id, started, error = %err, "peer: dial attempt failed");
                        next = next.min(tokio::time::Instant::now() + DIAL_RETRY_SPACING * started);
                        failed = Some(err);
                    }
                },
            }
            if started == most
                && dials.is_empty()
                && let Some(err) = failed.take()
            {
                return Err(err);
            }
        }
    }

    async fn close_idle_links(weak: std::sync::Weak<Self>, linked: Arc<tokio::sync::Notify>) {
        loop {
            let Some(cache) = weak.upgrade() else { return };
            let open = !lock(&cache.links).is_empty();
            drop(cache);
            if !open {
                linked.notified().await;
                continue;
            }
            tokio::time::sleep(LINK_IDLE_SWEEP).await;
            let Some(cache) = weak.upgrade() else { return };
            let mut links = lock(&cache.links);
            links.retain(|device, link| {
                let idle = link.idle_for(LINK_IDLE_CLOSE);
                if idle {
                    tracing::info!(device = %device, "peer: idle link closed");
                }
                !idle
            });
        }
    }

    /// Changes each time a link comes up, for whoever waits to try again.
    pub fn link_ups(&self) -> watch::Receiver<u64> {
        self.dialed.subscribe()
    }

    pub fn set_direct(&self, direct: Arc<dyn DirectWay>) {
        let _ = self.direct.set(direct);
    }

    /// [`DirectWay::call`], for a method both ends let through there.
    pub async fn call_direct(
        &self,
        device_id: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Option<Result<serde_json::Value, RpcError>> {
        let direct = self.direct.get()?;
        let mut revoked = self.revoked.subscribe();
        tokio::select! {
            biased;
            _ = revoked.wait_for(|revoked| *revoked) => None,
            answer = direct.call(device_id, method, params) => answer,
        }
    }

    /// The network changed under the links: one that stays silent is replaced in seconds, not at its next deadline.
    pub fn check_all(&self) {
        for link in lock(&self.links).values() {
            link.check.notify_one();
        }
    }

    /// A call over the link failed or ran out of time. That call may have used an earlier link, or the host
    /// may be slow at it: the one in use carries others' calls, so it goes only if it stays silent.
    pub fn invalidate(&self, device_id: &str) {
        if let Some(link) = self.cached(device_id) {
            link.check.notify_one();
        }
    }

    pub fn disconnect_all(&self) {
        self.revoked.send_replace(true);
        self.close_all();
    }

    pub fn close_all(&self) {
        self.closes.fetch_add(1, Ordering::AcqRel);
        lock(&self.links).clear();
        lock(&self.dial_state).clear();
    }

    pub fn reset_cooldown(&self, device_id: &str) {
        if lock(&self.dial_state).remove(device_id).is_some() {
            tracing::info!(device = %device_id, "peer: cooldown cleared (peer is alive)");
        }
    }

    fn cached(&self, device_id: &str) -> Option<Arc<DeviceLink>> {
        // A dead one is left to its evictor, which dials again when it was in use.
        lock(&self.links)
            .get(device_id)
            .filter(|link| !link.is_closed() && !link.client.is_closed())
            .cloned()
    }

    fn cooling(&self, device_id: &str) -> Option<String> {
        let state = lock(&self.dial_state);
        let entry = state.get(device_id)?;
        let until = entry.cooldown_until?;
        let now = Instant::now();
        if now >= until {
            return None;
        }
        Some(format!(
            "peer {device_id}: unreachable (backing off after {} failed dials; retrying in ~{}s)",
            entry.failures,
            (until - now).as_secs().max(1)
        ))
    }

    fn note_failure(&self, device_id: &str) {
        let mut state = lock(&self.dial_state);
        let entry = state.entry(device_id.to_string()).or_default();
        if entry
            .last_failure
            .is_some_and(|at| at.elapsed() > FAILURE_DECAY)
        {
            entry.failures = 0;
        }
        entry.last_failure = Some(Instant::now());
        entry.failures += 1;
        let backoff = self
            .config
            .cooldown_base
            .saturating_mul(1u32 << (entry.failures - 1).min(16))
            .min(self.config.cooldown_max);
        entry.cooldown_until = Some(Instant::now() + backoff);
    }

    async fn dial(&self, device_id: &str) -> Result<Arc<DeviceLink>, RpcError> {
        let token = self
            .config
            .token
            .token()
            .await
            .map_err(|e| RpcError::Transport(e.to_string()))?;
        let conn_id = uuid::Uuid::new_v4().to_string();
        let mut url = device_room_ws_url(
            &self.config.edge_url,
            device_id,
            "client",
            Some(&conn_id),
            &token,
        );
        let mut proved = false;
        if let Some(prove) = &self.config.caller_proof {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or_default();
            if let Some(proof) = prove(device_id, &conn_id, ts) {
                let query = caller_query(&proof, ts);
                proved = !query.is_empty();
                url.push_str(&query);
            }
        }
        tracing::info!(device = %device_id, "peer: dialing via device room");
        const DIAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
        let link = tokio::time::timeout(DIAL_CONNECT_TIMEOUT, DeviceLink::connect_seen(&url))
            .await
            .map_err(|_| RpcError::Transport(format!("peer {device_id}: connect timed out")))?;
        let (link, stamped) = link?;
        match &stamped {
            Some(id) => tracing::debug!(device = %device_id, "relay dial stamped as {id}"),
            None => tracing::debug!(device = %device_id, proof_sent = proved, "relay dial unstamped"),
        }
        let link = Arc::new(link);
        let client = link.client();
        let probe = client.call(crate::methods::LIST_HARNESSES, readiness_probe());
        tokio::time::timeout(self.config.probe_timeout, probe)
            .await
            .map_err(|_| {
                RpcError::Transport(format!("peer {device_id}: readiness check timed out"))
            })?
            .map_err(|e| {
                RpcError::Transport(format!("peer {device_id}: readiness check failed: {e}"))
            })?;
        Ok(link)
    }

    fn spawn_evictor(self: &Arc<Self>, device_id: String, link: &Arc<DeviceLink>) {
        let mut closed = link.closed();
        // The dial and its check are not use.
        let (used, proven) = (link.last_used.clone(), tokio::time::Instant::now());
        let cache = Arc::downgrade(self);
        let link_ptr = Arc::as_ptr(link) as usize;
        tokio::spawn(async move {
            loop {
                if closed.borrow().is_some() {
                    break;
                }
                if closed.changed().await.is_err() {
                    break;
                }
            }
            let Some(cache) = cache.upgrade() else { return };
            {
                let mut links = lock(&cache.links);
                if !links
                    .get(&device_id)
                    .is_some_and(|l| Arc::as_ptr(l) as usize == link_ptr)
                {
                    return;
                }
                links.remove(&device_id);
            }
            let used = *lock(&used);
            let redial = used > proven && used.elapsed() < LINK_IN_USE && cache.may_redial(&device_id);
            let reason = closed.borrow().clone().unwrap_or_default();
            tracing::info!(device = %device_id, %reason, redial, "peer: link dropped — evicting");
            if redial {
                let _ = cache.client_for(&device_id, Weak::new()).await;
            }
        });
    }

    fn may_redial(&self, device_id: &str) -> bool {
        if zeron_sync::wake::is_resting() || zeron_sync::wake::path_is_offline() {
            return false;
        }
        let mut redialed = lock(&self.redialed);
        redialed.retain(|_, at| at.elapsed() < REDIAL_SPACING);
        if redialed.contains_key(device_id) {
            return false;
        }
        redialed.insert(device_id.to_owned(), tokio::time::Instant::now());
        true
    }
}

#[cfg(test)]
mod tests {
    fn guard(inner: std::sync::Arc<dyn crate::RpcService>) -> super::RelayGuard {
        super::RelayGuard { inner, device: None, conn: "c1".into(), outbox: super::Outbox::new() }
    }

    #[test]
    fn a_stream_item_is_told_from_an_answer_as_the_server_writes_them() {
        let text = |frame: &crate::ServerFrame| serde_json::to_string(frame).unwrap();
        let item = crate::ServerFrame { id: 42, item: Some(serde_json::json!([1])), ..Default::default() };
        assert_eq!(super::outbox::answers(text(&item).as_bytes()), Some(super::outbox::Answers { id: 42, item: true }));
        let answer = crate::ServerFrame { id: 42, ok: Some(serde_json::json!({ "item": 1 })), ..Default::default() };
        assert_eq!(super::outbox::answers(text(&answer).as_bytes()), Some(super::outbox::Answers { id: 42, item: false }));
    }

    #[test]
    fn a_rejoin_jitters_within_what_its_relay_allows() {
        for _ in 0..200 {
            assert!(super::jitter(std::time::Duration::from_millis(100)).as_millis() < 100);
        }
        assert_eq!(super::jitter(std::time::Duration::ZERO), std::time::Duration::ZERO);
    }

    #[tokio::test]
    async fn relay_refuses_local_only_methods_and_serves_the_rest() {
        use crate::{RpcReply, RpcService, methods};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Echo(Arc<AtomicUsize>);
        #[async_trait::async_trait]
        impl RpcService for Echo {
            async fn handle(
                &self,
                method: &str,
                _params: serde_json::Value,
            ) -> Result<RpcReply, crate::RpcError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(RpcReply::Value(serde_json::json!(method)))
            }
        }

        let reached = Arc::new(AtomicUsize::new(0));
        let guard = guard(Arc::new(Echo(reached.clone())));
        assert!(crate::local_only(methods::ACCESS_TOKEN));
        match guard
            .handle(methods::ACCESS_TOKEN, serde_json::json!({}))
            .await
        {
            Err(crate::RpcError::Failed(message)) => assert!(message.contains("local IPC")),
            _ => panic!("a peer must never get the device's bearer"),
        }
        assert_eq!(
            reached.load(Ordering::SeqCst),
            0,
            "refused before the service"
        );

        for method in [
            methods::LIST_HARNESSES,
            methods::AUTH_STATUS,
            methods::SIGN_IN,
        ] {
            assert!(!crate::local_only(method));
            match guard.handle(method, serde_json::json!({})).await {
                Ok(RpcReply::Value(value)) => assert_eq!(value, serde_json::json!(method)),
                _ => panic!("{method} passes through the relay unchanged"),
            }
        }
        assert_eq!(reached.load(Ordering::SeqCst), 3);

        let as_device = |device: &str| super::RelayGuard {
            device: Some(device.to_owned()),
            ..super::tests::guard(Arc::new(Echo(reached.clone())))
        };
        for method in [methods::UPSERT_MCP_SERVER, methods::RELAY_MCP_AUTH_CALLBACK, methods::UNINSTALL_SKILL] {
            match guard.handle(method, serde_json::json!({})).await {
                Err(crate::RpcError::Capability(code)) => assert_eq!(code, crate::DEVICE_UNPROVEN, "{method}"),
                Err(other) => panic!("{method}: {other}"),
                Ok(_) => panic!("an unproven peer reached {method}"),
            }
            match as_device("cloud-runner-1").handle(method, serde_json::json!({})).await {
                Err(crate::RpcError::Failed(message)) => assert!(message.contains("Cloud"), "{message}"),
                Err(other) => panic!("{method}: {other}"),
                Ok(_) => panic!("a Cloud runner reached {method}"),
            }
            as_device("ios-phone-1").handle(method, serde_json::json!({})).await.expect(method);
        }
        assert_eq!(reached.load(Ordering::SeqCst), 6, "only the proven phone reached them");
    }

    #[tokio::test]
    async fn relay_carries_peers_approvals_but_not_paths_signing_or_templates() {
        use crate::{RpcReply, RpcService, methods};
        use std::sync::{Arc, Mutex};

        struct Seen(Arc<Mutex<Vec<(String, crate::Caller)>>>);
        #[async_trait::async_trait]
        impl RpcService for Seen {
            async fn handle(
                &self,
                method: &str,
                _params: serde_json::Value,
            ) -> Result<RpcReply, crate::RpcError> {
                self.0.lock().unwrap().push((method.to_owned(), crate::caller()));
                Ok(RpcReply::Value(serde_json::json!({})))
            }
        }

        let seen = Arc::new(Mutex::new(Vec::new()));
        let guard = guard(Arc::new(Seen(seen.clone())));
        let hash = "ab".repeat(32);
        for (method, params) in [
            (methods::REVIEW_TEMPLATE, serde_json::json!({"pending": "x", "hash": hash})),
            (methods::SIGN_PLUGIN, serde_json::json!({"id": "x"})),
            (methods::DECIDE_TEMPLATE, serde_json::json!({"pending": "x", "allow": true, "hash": hash})),
            (methods::INSTALL_PLUGIN, serde_json::json!({"path": "/tmp/x.zeron-plugin"})),
        ] {
            assert!(
                guard.handle(method, params.clone()).await.is_err(),
                "a peer must not reach {method} {params}"
            );
        }
        assert!(seen.lock().unwrap().is_empty(), "refused before the service");

        let reached = [
            (methods::DECIDE_PLUGIN, serde_json::json!({"id": "x", "allow": false, "hash": hash})),
            (methods::DECIDE_PLUGIN, serde_json::json!({"id": "x", "allow": true, "hash": hash, "review": "r"})),
            (methods::REVIEW_PLUGIN, serde_json::json!({"id": "x", "hash": hash})),
            (methods::SET_PLUGIN_OFF, serde_json::json!({"id": "x", "off": true})),
            (methods::INSTALL_PLUGIN, serde_json::json!({"url": "https://example.com/x.zeron-plugin"})),
            (methods::STAGE_PLUGIN_PACKAGE, serde_json::json!({"data": ""})),
            (methods::INSTALL_PLUGIN, serde_json::json!({"upload": "u", "name": "x.zeron-plugin"})),
        ];
        let count = reached.len();
        for (method, params) in reached {
            guard.handle(method, params).await.expect(method);
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), count);
        assert!(
            seen.iter().all(|(_, caller)| matches!(caller, crate::Caller::Peer { .. })),
            "served as a peer: {seen:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn blocked_relay_upload_closes_link_and_fails_pending_rpc() {
        use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};
        let (client, _peer) = tokio::io::duplex(64);
        let (client, progress) = zeron_sync::socket::ProgressIo::new(client);
        let socket = zeron_sync::socket::Connection {
            socket: WebSocketStream::from_raw_socket(client, Role::Client, None).await,
            progress,
        };
        let link = DeviceLink::from_socket(socket);
        let client = link.client();
        let request = client.call(
            "test.upload",
            serde_json::json!({"bytes": "x".repeat(4096)}),
        );
        let result = tokio::time::timeout(SILENCE_LEASE + Duration::from_secs(1), request)
            .await
            .expect("blocked upload stranded the RPC");
        assert!(matches!(result, Err(RpcError::Closed)));
        assert!(link.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_with_a_silent_watch_on_it_was_in_use_until_it_dropped() {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};
        let (client, host) = tokio::io::duplex(4096);
        let (client, progress) = zeron_sync::socket::ProgressIo::new(client);
        let link = DeviceLink::from_socket(zeron_sync::socket::Connection {
            socket: WebSocketStream::from_raw_socket(client, Role::Client, None).await,
            progress,
        });
        let host = tokio::spawn(async move {
            let mut host = WebSocketStream::from_raw_socket(host, Role::Server, None).await;
            while let Some(Ok(frame)) = host.next().await {
                if let WsMessage::Binary(bytes) = frame
                    && decode_device_frame(&bytes).unwrap().0.k == ECHO_KIND
                {
                    host.send(WsMessage::Binary(bytes)).await.unwrap();
                }
            }
        });
        let _watch = link.client().subscribe_scoped("Watch", serde_json::json!({})).await.unwrap();
        tokio::time::sleep(LINK_IN_USE * 2).await;
        assert!(lock(&link.last_used).elapsed() > LINK_IN_USE, "nothing crossed it since");
        host.abort();
        let mut closed = link.closed();
        closed.wait_for(Option::is_some).await.unwrap();
        assert_eq!(lock(&link.last_used).elapsed(), Duration::ZERO);
    }

    /// Answers "Text" with that many bytes that hardly compress, after `wait` seconds, and "Source" with code.
    struct Library;

    fn text_of(bytes: usize) -> String {
        let mut state = 1u32;
        std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            char::from(b'0' + (state >> 26) as u8)
        })
        .map(|c| if c == '\\' { '~' } else { c })
        .take(bytes)
        .collect()
    }

    #[async_trait]
    impl RpcService for Library {
        async fn handle(&self, method: &str, params: serde_json::Value) -> Result<crate::RpcReply, RpcError> {
            match method {
                "Text" => {}
                "Source" => return Ok(crate::RpcReply::Value(include_str!("lib.rs").into())),
                crate::methods::WATCH_CHECKOUT_CHANGE_REQUEST => {
                    let sizes: Vec<usize> = serde_json::from_value(params).unwrap();
                    let items = sizes.into_iter().map(|bytes| serde_json::Value::from(text_of(bytes)));
                    return Ok(crate::RpcReply::Stream(futures::stream::iter(items).boxed()));
                }
                _ => std::future::pending::<()>().await,
            }
            tokio::time::sleep(Duration::from_secs(params["wait"].as_u64().unwrap_or(0))).await;
            Ok(crate::RpcReply::Value(text_of(params["bytes"].as_u64().unwrap() as usize).into()))
        }
    }

    const UPLINK: f64 = 45_000.0;

    /// A link to a host whose uplink carries [`UPLINK`] bytes a second.
    async fn slow_link() -> DeviceLink {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};
        let (client, room) = tokio::io::duplex(4096);
        let (client, progress) = zeron_sync::socket::ProgressIo::new(client);
        let link = DeviceLink::from_socket(zeron_sync::socket::Connection {
            socket: WebSocketStream::from_raw_socket(client, Role::Client, None).await,
            progress,
        });
        tokio::spawn(async move {
            let (mut to_client, mut from_client) =
                WebSocketStream::from_raw_socket(room, Role::Server, None).await.split();
            let outbox = Outbox::new();
            let service: Arc<dyn RpcService> = Arc::new(Library);
            let on_nudge: NudgeHandler = Arc::new(|_| true);
            let mut conns = HashMap::new();
            let hears = async {
                while let Some(Ok(frame)) = from_client.next().await {
                    let WsMessage::Binary(bytes) = frame else { continue };
                    let (mut header, payload) = decode_device_frame(&bytes).unwrap();
                    header.from = Some("c1".into());
                    let bytes = encode_device_frame(&header, &payload).unwrap();
                    handle_host_frame(&bytes, &mut conns, &service, &outbox, &on_nudge).await;
                }
            };
            let answers = async {
                loop {
                    let frame = outbox.next().await;
                    tokio::time::sleep(Duration::from_secs_f64(frame.len() as f64 / UPLINK)).await;
                    if to_client.send(WsMessage::Binary(frame)).await.is_err() {
                        return;
                    }
                }
            };
            tokio::select! {
                _ = hears => {}
                _ = answers => {}
            }
        });
        link
    }

    const QUIET: Duration = Duration::from_secs(30);
    const MOST: Duration = Duration::from_secs(600);

    #[tokio::test(start_paused = true)]
    async fn a_big_answer_ends_only_when_nothing_arrives() {
        let link = slow_link().await;
        let client = link.client();
        let asked = tokio::time::Instant::now();
        let big = serde_json::json!({ "bytes": 5_000_000 });
        let answer = client.call_while_arriving("Text", big, QUIET, MOST).await;
        assert_eq!(answer.unwrap().unwrap().as_str().unwrap().len(), 5_000_000);
        println!("5 MB at 45 KB/s arrived after {:?}", asked.elapsed());
        assert!(asked.elapsed() > QUIET);

        let asked = tokio::time::Instant::now();
        let hung = client.call_while_arriving("Hangs", serde_json::json!({}), QUIET, MOST).await;
        assert!(hung.is_none());
        assert_eq!(asked.elapsed().as_secs(), QUIET.as_secs());
        assert_eq!(client.outstanding(), 0, "a call given up holds no link open");
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_call_ends_beside_answers_that_arrive_and_one_that_waits_its_turn_does_not() {
        let link = slow_link().await;
        let client = link.client();
        client.call(crate::methods::LIST_HARNESSES, readiness_probe()).await.unwrap();
        for (askers, pause) in [(1, 5), (6, 0)] {
            let others: Vec<_> = (0..askers)
                .map(|_| {
                    let client = link.client();
                    tokio::spawn(async move {
                        loop {
                            let _ = client.call("Text", serde_json::json!({ "bytes": 31_000 })).await;
                            tokio::time::sleep(Duration::from_secs(pause)).await;
                        }
                    })
                })
                .collect();
            let asked = tokio::time::Instant::now();
            let hung = client.call_while_arriving("Hangs", serde_json::json!({}), QUIET, MOST).await;
            println!("hung beside {askers} asking for 31 KB every {pause} s: ended after {:?}", asked.elapsed());
            assert!(hung.is_none());
            assert!(asked.elapsed() <= if askers == 1 { QUIET } else { QUIET * 2 });
            for other in others {
                other.abort();
            }
        }

        let megabyte = || serde_json::json!({ "bytes": 1_000_000 });
        let four = futures::future::join_all((0..4).map(|_| client.call("Text", megabyte())));
        let fifth = client.call_while_arriving("Text", megabyte(), QUIET, MOST);
        let (_, fifth) = tokio::join!(four, fifth);
        assert!(fifth.is_some_and(|fifth| fifth.is_ok()));
    }

    #[tokio::test(start_paused = true)]
    async fn answers_are_packed_for_a_device_that_said_it_unpacks() {
        let source = include_str!("lib.rs");
        let timed = async |client: Arc<RpcClient>| {
            // The short one is a single piece, and must not land in the middle of the long one.
            let long = client.call("Text", serde_json::json!({ "bytes": 100_000 }));
            let code = client.call("Source", serde_json::Value::Null);
            let short = client.call("Text", serde_json::json!({ "bytes": 4_500 }));
            let (long, code, short) = tokio::join!(long, code, short);
            assert_eq!(long.unwrap(), text_of(100_000));
            assert_eq!(code.unwrap(), source);
            assert_eq!(short.unwrap(), text_of(4_500));
            let asked = tokio::time::Instant::now();
            assert_eq!(client.call("Source", serde_json::Value::Null).await.unwrap(), source);
            asked.elapsed()
        };
        let link = slow_link().await;
        let plain = timed(link.client()).await;
        link.client().call(crate::methods::LIST_HARNESSES, readiness_probe()).await.unwrap();
        let packed = timed(link.client()).await;
        println!("{} KB of code: {plain:?} plain, {packed:?} packed", source.len() / 1000);
        assert!(packed < plain / 2);
        assert!(unpack(&pack(source.to_owned()).unwrap()).is_ok_and(|text| text == source));
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_list_does_not_wait_for_the_big_answers_before_it() {
        let list_behind = async |client: &RpcClient, bigs: usize| {
            let asked = tokio::time::Instant::now();
            let big = |_| client.call("Text", serde_json::json!({ "bytes": 1_000_000 }));
            let list = async {
                let list = client.call("Text", serde_json::json!({ "bytes": 31_000 })).await;
                (list.unwrap(), asked.elapsed())
            };
            let bigs = futures::future::join_all((0..bigs).map(big));
            let (bigs, (list, after)) = tokio::join!(bigs, list);
            assert_eq!(list, text_of(31_000));
            assert!(bigs.into_iter().all(|big| big.unwrap() == text_of(1_000_000)));
            after
        };
        let link = slow_link().await;
        let in_line = list_behind(&link.client(), 1).await;
        link.client().call(crate::methods::LIST_HARNESSES, readiness_probe()).await.unwrap();
        let in_turns = list_behind(&link.client(), 1).await;
        println!("31 KB behind 1 MB: {in_line:?} in line, {in_turns:?} in turns");
        assert!(in_line > Duration::from_secs(20));
        assert!(in_turns < Duration::from_secs(3));
        assert!(list_behind(&link.client(), 5).await < in_line * 4, "the fifth of them waits for one to end");
    }

    #[tokio::test(start_paused = true)]
    async fn a_watchs_items_arrive_in_order_behind_a_big_answer() {
        for says_ids in [false, true] {
            let link = slow_link().await;
            let client = link.client();
            if says_ids {
                client.call(crate::methods::LIST_HARNESSES, readiness_probe()).await.unwrap();
            }
            let sizes = [30_000usize, 31_000, 2_000];
            let big = client.call("Text", serde_json::json!({ "bytes": 200_000 }));
            let watch = async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let method = crate::methods::WATCH_CHECKOUT_CHANGE_REQUEST;
                let mut items = client.subscribe_checked(method, serde_json::json!(sizes)).await.unwrap();
                let mut came = Vec::new();
                while let Some(item) = tokio::time::timeout(QUIET, items.recv()).await.unwrap() {
                    came.push(item.as_str().unwrap().len());
                    if came.len() == sizes.len() {
                        break;
                    }
                }
                came
            };
            let (big, came) = tokio::join!(big, watch);
            assert_eq!(big.unwrap(), text_of(200_000));
            assert_eq!(came, sizes, "ids: {says_ids}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_nobody_waits_for_gives_the_link_back() {
        let old = slow_link().await;
        abandon_three(&old).await;
        let new = slow_link().await;
        new.client().call(crate::methods::LIST_HARNESSES, readiness_probe()).await.unwrap();
        abandon_three(&new).await;
    }

    async fn abandon_three(link: &DeviceLink) {
        let client = link.client();
        let give_up = |params, after| {
            let client = client.clone();
            async move {
                let call = client.call("Text", params);
                assert!(tokio::time::timeout(Duration::from_secs(after), call).await.is_err());
            }
        };
        let megabyte = || serde_json::json!({ "bytes": 1_000_000 });
        // One partly out, one waiting behind it, one whose handler is still at work.
        tokio::join!(
            give_up(megabyte(), 5),
            give_up(megabyte(), 5),
            give_up(serde_json::json!({ "bytes": 1_000_000, "wait": 6 }), 5),
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        let asked = tokio::time::Instant::now();
        let next = client.call("Text", serde_json::json!({ "bytes": 31_000 })).await.unwrap();
        println!("31 KB after three abandoned answers of 1 MB took {:?}", asked.elapsed());
        assert_eq!(next.as_str().unwrap(), text_of(31_000), "nothing of theirs is in it");
        assert!(asked.elapsed() < Duration::from_secs(2));
        assert_eq!(client.outstanding(), 0);
    }

    /// The network as the system reports it is the whole process's.
    fn network_goes_and_comes_back() {
        zeron_sync::wake::set_path_online(false);
        zeron_sync::wake::set_path_online(true);
    }

    #[tokio::test(start_paused = true)]
    async fn a_network_that_is_back_puts_the_open_sockets_to_the_test() {
        use futures::{SinkExt, StreamExt};
        use std::sync::atomic::AtomicBool;
        use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};
        let answers = Arc::new(AtomicBool::new(true));
        let socket = async |answers: Arc<AtomicBool>| {
            let (ours, room) = tokio::io::duplex(4096);
            let (ours, progress) = zeron_sync::socket::ProgressIo::new(ours);
            tokio::spawn(async move {
                let mut room = WebSocketStream::from_raw_socket(room, Role::Server, None).await;
                while let Some(Ok(frame)) = room.next().await {
                    let answer = match frame {
                        WsMessage::Text(_) => WsMessage::Text("pong".into()),
                        frame => frame,
                    };
                    if answers.load(Ordering::Acquire) {
                        let _ = room.send(answer).await;
                    }
                }
            });
            zeron_sync::socket::Connection {
                socket: WebSocketStream::from_raw_socket(ours, Role::Client, None).await,
                progress,
            }
        };
        let room = socket(answers.clone()).await;
        let host = tokio::spawn(async move {
            let (service, on_nudge) = (Arc::new(Library) as Arc<dyn RpcService>, Arc::new(|_| true) as NudgeHandler);
            serve_room(room, &service, &on_nudge, &mut Conns::new()).await
        });
        let links = LinkCache::new(LinkCacheConfig::new("http://nowhere", Arc::new(crate::StaticToken("t".into()))));
        let link = Arc::new(DeviceLink::from_socket(socket(answers.clone()).await));
        lock(&links.links).insert("dev-a".into(), link.clone());
        tokio::time::sleep(Duration::from_secs(1)).await;

        network_goes_and_comes_back();
        tokio::time::sleep(SILENCE_LEASE * 2).await;
        assert!(!host.is_finished() && !link.is_closed(), "both answered and stay");

        answers.store(false, Ordering::Release);
        network_goes_and_comes_back();
        let gone = tokio::time::Instant::now();
        assert_eq!(host.await.unwrap(), "nothing came from the room after the network was back");
        println!("a dead host session ended {:?} after the network was back", gone.elapsed());
        let mut closed = link.closed();
        closed.wait_for(Option::is_some).await.unwrap();
        assert!(gone.elapsed() <= CHECK_PATIENCE + Duration::from_secs(1), "{:?}", gone.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_link_releases_a_blocked_transport() {
        use tokio::io::AsyncReadExt;
        use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};
        let (client, mut peer) = tokio::io::duplex(8);
        let (client, progress) = zeron_sync::socket::ProgressIo::new(client);
        let socket = zeron_sync::socket::Connection {
            socket: WebSocketStream::from_raw_socket(client, Role::Client, None).await,
            progress,
        };
        let link = DeviceLink::from_socket(socket);
        tokio::task::yield_now().await;
        drop(link);
        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(1), peer.read_to_end(&mut received))
            .await
            .expect("dropping the link leaked the socket")
            .unwrap();
        assert!(!received.is_empty());
    }

    use super::*;

    fn header(s: &str, k: &str) -> DeviceFrameHeader {
        DeviceFrameHeader::new(s, k)
    }

    #[test]
    fn round_trips_header_and_payload() {
        let payload = [1u8, 2, 3, 250, 255];
        let h = header("term-42", "term").with_to("conn-9");
        let frame = encode_device_frame(&h, &payload).expect("encode");
        let (decoded, out) = decode_device_frame(&frame).expect("decode");
        assert_eq!(decoded, h);
        assert_eq!(out, payload);
    }

    #[test]
    fn handles_empty_payloads_and_long_headers() {
        let mut h = header(&"x".repeat(200), "rpc");
        h.from = Some("conn-1".into());
        let frame = encode_device_frame(&h, &[]).expect("encode");
        let json_len = serde_json::to_vec(&h).expect("json").len();
        assert!(json_len > 0x7f, "vector must exercise multi-byte uleb128");
        assert_eq!(frame[0], (json_len & 0x7f) as u8 | 0x80);
        assert_eq!(frame[1], (json_len >> 7) as u8);
        let (decoded, out) = decode_device_frame(&frame).expect("decode");
        assert_eq!(decoded, h);
        assert!(out.is_empty());
    }

    #[test]
    fn byte_parity_with_ts_encoder() {
        let frame = encode_device_frame(&header("a", "rpc"), &[1, 2]).expect("encode");
        let expected_json = br#"{"s":"a","k":"rpc"}"#;
        assert_eq!(frame[0] as usize, expected_json.len());
        assert_eq!(&frame[1..1 + expected_json.len()], expected_json);
        assert_eq!(&frame[1 + expected_json.len()..], &[1, 2]);

        let routed =
            encode_device_frame(&header("s1", "term").with_to("c9"), b"x").expect("encode");
        let expected = br#"{"s":"s1","k":"term","to":"c9"}"#;
        assert_eq!(routed[0] as usize, expected.len());
        assert_eq!(&routed[1..1 + expected.len()], expected);
    }

    #[test]
    fn decodes_relay_control_payloads() {
        let payload = br#"{"error":"host_offline"}"#;
        assert_eq!(relay_error_code(payload).as_deref(), Some(HOST_OFFLINE));
        assert_eq!(relay_error_code(b"not json"), None);
    }

    #[test]
    fn rejects_malformed_frames() {
        assert!(decode_device_frame(&[]).is_err());
        assert!(decode_device_frame(&[0x85]).is_err());
        assert!(decode_device_frame(&[10, b'{']).is_err());
        let mut minimal = vec![15u8];
        minimal.extend_from_slice(br#"{"s":"a","k":"b"}"#[..15].as_ref());
        assert!(decode_device_frame(&minimal).is_err());
        let mut valid = vec![17u8];
        valid.extend_from_slice(br#"{"s":"a","k":"b"}"#);
        valid.push(9);
        let (h, p) = decode_device_frame(&valid).expect("valid minimal frame");
        assert_eq!((h.s.as_str(), h.k.as_str()), ("a", "b"));
        assert_eq!(p, vec![9]);
        assert!(decode_device_frame(&[0xff, 0xff, 0xff, 0xff, 0xff, 0x01]).is_err());
    }

    #[tokio::test]
    async fn the_edge_verified_device_reaches_the_service() {
        use crate::{RpcReply, RpcService};
        use std::sync::Mutex;

        struct Seen(Arc<Mutex<Vec<crate::Caller>>>);
        #[async_trait::async_trait]
        impl RpcService for Seen {
            async fn handle(&self, _method: &str, _params: serde_json::Value) -> Result<RpcReply, crate::RpcError> {
                self.0.lock().unwrap().push(crate::caller());
                Ok(RpcReply::Value(serde_json::json!({})))
            }
        }

        let wire = br#"{"s":"rpc","k":"rpc","from":"c1","fromDevice":"device-a"}"#;
        let header: DeviceFrameHeader = serde_json::from_slice(wire).unwrap();
        assert_eq!(header.from_device.as_deref(), Some("device-a"));
        let encoded = encode_device_frame(&header, b"").unwrap();
        assert_eq!(decode_device_frame(&encoded).unwrap().0, header);

        let seen = Arc::new(Mutex::new(Vec::new()));
        let service: Arc<dyn RpcService> = Arc::new(Seen(seen.clone()));
        let outbox = Outbox::new();
        let on_nudge: NudgeHandler = Arc::new(|_| true);
        let mut conns = HashMap::new();
        let frame = |from: &str, device: Option<&str>, id: u64| {
            let mut header = DeviceFrameHeader::new(RPC_KIND, RPC_KIND);
            header.from = Some(from.into());
            header.from_device = device.map(str::to_owned);
            let call = serde_json::json!({"id": id, "method": "ListPlugins", "params": {}}).to_string();
            encode_device_frame(&header, call.as_bytes()).unwrap()
        };
        handle_host_frame(&frame("c1", Some("device-a"), 1), &mut conns, &service, &outbox, &on_nudge).await;
        handle_host_frame(&frame("c2", None, 1), &mut conns, &service, &outbox, &on_nudge).await;
        handle_host_frame(&frame("c1", Some("device-b"), 2), &mut conns, &service, &outbox, &on_nudge).await;
        for _ in 0..50 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen.contains(&crate::Caller::Peer { device: Some("device-a".into()) }), "{seen:?}");
        assert!(seen.contains(&crate::Caller::Peer { device: None }), "{seen:?}");
    }

    #[test]
    fn a_dial_carries_its_proof() {
        let proof = CallerProof { device: "dev-a".into(), key: "K_ey-1".into(), signature: "s1g_-".into() };
        assert_eq!(
            caller_query(&proof, 1700000000000),
            "&callerDevice=dev-a&callerKey=K_ey-1&callerTs=1700000000000&callerProof=s1g_-"
        );
        let odd = CallerProof { device: "dev a&x=1".into(), ..proof };
        assert_eq!(caller_query(&odd, 1), "");
        assert_eq!(caller_proof_message("dev-b", "c1", 5), "zeron-device-link:v1:dev-b:c1:5");
    }

    #[test]
    fn ws_url_shapes() {
        let url = device_room_ws_url(
            "https://edge.example/",
            "dev-1",
            "client",
            Some("c1"),
            "tok",
        );
        assert_eq!(
            url,
            "wss://edge.example/device/dev-1/ws?role=client&connId=c1&token=tok"
        );
        let host = device_room_ws_url("http://localhost:26640", "d", "host", None, "t");
        assert_eq!(host, "ws://localhost:26640/device/d/ws?role=host&token=t");
    }
}
