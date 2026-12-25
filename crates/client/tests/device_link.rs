//! A phone and a host on either side of the edge, each behind a wire with its own speed, delay and faults.
//! The ignored tests measure; run them with `--ignored --nocapture --test-threads=1` (`RIG_SIZES="500 KB"` for one size).
mod support;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use serde_json::json;
use support::mock_edge::MockEdge;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeron_client::events::NullListener;
use zeron_client::{Client, ClientConfig, Credentials, OutgoingAttachment, SendRequest};
use zeron_doc::RegistryDoc;
use zeron_proto::{Chat, Device, Space};
use zeron_rpc::{RpcError, RpcReply, methods as m};
use zeron_sync::RegistryClient;

const HOST: &str = "dev-mac";
const CHAT: &str = "chat-rig";
const SPACE: &str = "space-rig";

/// Shared by every connection through the wire, as one uplink is.
struct Lane {
    rate: AtomicU64,
    free_at: Mutex<Instant>,
}

impl Lane {
    fn new(rate: u64) -> Arc<Self> {
        Arc::new(Self {
            rate: AtomicU64::new(rate),
            free_at: Mutex::new(Instant::now()),
        })
    }
    async fn take(&self, bytes: usize) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let until = {
            let mut at = self.free_at.lock().unwrap();
            *at = (*at).max(Instant::now()) + Duration::from_secs_f64(bytes as f64 / rate as f64);
            *at
        };
        tokio::time::sleep_until(until.into()).await;
    }
}

struct Wire {
    port: u16,
    cut: tokio::sync::broadcast::Sender<()>,
    /// Connections open when it was set carry nothing more; later ones do.
    hole: Arc<AtomicUsize>,
    opened: Arc<AtomicUsize>,
    dead: Arc<AtomicBool>,
}

impl Wire {
    async fn to(upstream: String, up: u64, down: u64, delay: Duration) -> Self {
        // A network takes what the rate allows and no more: buffers here would only add seconds of their own.
        let listener = small(tokio::net::TcpSocket::new_v4().unwrap());
        listener.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = listener.listen(64).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (up, down) = (Lane::new(up), Lane::new(down));
        let (cut, _) = tokio::sync::broadcast::channel(4);
        let hole = Arc::new(AtomicUsize::new(0));
        let opened = Arc::new(AtomicUsize::new(0));
        let dead = Arc::new(AtomicBool::new(false));
        let (u, c, h, o, x) = (up, cut.clone(), hole.clone(), opened.clone(), dead.clone());
        tokio::spawn(async move {
            while let Ok((near, _)) = listener.accept().await {
                if x.load(Ordering::Relaxed) {
                    continue;
                }
                let far = small(tokio::net::TcpSocket::new_v4().unwrap());
                let Ok(far) = far.connect(upstream.parse().unwrap()).await else {
                    continue;
                };
                let n = o.fetch_add(1, Ordering::Relaxed) + 1;
                let (nr, nw) = near.into_split();
                let (fr, fw) = far.into_split();
                let mut cut = c.subscribe();
                let a = tokio::spawn(carry(nr, fw, u.clone(), delay, h.clone(), n));
                let b = tokio::spawn(carry(fr, nw, down.clone(), delay, h.clone(), n));
                tokio::spawn(async move {
                    let (sa, sb) = (a.abort_handle(), b.abort_handle());
                    tokio::select! {
                        _ = cut.recv() => {}
                        _ = a => {}
                        _ = b => {}
                    }
                    sa.abort();
                    sb.abort();
                });
            }
        });
        Self {
            port,
            cut,
            hole,
            opened,
            dead,
        }
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

fn small(socket: tokio::net::TcpSocket) -> tokio::net::TcpSocket {
    socket.set_recv_buffer_size(8 * 1024).unwrap();
    socket
}

async fn carry(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    lane: Arc<Lane>,
    delay: Duration,
    hole: Arc<AtomicUsize>,
    n: usize,
) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(Instant, Vec<u8>)>(1024);
    let out = tokio::spawn(async move {
        while let Some((due, bytes)) = rx.recv().await {
            tokio::time::sleep_until(due.into()).await;
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
    });
    let mut buf = vec![0u8; 1400];
    loop {
        let read = match from.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if hole.load(Ordering::Relaxed) >= n {
            std::future::pending::<()>().await;
        }
        lane.take(read).await;
        if tx
            .send((Instant::now() + delay, buf[..read].to_vec()))
            .await
            .is_err()
        {
            break;
        }
    }
    drop(tx);
    let _ = out.await;
}

#[derive(Default)]
struct Host {
    started: Mutex<Option<Instant>>,
    first_chunk: Mutex<Option<Duration>>,
    committed: Mutex<Option<Duration>>,
    chunks: Mutex<BTreeMap<(String, u64), usize>>,
    chunk_calls: AtomicUsize,
    probe_delay: Mutex<Duration>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    pieces_asked: Mutex<Vec<u64>>,
    /// Sends 384 KB at a time and names no size or revision, as hosts did.
    old: AtomicBool,
    sessions: tokio::sync::watch::Sender<Vec<serde_json::Value>>,
}

fn session_row(i: usize, tick: u64) -> serde_json::Value {
    json!({
        "chatId": format!("{i:08x}-5c9b-4982-a101-731bee1801fb"), "deviceId": HOST,
        "status": if i % 4 == 0 { "working" } else { "idle" }, "heldBySubagents": false, "compacting": false,
        "startedAt": "2026-12-22T05:50:08.892712Z", "updatedAt": format!("2026-12-22T05:50:{:02}.{:06}Z", tick / 1000 % 60, tick % 1_000_000),
        "runningSubagents": 0, "lastCompletedTurn": "0d6bdc9e-0c4b-4ff1-9b1e-6a6f5c3e9a10",
        "terminalActivity": if i % 4 == 0 { json!({ "kind": "command", "label": "cargo test -p zeron-engine --test queue_attachments", "tick": tick }) } else { json!(null) },
        "lastTurnOutcome": { "status": "completed", "finishedAt": "2026-12-22T05:50:08.892712Z", "resumes": false },
        "backgroundTasks": if i % 8 == 0 { json!([{ "id": "bp1p21z34", "kind": "shell", "command": "x".repeat(400), "startedAt": "2026-12-22T05:50:08.892712Z" }]) } else { json!([]) },
    })
}

#[async_trait::async_trait]
impl zeron_rpc::RpcService for Host {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let at = || self.started.lock().unwrap().map(|s| s.elapsed());
        let value = match method {
            m::LIST_HARNESSES => {
                let wait = *self.probe_delay.lock().unwrap();
                tokio::time::sleep(wait).await;
                json!([{"id": "claude-code", "name": "Claude Code", "supportsSteering": true, "steeringMode": "step-boundary",
                    "reasoningLevels": ["high"], "installed": true, "canInstall": false, "enabled": true}])
            }
            m::WATCH_SESSIONS => {
                let rx = self.sessions.subscribe();
                // Set, the host answers as to a phone from before it asked for changes only.
                let changes = params["changes"] == true && std::env::var("RIG_FULL_LIST").is_err();
                let stream = futures::stream::unfold(
                    (rx, None::<Vec<serde_json::Value>>),
                    move |(mut rx, last)| async move {
                        if last.is_some() {
                            rx.changed().await.ok()?;
                        }
                        let rows = rx.borrow_and_update().clone();
                        let value = match last.filter(|_| changes) {
                            Some(last) => {
                                json!({ "changed": rows.iter().filter(|row| !last.contains(row)).collect::<Vec<_>>(), "removed": [] })
                            }
                            None => json!(rows),
                        };
                        Some((value, (rx, Some(rows))))
                    },
                );
                return Ok(RpcReply::Stream(Box::pin(stream)));
            }
            m::UPLOAD_CHUNK => {
                self.chunk_calls.fetch_add(1, Ordering::Relaxed);
                self.first_chunk
                    .lock()
                    .unwrap()
                    .get_or_insert(at().unwrap_or_default());
                let len = params["data"].as_str().unwrap_or_default().len();
                self.chunks.lock().unwrap().insert(
                    (
                        params["uploadId"].as_str().unwrap_or_default().to_owned(),
                        params["seq"].as_u64().unwrap_or(0),
                    ),
                    len,
                );
                json!({ "ok": true })
            }
            m::UPLOAD_COMMIT => {
                self.committed
                    .lock()
                    .unwrap()
                    .get_or_insert(at().unwrap_or_default());
                json!({ "path": "/Users/dev/.zeron/uploads/x.png" })
            }
            m::READ_ATTACHMENT_CHUNK => {
                let at = params["offset"].as_u64().unwrap();
                self.pieces_asked.lock().unwrap().push(at);
                let old = self.old.load(Ordering::Relaxed);
                let files = self.files.lock().unwrap();
                let path = params["path"].as_str().unwrap();
                let copy = files.get(&format!("{path} in {}", params["fit"][0]));
                let copy = copy.filter(|_| !old);
                let file = copy.unwrap_or_else(|| &files[path]);
                let limit = params["limit"]
                    .as_u64()
                    .filter(|_| !old)
                    .unwrap_or(384 * 1024);
                let start = (at as usize).min(file.len());
                let end = (start + limit as usize).min(file.len());
                let mut reply = json!({ "name": "x", "mimeType": "image/png", "nextOffset": end, "done": end == file.len(),
                    "data": STANDARD.encode(&file[start..end]) });
                if !old {
                    reply["size"] = json!(file.len());
                    reply["revision"] = json!("1");
                    reply["reduced"] = json!(copy.is_some());
                }
                reply
            }
            other => return Err(RpcError::UnknownMethod(other.to_owned())),
        };
        Ok(RpcReply::Value(value))
    }
}

fn rows() -> (Device, Space, Chat) {
    let now = Utc::now();
    let device = Device {
        id: HOST.into(),
        name: "Mac".into(),
        platform: "macos".into(),
        last_seen_at: Some(now),
        created_at: Some(now),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        cursor_sdk_version: None,
        capabilities: zeron_client::rpc::capability::ALL_QUEUE
            .iter()
            .map(|c| (*c).to_owned())
            .collect(),
    };
    let space: Space = serde_json::from_value(json!({ "id": SPACE, "deviceId": HOST, "path": "/Users/dev/live", "name": "Live", "gitDetected": true, "createdAt": now })).unwrap();
    let chat: Chat = serde_json::from_value(json!({ "id": CHAT, "deviceId": HOST, "title": "Rig", "archived": false, "cwd": "/Users/dev/live",
        "spaceId": SPACE, "createdAt": now, "lastMessageAt": now, "lastSeenAt": now, "roomGen": 2,
        "config": { "harness": "claude-code", "model": "claude-opus-5", "sandbox": "workspace-write" } })).unwrap();
    (device, space, chat)
}

struct Rig {
    host: Arc<Host>,
    phone_wire: Wire,
    client: Client,
    _relay: zeron_rpc::HostRelay,
    _registry: RegistryClient,
    _edge: MockEdge,
    _dir: tempfile::TempDir,
}

#[derive(Clone, Copy)]
struct Net {
    host_up: u64,
    phone_up: u64,
    one_way: u64,
    rows: usize,
    changes_per_s: u64,
}

const CLEAN: Net = Net {
    host_up: 0,
    phone_up: 0,
    one_way: 0,
    rows: 0,
    changes_per_s: 0,
};

async fn rig(net: Net) -> Rig {
    let edge = MockEdge::start().await;
    let upstream = edge.edge_url().trim_start_matches("http://").to_owned();
    let delay = Duration::from_millis(net.one_way);
    let host_wire = Wire::to(upstream.clone(), net.host_up, 0, delay).await;
    let phone_wire = Wire::to(upstream, net.phone_up, 0, delay).await;
    let doc = Arc::new(Mutex::new(RegistryDoc::new(HOST)));
    {
        let (device, space, chat) = rows();
        let mut doc = doc.lock().unwrap();
        doc.upsert_device(&device).unwrap();
        doc.upsert_space(&space).unwrap();
        doc.upsert_chat(&chat).unwrap();
    }
    let registry = RegistryClient::connect(&edge.registry.url(), doc, HOST)
        .await
        .unwrap();
    registry.nudge();
    registry.set_presence(Utc::now().timestamp_millis());
    let host = Arc::new(Host::default());
    host.sessions
        .send_replace((0..net.rows).map(|i| session_row(i, 0)).collect());
    if net.changes_per_s > 0 {
        let h = Arc::downgrade(&host);
        tokio::spawn(async move {
            let mut tick = 0u64;
            loop {
                tokio::time::sleep(Duration::from_millis(1000 / net.changes_per_s)).await;
                let Some(host) = h.upgrade() else { return };
                tick += 1;
                host.sessions.send_modify(|rows| {
                    let i = tick as usize % rows.len().max(1);
                    rows[i] = session_row(i, tick);
                });
            }
        });
    }
    let relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            host_wire.url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        host.clone(),
        Arc::new(|_| true),
    );
    let dir = tempfile::tempdir().unwrap();
    let mut config = ClientConfig::new(phone_wire.url(), dir.path());
    config.device_id = "ios-rig".into();
    config.device_name = "Rig iPhone".into();
    let client = Client::new(
        config,
        Credentials::Dev {
            user_id: "user-1".into(),
            org_id: "org-1".into(),
        },
        Arc::new(NullListener),
    )
    .unwrap();
    let start = Instant::now();
    while !(edge.relay_host_connected(HOST)
        && client.workspace().device(HOST).is_some_and(|d| d.online))
    {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "host never reachable"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Rig {
        host,
        phone_wire,
        client,
        _relay: relay,
        _registry: registry,
        _edge: edge,
        _dir: dir,
    }
}

impl Rig {
    fn presence(&self) {
        self._registry.set_presence(Utc::now().timestamp_millis());
    }

    /// Nine seconds in the background, and the sockets of before carry nothing more, without a word.
    fn come_back_to_dead_sockets(&self) {
        self.client.on_background();
        std::thread::sleep(Duration::from_secs(9));
        self.phone_wire.hole.store(
            self.phone_wire.opened.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.presence();
        self.client.on_foreground();
    }

    /// Sends a picture and says when its first bytes and its commit reached the host.
    async fn picture(
        &self,
        bytes: usize,
        limit: Duration,
        mut during: impl FnMut(&Self, Duration, f64),
    ) -> String {
        let session = self.client.open_session(CHAT).unwrap();
        let start = Instant::now();
        while !session.composer().host.capabilities.queued_attachments {
            assert!(start.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        *self.host.started.lock().unwrap() = Some(Instant::now());
        *self.host.first_chunk.lock().unwrap() = None;
        *self.host.committed.lock().unwrap() = None;
        self.host.chunk_calls.store(0, Ordering::Relaxed);
        let began = Instant::now();
        session
            .send(SendRequest {
                text: "look".into(),
                attachments: vec![OutgoingAttachment {
                    name: "shot.png".into(),
                    mime_type: "image/png".into(),
                    data: (0..bytes).map(|i| (i * 31 % 251) as u8).collect(),
                }],
                worktree: None,
                busy: Default::default(),
            })
            .unwrap();
        let mut beat = Instant::now();
        let mut zero_for = Duration::ZERO;
        while self.host.committed.lock().unwrap().is_none() && began.elapsed() < limit {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let shown = session.composer().transfer_progress.unwrap_or(0.0);
            if shown < 0.01 {
                zero_for = began.elapsed();
            }
            during(self, began.elapsed(), shown);
            if beat.elapsed() > Duration::from_secs(10) {
                beat = Instant::now();
                self.presence();
            }
        }
        let first = self
            .host
            .first_chunk
            .lock()
            .unwrap()
            .map_or("never".into(), |d| format!("{:.1}s", d.as_secs_f64()));
        let done = self
            .host
            .committed
            .lock()
            .unwrap()
            .map_or(format!("NOT in {}s", limit.as_secs()), |d| {
                format!("{:.1}s", d.as_secs_f64())
            });
        format!(
            "first bytes {first}, shown 0% for {:.1}s, whole {done}, {} slices sent, {} dials",
            zero_for.as_secs_f64(),
            self.host.chunk_calls.load(Ordering::Relaxed),
            self._edge.relay_client_dials(HOST)
        )
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_not_confirmed_is_told_so_and_a_computer_from_before_reads_as_an_older_zeron() {
    use zeron_client::plugins::{ManageError, SkillCopy, SkillInfo};
    let rig = rig(CLEAN).await;
    assert_eq!(
        rig.client
            .set_mcp_server_enabled(HOST, "linear", false)
            .await,
        Err(ManageError::ConfirmPhone),
        "the computer's relay refuses an unproven phone with its code"
    );
    let skill = SkillInfo {
        name: "review".into(),
        title: "Review".into(),
        description: String::new(),
        folder: "~/.claude/skills/review".into(),
        agents: vec!["claude-code".into()],
        removable: true,
        copies: vec![SkillCopy {
            harness: "claude-code".into(),
            path: "/Users/dev/.claude/skills/review/SKILL.md".into(),
        }],
    };
    assert_eq!(
        rig.client.read_skill(HOST, &skill).await,
        Err(ManageError::OlderZeron)
    );
    assert_eq!(rig.client.plugins(HOST).await, Err(ManageError::OlderZeron));
}

const SIZES: [(&str, usize); 3] = [
    ("100 KB", 100_000),
    ("500 KB", 500_000),
    ("3 MB", 3_000_000),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_picture_crosses_while_the_hosts_uplink_is_full_of_session_lists() {
    let net = Net {
        host_up: 45_000,
        one_way: 27,
        rows: 150,
        changes_per_s: 5,
        ..CLEAN
    };
    let rig = rig(net).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    rig.picture(500_000, Duration::from_secs(15), |_, _, _| {})
        .await;
    let whole = rig
        .host
        .committed
        .lock()
        .unwrap()
        .expect("it never crossed");
    assert!(whole < Duration::from_secs(8), "{whole:?}");
    rig.client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_picture_sent_on_coming_back_to_the_app_does_not_wait_on_the_link_from_before() {
    let rig = rig(Net {
        one_way: 27,
        ..CLEAN
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    rig.come_back_to_dead_sockets();
    rig.picture(100_000, Duration::from_secs(15), |_, _, _| {})
        .await;
    let first = rig.host.first_chunk.lock().unwrap().expect("no byte moved");
    assert!(first < Duration::from_secs(4), "{first:?}");
    rig.client.shutdown();
}

/// How long a file of the host takes to be read here, its link cut once `cut_after` pieces were asked for, and
/// whether a piece was asked for again that was not on its way just then.
async fn read_with_a_cut(
    rig: &Rig,
    path: &str,
    bytes: usize,
    cut_after: usize,
) -> (Duration, bool) {
    let file: Vec<u8> = (0..bytes).map(|i| (i * 31 % 251) as u8).collect();
    let mut files = rig.host.files.lock().unwrap();
    files.insert(path.to_owned(), file.clone());
    drop(files);
    let asked = || rig.host.pieces_asked.lock().unwrap().clone();
    let (client, began, of) = (rig.client.clone(), Instant::now(), path.to_owned());
    let read = tokio::spawn(async move { client.read_attachment(HOST, &of).await });
    while asked().len() < cut_after {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = asked();
    rig.phone_wire.cut.send(()).unwrap();
    assert_eq!(*read.await.unwrap().unwrap(), file);
    let landed = &before[..before.len().saturating_sub(4)];
    let again = asked()[before.len()..].iter().any(|at| landed.contains(at));
    (began.elapsed(), again)
}

const PAGE: &str = "/Users/dev/.zeron/uploads/html/chat-rig/page.html";
const SLOW: Net = Net {
    host_up: 45_000,
    one_way: 27,
    ..CLEAN
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_goes_on_after_a_cut_with_the_pieces_it_lacks() {
    let rig = rig(SLOW).await;
    let (took, again) = read_with_a_cut(&rig, PAGE, 300_000, 5).await;
    println!(
        "300 KB with one cut: {took:.1?}, asked {:?}",
        rig.host.pieces_asked.lock().unwrap()
    );
    assert!(!again, "what had arrived was fetched again");
    assert!(took < Duration::from_secs(18), "{took:?}");
    rig.client.shutdown();
}

const SHOT: &str = "/Users/dev/live/s01.png";

/// Like a picture's own bytes: a relay answer that is zipped gets no smaller by it.
fn noise(len: usize) -> Vec<u8> {
    let mut x = len as u64 | 1;
    let next = |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    };
    (0..len).map(next).collect()
}

/// The sizes are those of a 2070 x 1992 screenshot and of its copies 440 and 1320 pixels wide.
fn give_screenshot(rig: &Rig) {
    let mut files = rig.host.files.lock().unwrap();
    for (name, bytes) in [("", 666_000), (" in 440", 25_000), (" in 1320", 134_000)] {
        files.insert(format!("{SHOT}{name}"), noise(bytes));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_screenshot_is_there_in_seconds_on_a_slow_link() {
    let rig = rig(SLOW).await;
    give_screenshot(&rig);
    let open = || {
        rig.client
            .open_attachment(HOST, SHOT, true, Some([1320, 2868]))
    };
    let (load, began) = (open(), Instant::now());
    assert_eq!(load.next().await.unwrap().unwrap().len(), 25_000);
    let first = began.elapsed();
    assert_eq!(load.next().await.unwrap().unwrap().len(), 134_000);
    let sharp = began.elapsed();
    let (load, began) = (open(), Instant::now());
    load.next().await.unwrap();
    println!(
        "a 666 KB picture: first look {first:.1?}, fits the screen {sharp:.1?}, again {:.0?}",
        began.elapsed()
    );
    assert!(first < Duration::from_secs(5), "{first:?}");
    assert!(sharp < Duration::from_secs(8), "{sharp:?}");
    assert!(began.elapsed() < Duration::from_millis(200));
    rig.client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measures"]
async fn how_long_a_page_takes_from_a_host_that_sends_it_whole() {
    let rig = rig(SLOW).await;
    rig.host.old.store(true, Ordering::Relaxed);
    let (client, began) = (rig.client.clone(), Instant::now());
    rig.host
        .files
        .lock()
        .unwrap()
        .insert("/plain".into(), vec![7; 300_000]);
    client.read_attachment(HOST, "/plain").await.unwrap();
    println!("300 KB in one answer: {:.1?}", began.elapsed());
    let (took, _) = read_with_a_cut(&rig, PAGE, 300_000, 2).await;
    println!("the same with one cut: {took:.1?}");
    give_screenshot(&rig);
    let began = Instant::now();
    rig.client.read_attachment(HOST, SHOT).await.unwrap();
    println!("a 666 KB picture in two answers: {:.1?}", began.elapsed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measures"]
async fn how_much_sooner_a_first_look_is() {
    for rate in [10_000, 45_000, 1_000_000] {
        let rig = rig(Net {
            host_up: rate,
            ..SLOW
        })
        .await;
        give_screenshot(&rig);
        let began = Instant::now();
        let alone = format!("{SHOT} in 1320");
        rig.client.read_attachment(HOST, &alone).await.unwrap();
        let alone = began.elapsed();
        let load = rig
            .client
            .open_attachment(HOST, SHOT, true, Some([1320, 2868]));
        let began = Instant::now();
        load.next().await.unwrap();
        let first = began.elapsed();
        load.next().await.unwrap();
        println!(
            "at {rate} B/s: first look {first:.1?}, then the screen's {:.1?}; without a first look {alone:.1?}",
            began.elapsed()
        );
        rig.client.shutdown();
    }
}

fn sizes() -> Vec<(&'static str, usize)> {
    match std::env::var("RIG_SIZES") {
        Ok(only) => SIZES
            .into_iter()
            .filter(|(name, _)| only.split(',').any(|o| *name == o))
            .collect(),
        Err(_) => SIZES.to_vec(),
    }
}

async fn table(
    what: &str,
    net: Net,
    limit: u64,
    during: impl Fn(&Rig, Duration, f64) + Copy,
    prepare: impl Fn(&Rig),
) {
    for (name, bytes) in sizes() {
        let rig = rig(net).await;
        // Long enough for the phone's own watches to be up, as they are in use.
        tokio::time::sleep(Duration::from_secs(4)).await;
        prepare(&rig);
        let line = rig
            .picture(bytes, Duration::from_secs(limit), |rig, at, shown| {
                during(rig, at, shown)
            })
            .await;
        println!("RIG | {what} | {name} | {line}");
        rig.client.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn clean() {
    table("no limit", CLEAN, 60, |_, _, _| {}, |_| {}).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn phone_slow() {
    for up in [40_000, 10_000] {
        table(
            &format!("phone uplink {} KB/s, 55 ms RTT", up / 1000),
            Net {
                phone_up: up,
                one_way: 27,
                ..CLEAN
            },
            600,
            |_, _, _| {},
            |_| {},
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn host_flooded() {
    for (rows, per_s) in [(60, 2), (150, 2), (150, 5)] {
        let size = json!((0..rows).map(|i| session_row(i, 1)).collect::<Vec<_>>())
            .to_string()
            .len();
        table(
            &format!(
                "host uplink 45 KB/s, {rows} sessions ({} KB a list) changing {per_s}/s",
                size / 1000
            ),
            Net {
                host_up: 45_000,
                one_way: 27,
                rows,
                changes_per_s: per_s,
                ..CLEAN
            },
            240,
            |_, _, _| {},
            |_| {},
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn probe_slow() {
    table(
        "host takes 12 s to answer the readiness probe",
        CLEAN,
        180,
        |_, _, _| {},
        |rig| {
            *rig.host.probe_delay.lock().unwrap() = Duration::from_secs(12);
            let _ = rig.phone_wire.cut.send(());
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn cut_halfway() {
    static CUT: AtomicBool = AtomicBool::new(false);
    table(
        "phone uplink 100 KB/s, every connection reset at half",
        Net {
            phone_up: 100_000,
            one_way: 27,
            ..CLEAN
        },
        180,
        |rig, _, shown| {
            if shown >= 0.5 && !CUT.swap(true, Ordering::Relaxed) {
                let _ = rig.phone_wire.cut.send(());
            }
        },
        |_| CUT.store(false, Ordering::Relaxed),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn back_from_the_background() {
    let net = Net {
        one_way: 27,
        ..CLEAN
    };
    table(
        "back after 9 s away, the old sockets dead without a word",
        net,
        180,
        |_, _, _| {},
        Rig::come_back_to_dead_sockets,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore]
async fn network_away_then_back() {
    static BACK: AtomicBool = AtomicBool::new(false);
    table(
        "sent with the network dead, back after 40 s, the phone not told",
        Net {
            one_way: 27,
            ..CLEAN
        },
        240,
        |rig, at, _| {
            if at > Duration::from_secs(40) && !BACK.swap(true, Ordering::Relaxed) {
                rig.phone_wire.dead.store(false, Ordering::Relaxed);
            }
        },
        |rig| {
            BACK.store(false, Ordering::Relaxed);
            rig.phone_wire.dead.store(true, Ordering::Relaxed);
            rig.phone_wire.hole.store(
                rig.phone_wire.opened.load(Ordering::Relaxed),
                Ordering::Relaxed,
            );
        },
    )
    .await;
}
