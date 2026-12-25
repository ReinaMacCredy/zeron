mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use loro::{ExportMode, LoroDoc};
use sha2::{Digest, Sha256};
use support::mock_edge::MockEdge;
use zeron_client::events::NullListener;
use zeron_client::{
    ChatIndicator, Client, ClientConfig, ClientError, ConnectivityState, Credentials, MessageRole,
    SendOutcome, SendRequest,
};
use zeron_doc::{
    MessagePart, RegistryDoc, SessionCommandPayload, SessionCommandStatus, SessionDoc,
    SessionMessageEntry,
};
use zeron_proto::{Chat, ChatConfig, Device, HarnessId, SandboxLevel, Space};
use zeron_sync::RegistryClient;

const HOST: &str = "dev-mac";
const CHAT: &str = "chat-live";
const SPACE: &str = "space-live";

fn wait_for(what: &str, timeout: Duration, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < timeout, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

async fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn host_rows(now: chrono::DateTime<Utc>) -> (Device, Space, Chat) {
    let device = Device {
        id: HOST.into(),
        name: "MacBook Pro".into(),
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
    let space = Space {
        id: SPACE.into(),
        device_id: HOST.into(),
        path: "/Users/dev/live".into(),
        name: Some("Live".into()),
        git_detected: true,
        git_checked_at: None,
        checkout_id: None,
        repository_id: None,
        github_repo: None,
        icon: None,
        created_at: now,
    };
    let chat = Chat {
        id: CHAT.into(),
        device_id: HOST.into(),
        title: Some("Live chat".into()),
        archived: false,
        cwd: Some("/Users/dev/live".into()),
        branch: Some("main".into()),
        checkout_id: None,
        source_context: Some(zeron_proto::ConversationSourceContext {
            checkout_id: "co-live".into(),
            repo_root: "/Users/dev/live".into(),
            cwd: "/Users/dev/live".into(),
            branch: "feature/live".into(),
            head_sha: None,
            observed_at: now,
        }),
        config: Some(ChatConfig {
            harness: HarnessId::ClaudeCode,
            model: Some("claude-opus-5".into()),
            reasoning: None,
            unrecognized_reasoning: None,
            unrecognized_sandbox: None,
            model_options: Default::default(),
            sandbox: SandboxLevel::WorkspaceWrite,
            instructions: String::new(),
            profile_id: None,
            instance_id: None,
            disabled_tools: Vec::new(),
            access: Default::default(),
            plan: false,
            mission: None,
            tandem: None,
        }),
        last_message_preview: None,
        last_reply_preview: None,
        last_message_at: Some(now),
        created_at: now,
        harness_session_id: None,
        harness_session_cwd: None,
        harness_session_harness: None,
        space_id: Some(SPACE.into()),
        last_seen_at: Some(now),
        room_gen: Some(2),
        thread: None,
        sidechat_source_chat_id: None,
        created_by_chat_id: None,
        child_kind: None,
        watching: Vec::new(),
        order: None,
        forked_from_chat_id: None,
        previous_harnesses: Vec::new(),
        delegation: None,
        settle: None,
        work_tree: None,
        unsettled_at: None,
        sleep: None,
        plan: None,
        plan_pending: false,
        moved: None,
    };
    (device, space, chat)
}

struct HostRegistry {
    doc: Arc<Mutex<RegistryDoc>>,
    client: RegistryClient,
}

impl HostRegistry {
    async fn start(edge: &MockEdge) -> Self {
        let doc = Arc::new(Mutex::new(RegistryDoc::new(HOST)));
        {
            let (device, space, chat) = host_rows(Utc::now());
            let mut doc = doc.lock().unwrap();
            doc.upsert_device(&device).unwrap();
            doc.upsert_space(&space).unwrap();
            doc.upsert_chat(&chat).unwrap();
        }
        let client = RegistryClient::connect(&edge.registry.url(), doc.clone(), HOST)
            .await
            .unwrap();
        client.nudge();
        client.set_presence(zeron_client_now());
        Self { doc, client }
    }

    fn runs(&self, on: bool) {
        let session = serde_json::from_value(serde_json::json!({
            "chatId": CHAT, "deviceId": HOST, "status": if on { "working" } else { "idle" },
            "startedAt": on.then(Utc::now), "updatedAt": Utc::now(),
        }));
        self.doc.lock().unwrap().upsert_session(&session.unwrap()).unwrap();
        self.client.nudge();
    }
}

fn zeron_client_now() -> i64 {
    Utc::now().timestamp_millis()
}

fn phone(edge: &MockEdge, dir: &std::path::Path) -> Client {
    let mut config = ClientConfig::new(edge.edge_url(), dir);
    config.device_id = "ios-live".into();
    config.device_name = "Live iPhone".into();
    Client::new(
        config,
        Credentials::Dev {
            user_id: "user-1".into(),
            org_id: "org-1".into(),
        },
        Arc::new(NullListener),
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registry_mirrors_writes_both_ways_and_persists() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());

    tokio::task::spawn_blocking({
        let client = client.clone();
        move || {
            wait_for("registry sync", Duration::from_secs(10), || {
                let ws = client.workspace();
                ws.synced && ws.pins_ready && ws.session(CHAT).is_some()
            })
        }
    })
    .await
    .unwrap();
    let ws = client.workspace();
    let row = ws.session(CHAT).unwrap();
    assert_eq!(row.project.as_ref().unwrap().name, "Live");
    assert_eq!(row.room_gen, 2);
    assert_eq!(ws.front.recent[0].id, CHAT);
    assert!(ws.device(HOST).unwrap().is_execution_host);
    tokio::task::spawn_blocking({
        let client = client.clone();
        move || {
            wait_for("host online", Duration::from_secs(10), || {
                client.workspace().device(HOST).is_some_and(|d| d.online)
            })
        }
    })
    .await
    .unwrap();
    assert_eq!(client.connectivity().state, ConnectivityState::Connected);

    client.pin_session(CHAT).unwrap();
    client.rename_session(CHAT, "Renamed on phone").unwrap();
    let doc = host.doc.clone();
    tokio::task::spawn_blocking(move || {
        wait_for(
            "host sees the phone's writes",
            Duration::from_secs(10),
            || {
                let doc = doc.lock().unwrap();
                doc.chat(CHAT).unwrap().and_then(|c| c.title).as_deref() == Some("Renamed on phone")
                    && doc
                        .sidebar_preferences()
                        .is_some_and(|p| p.pinned_session_ids == vec![CHAT.to_owned()])
            },
        )
    })
    .await
    .unwrap();

    {
        let mut doc = host.doc.lock().unwrap();
        doc.set_chat_archived(CHAT, true).unwrap();
    }
    host.client.nudge();
    tokio::task::spawn_blocking({
        let client = client.clone();
        move || {
            wait_for(
                "phone sees the host's archive",
                Duration::from_secs(10),
                || client.workspace().archived.iter().any(|r| r.id == CHAT),
            )
        }
    })
    .await
    .unwrap();

    client.on_background();
    client.shutdown();
    drop(client);
    let mut config = ClientConfig::new("http://127.0.0.1:9", dir.path());
    config.device_id = "ios-live".into();
    let offline = Client::new(
        config,
        Credentials::Dev {
            user_id: "user-1".into(),
            org_id: "org-1".into(),
        },
        Arc::new(NullListener),
    )
    .unwrap();
    let ws = offline.workspace();
    let row = ws.session(CHAT).expect("restored from disk");
    assert!(row.archived && row.title == "Renamed on phone");
    assert!(ws.pins_ready, "sidebar prefs persisted");
    offline.shutdown();
}

fn host_answers(edge: &MockEdge, host_doc: &LoroDoc) -> Option<String> {
    for row in edge.rows(CHAT) {
        let _ = host_doc.import(&row.bytes);
    }
    let session = SessionDoc::from_doc(host_doc.clone());
    let commands = session.read_commands().ok()?;
    let (command_id, message_id, prompt) = commands.iter().find_map(|c| match &c.payload {
        SessionCommandPayload::Run {
            request,
            message_id,
        } if c.status == SessionCommandStatus::Pending => {
            Some((c.id.clone(), message_id.clone(), request.prompt.clone()))
        }
        _ => None,
    })?;
    let before = host_doc.oplog_vv();
    session
        .set_command_status(&command_id, SessionCommandStatus::Applied, None)
        .unwrap();
    let now = zeron_client_now();
    let entry = |id: &str, role, device: &str, text: &str| SessionMessageEntry {
        id: id.into(),
        role,
        parts: vec![MessagePart::Text {
            id: "t0".into(),
            text: text.into(),
        }],
        created_at: now,
        device_id: device.into(),
        status: Some(zeron_doc::MessageStatus::Complete),
        continuation_of: None,
        duration_ms: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
    };
    session
        .push_message(&entry(&message_id, MessageRole::User, "ios-live", &prompt))
        .unwrap();
    session
        .push_message(&entry(
            "reply-1",
            MessageRole::Assistant,
            HOST,
            "Hello from the host.",
        ))
        .unwrap();
    host_doc.commit();
    let update = host_doc.export(ExportMode::updates(&before)).unwrap();
    edge.inject(CHAT, HOST, update);
    Some(message_id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_send_round_trips_through_the_chat_room() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    tokio::task::spawn_blocking({
        let client = client.clone();
        move || {
            wait_for("chat row", Duration::from_secs(10), || {
                client.workspace().device(HOST).is_some_and(|d| d.online)
                    && client.workspace().session(CHAT).is_some()
            })
        }
    })
    .await
    .unwrap();

    let session = client.open_session(CHAT).unwrap();
    session.set_view_attached(true);
    tokio::task::spawn_blocking({
        let session = session.clone();
        move || {
            wait_for("hydrated from the room", Duration::from_secs(10), || {
                session.snapshot().hydrated
            })
        }
    })
    .await
    .unwrap();

    let SendOutcome::Started { message_id } = session.send(SendRequest::text("hi host")).unwrap()
    else {
        panic!("idle chat starts a turn");
    };
    assert_eq!(session.snapshot().pending.len(), 1);
    assert!(
        !session.snapshot().working,
        "sending is not confirmed host activity"
    );
    assert_eq!(
        session.composer().send_state,
        Some(zeron_client::SendState::Sending)
    );
    assert_ne!(
        client.workspace().session(CHAT).unwrap().indicator,
        ChatIndicator::Working
    );

    let host_doc = LoroDoc::new();
    let start = Instant::now();
    let answered = loop {
        if let Some(id) = host_answers(&edge, &host_doc) {
            break id;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "command never reached the room"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(answered, message_id);

    tokio::task::spawn_blocking({
        let session = session.clone();
        let message_id = message_id.clone();
        move || {
            wait_for("echo adopted + reply", Duration::from_secs(10), || {
                let snap = session.snapshot();
                snap.pending.is_empty()
                    && snap.entry(&message_id).is_some_and(|e| e.echo.is_none())
                    && snap.entry("reply-1").is_some()
            })
        }
    })
    .await
    .unwrap();
    assert_eq!(session.composer().send_state, None);
    let composer = session.composer();
    assert!(composer.room.connected);
    assert_eq!(composer.live.indicator, ChatIndicator::Idle);

    client.on_background();
    client.shutdown();
    drop(session);
    drop(client);
    let mut config = ClientConfig::new("http://127.0.0.1:9", dir.path());
    config.device_id = "ios-live".into();
    let offline = Client::new(
        config,
        Credentials::Dev {
            user_id: "user-1".into(),
            org_id: "org-1".into(),
        },
        Arc::new(NullListener),
    )
    .unwrap();
    let reopened = offline.open_session(CHAT).unwrap();
    let snap = reopened.snapshot();
    assert!(snap.hydrated);
    assert!(
        snap.entry("reply-1").is_some(),
        "transcript restored from disk"
    );
    assert!(snap.entry(&message_id).is_some_and(|e| e.echo.is_none()));
    offline.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_survive_a_room_outage_and_deliver_on_rejoin() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    edge.refuse_chat_joins(true);
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    tokio::task::spawn_blocking({
        let client = client.clone();
        move || {
            wait_for("chat row", Duration::from_secs(10), || {
                client.workspace().session(CHAT).is_some()
            })
        }
    })
    .await
    .unwrap();
    let session = client.open_session(CHAT).unwrap();
    session
        .send(SendRequest::text("while the room is down"))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(edge.rows(CHAT).is_empty(), "room refused");
    assert_eq!(session.snapshot().pending.len(), 1, "durable echo stays");
    let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
    assert!(
        store
            .sync_job_version(CHAT, "viewer-delivery")
            .unwrap()
            .is_some(),
        "an early successful wake cannot retire unpushed rows"
    );
    assert_eq!(edge.last_nudge_row_count(CHAT), Some(0));

    edge.refuse_chat_joins(false);
    let start = Instant::now();
    while edge.rows(CHAT).is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "outbox never delivered"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let start = Instant::now();
    while store
        .sync_job_version(CHAT, "viewer-delivery")
        .unwrap()
        .is_some()
    {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        edge.last_nudge_row_count(CHAT).unwrap() > 0,
        "the final host wake follows command publication"
    );
    let host_doc = LoroDoc::new();
    let start = Instant::now();
    while host_answers(&edge, &host_doc).is_none() {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::task::spawn_blocking({
        let session = session.clone();
        move || {
            wait_for("adopted after rejoin", Duration::from_secs(10), || {
                session.snapshot().pending.is_empty()
            })
        }
    })
    .await
    .unwrap();
    client.shutdown();
}

/// The chat's room is up and the host's device link is not: no call reaches the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_with_a_picture_and_a_send_now_go_with_the_chat_while_no_call_reaches_the_host() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    tokio::task::spawn_blocking(move || {
        let soon = Duration::from_secs(10);
        wait_for("chat row", soon, || client.workspace().session(CHAT).is_some());
        let session = client.open_session(CHAT).unwrap();
        wait_for("the host's abilities", soon, || {
            session.composer().host.capabilities.queue_send_now
        });
        session.send(SendRequest::text("starts the turn")).unwrap();
        let send = |text: &str, busy, attachments| {
            let sent = session.send(SendRequest { text: text.into(), attachments, worktree: None, busy });
            match sent.unwrap() {
                SendOutcome::Queued { queue_id } => queue_id,
                other => panic!("{other:?}"),
            }
        };
        let picture = zeron_client::OutgoingAttachment {
            name: "shot.png".into(),
            mime_type: "image/png".into(),
            data: vec![1, 2, 3],
        };
        let steer = send("this one", zeron_client::BusyPolicy::Steer, vec![picture]);
        let words = send("later", zeron_client::BusyPolicy::Queue, Vec::new());
        let row = |id: &str| session.composer().queue.iter().find(|q| q.id == id).cloned();
        assert_eq!(row(&words).unwrap().waits_label, None);

        let started = Instant::now();
        let pressed = zeron_client::runtime::handle().block_on(session.steer_queued_now(&words));
        assert!(pressed.unwrap());
        assert!(started.elapsed() < Duration::from_secs(1), "waited on the dead link");
        assert_eq!(row(&words).unwrap().waits_label.as_deref(), Some("Sending"));

        let host = LoroDoc::new();
        let marked = |id: &str| {
            for sent in edge.rows(CHAT) {
                let _ = host.import(&sent.bytes);
            }
            let queue = serde_json::to_value(host.get_deep_value()).unwrap()["queue"].clone();
            queue.as_array().is_some_and(|rows| rows.iter().any(|r| r["id"] == id && r["sendNow"] == "steer"))
        };
        wait_for("both wishes in the chat", soon, || marked(&steer) && marked(&words));

        assert!(zeron_client::runtime::handle().block_on(session.remove_queued(&words)).unwrap());
        assert!(row(&words).is_none(), "and one can be taken back without the link");
        client.shutdown();
    })
    .await
    .unwrap();
}

/// All three are neither queued nor in the chat: only what took them out tells them apart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_taken_back_on_another_device_is_over_and_a_lost_one_says_so_until_discarded() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let host = SessionDoc::init(CHAT).unwrap();
    for id in ["rewound", "removed", "lost"] {
        host.queue_command(&zeron_doc::SessionCommandEntry {
            id: format!("cmd-{id}"),
            payload: SessionCommandPayload::Steer {
                prompt: id.into(),
                message_id: Some(id.into()),
            },
            issued_by: "ios-live".into(),
            issued_at: zeron_client_now() - 600_000,
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Applied,
            resolution: None,
            computer_generation: None,
        })
        .unwrap();
        host.push_queued(&zeron_doc::QueuedMessage::new(id, id, "ios-live")).unwrap();
    }
    host.take_queued("rewound").unwrap();
    host.push_message(&SessionMessageEntry {
        id: "rewound".into(),
        role: MessageRole::User,
        parts: vec![MessagePart::Text { id: "t0".into(), text: "rewound".into() }],
        created_at: zeron_client_now(),
        device_id: "ios-live".into(),
        status: Some(zeron_doc::MessageStatus::Complete),
        continuation_of: None,
        duration_ms: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
    })
    .unwrap();
    let sync = |from: &loro::VersionVector| {
        edge.inject(CHAT, HOST, host.doc().export(ExportMode::updates(from)).unwrap());
        host.doc().oplog_vv()
    };
    let queued = sync(&Default::default());
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    until("chat row", 10, || client.workspace().session(CHAT).is_some()).await;
    let session = client.open_session(CHAT).unwrap();
    session.set_view_attached(true);
    until("the queue", 10, || session.composer().queue.len() == 2).await;
    assert!(session.snapshot().pending.is_empty());

    assert_eq!(host.truncate_from("rewound").unwrap(), 1);
    assert!(host.remove_queued("removed").unwrap());
    assert!(host.take_queued("lost").unwrap().is_some());
    sync(&queued);
    until("an empty queue", 10, || session.composer().queue.is_empty()).await;
    let shown = || session.snapshot().entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    assert_eq!(shown(), ["lost"], "a pick page counts what is shown as sent");
    let pending: Vec<_> = session.snapshot().pending.iter().map(|p| (p.message_id.clone(), p.state, p.lost)).collect();
    assert_eq!(pending, [("lost".to_owned(), zeron_client::SendState::Failed, true)]);

    assert!(session.remove_send("lost").unwrap());
    until("the lost one to go", 10, || shown().is_empty()).await;
    client.shutdown();
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn unb64(input: &str) -> Vec<u8> {
    let value = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' => 62,
            _ => 63,
        }
    };
    let (mut out, mut buf, mut bits) = (Vec::new(), 0u32, 0u32);
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        buf = (buf << 6) | value(c);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Models {
    #[default]
    Lists,
    Silent,
    Refuses,
}

#[derive(Default)]
struct HostService {
    models: Mutex<Models>,
    /// What `CHART` holds and how often each path was asked for; `old` answers as before hosts named a revision.
    chart: Mutex<Vec<u8>>,
    asked: Mutex<Vec<(String, u64)>>,
    old: std::sync::atomic::AtomicBool,
    /// Set, only so many more pieces are answered.
    left: Mutex<Option<usize>>,
    chunks: Mutex<std::collections::BTreeMap<(String, u64), String>>,
    committed: Mutex<Vec<(String, String, Vec<u8>)>>,
    spaces: Mutex<Vec<String>>,
    folder_gone: Mutex<bool>,
    refused_watches: Mutex<usize>,
    today: Mutex<Vec<String>>,
    /// Set, pull requests are not answered.
    prs_held: std::sync::atomic::AtomicBool,
    /// Set, a project's folder does not say which repository it has.
    folders_refuse: std::sync::atomic::AtomicBool,
    /// Set, it takes its time to say so.
    folders_held: std::sync::atomic::AtomicBool,
}

impl HostService {
    fn may_answer(&self) -> bool {
        let mut left = self.left.lock().unwrap();
        match left.as_mut() {
            Some(0) => return false,
            Some(left) => *left -= 1,
            None => {}
        }
        true
    }

    fn pieces_of(&self, path: &str) -> Vec<u64> {
        let asked = self.asked.lock().unwrap();
        let mut pieces: Vec<u64> = asked.iter().filter(|a| a.0 == path).map(|a| a.1).collect();
        pieces.sort();
        pieces
    }
}

const HOST_IMAGE: &str = "/Users/dev/.zeron/uploads/host.png";
const HOST_PAGE: &str = "/Users/dev/.zeron/uploads/html/chat-live/page.html";
const CHART: &str = "/Users/dev/live/chart.png";
const READ_CHUNK_BYTES: usize = 384 * 1024;

/// What the host answers with to who names the size it is wanted to fit.
fn copy_for(params: &serde_json::Value, file: Vec<u8>) -> (Vec<u8>, bool) {
    match params["fit"].as_array() {
        Some(fit) if file.starts_with(b"large") => {
            let text = String::from_utf8(file).unwrap();
            (format!("{text} in {}", fit[0]).into_bytes(), true)
        }
        _ => (file, false),
    }
}

fn host_image() -> Vec<u8> {
    (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn host_page() -> Vec<u8> {
    (0..1_000_000u32).map(|i| (i * 13 % 241) as u8).collect()
}

#[async_trait::async_trait]
impl zeron_rpc::RpcService for HostService {
    async fn handle(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<zeron_rpc::RpcReply, zeron_rpc::RpcError> {
        use serde_json::json;
        use zeron_rpc::{RpcReply, methods as m};
        if matches!(
            method,
            m::GET_TODAY_RUNS | m::LIST_AGENT_ACCOUNTS | m::GET_CHANGE_REQUEST_REPOSITORY | m::LIST_CHANGE_REQUEST_PAGE
        ) {
            self.today.lock().unwrap().push(format!("{method} {params}"));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let value = match method {
            // One prompt more each time.
            m::GET_TODAY_RUNS => {
                let asked = self.today.lock().unwrap().iter().filter(|a| a.starts_with(method)).count();
                let now = Utc::now().timestamp_millis();
                let runs: Vec<_> = (0..asked).map(|n| json!({ "chatId": format!("c{n}"), "startedAtMs": now })).collect();
                json!({ "runs": runs, "waits": [] })
            }
            m::LIST_AGENT_ACCOUNTS => json!({ "accounts": [], "warnings": [] }),
            m::GET_CHANGE_REQUEST_REPOSITORY if self.folders_refuse.load(std::sync::atomic::Ordering::Relaxed) => {
                return Err(zeron_rpc::RpcError::Failed("git did not answer".into()));
            }
            m::GET_CHANGE_REQUEST_REPOSITORY => {
                while self.folders_held.load(std::sync::atomic::Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                json!(params["cwd"].as_str().map(|cwd| cwd.trim_start_matches('/')))
            }
            m::LIST_CHANGE_REQUEST_PAGE => {
                while self.prs_held.load(std::sync::atomic::Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let repository = params["repository"].as_str().unwrap();
                if repository == "dev/gone" {
                    return Err(zeron_rpc::RpcError::Failed("Could not resolve to a Repository".into()));
                }
                json!({ "items": [{
                    "provider": "github", "repository": repository, "number": 1, "title": "One",
                    "url": format!("https://github.com/{repository}/pull/1"), "state": "open", "isDraft": false,
                    "viewerReviewRequested": true, "additions": 1, "deletions": 1, "mergeability": "mergeable",
                    "createdAt": Utc::now(), "updatedAt": Utc::now(),
                }] })
            }
            m::LIST_HARNESSES => json!([
                {"id": "claude-code", "name": "Claude Code", "supportsSteering": true,
                 "steeringMode": "step-boundary", "reasoningLevels": ["high"], "installed": true,
                 "canInstall": false, "enabled": true},
                {"id": "mock", "name": "Mock", "supportsSteering": false,
                 "steeringMode": "turn-boundary", "reasoningLevels": [], "installed": true, "canInstall": false},
            ]),
            m::LIST_MODELS => {
                while *self.models.lock().unwrap() == Models::Silent {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                if *self.models.lock().unwrap() == Models::Refuses {
                    return Err(zeron_rpc::RpcError::Failed("model discovery failed: no CLI".into()));
                }
                json!([
                    {"id": "claude-opus-5-5", "label": "claude-opus-5-5", "reasoningLevels": ["high"], "options": []},
                    {"id": "claude-opus-5-5[1m]", "label": "Opus 5.5 (1M)", "reasoningLevels": ["high"], "options": []},
                ])
            }
            m::LIST_REFS => {
                json!([{ "name": "main", "current": true }, { "name": "feature/live", "current": false, "worktreePath": "/wt/live" }])
            }
            m::LIST_FOLDERS => {
                json!({ "path": params["path"].as_str().unwrap_or("/Users/dev"), "entries": [{ "name": "live", "isDir": true, "isRepo": true }], "truncated": false })
            }
            m::UPLOAD_CHUNK => {
                let id = params["uploadId"].as_str().unwrap_or_default().to_owned();
                let seq = params["seq"].as_u64().unwrap_or(0);
                let data = params["data"].as_str().unwrap_or_default().to_owned();
                self.chunks.lock().unwrap().insert((id, seq), data);
                json!({ "ok": true })
            }
            m::UPLOAD_COMMIT => {
                let id = params["uploadId"].as_str().unwrap_or_default().to_owned();
                let name = params["fileName"].as_str().unwrap_or_default().to_owned();
                let data: String = self
                    .chunks
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((u, _), _)| *u == id)
                    .map(|(_, d)| d.clone())
                    .collect();
                self.committed
                    .lock()
                    .unwrap()
                    .push((id.clone(), name.clone(), unb64(&data)));
                json!({ "path": format!("/Users/dev/.zeron/uploads/{}-{name}", &id[..8]) })
            }
            m::READ_ATTACHMENT_CHUNK => {
                let offset = params["offset"].as_u64().unwrap_or(0) as usize;
                let path = params["path"].as_str().unwrap_or_default();
                self.asked
                    .lock()
                    .unwrap()
                    .push((path.to_owned(), offset as u64));
                while !self.may_answer() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                let bytes = match path {
                    CHART => self.chart.lock().unwrap().clone(),
                    HOST_IMAGE => host_image(),
                    _ => host_page(),
                };
                let old = self.old.load(std::sync::atomic::Ordering::Relaxed);
                let revision = format!("{:x}", Sha256::digest(&bytes));
                let (bytes, reduced) = match old {
                    true => (bytes, false),
                    false => copy_for(&params, bytes),
                };
                let limit = params["limit"].as_u64().filter(|_| !old);
                let offset = offset.min(bytes.len());
                let end = offset + limit.map_or(READ_CHUNK_BYTES, |limit| limit as usize);
                let end = end.min(bytes.len());
                let mut reply = json!({ "name": "host.png", "mimeType": "image/png", "data": b64(&bytes[offset..end]),
                        "nextOffset": end, "done": end == bytes.len() });
                if !old {
                    reply["size"] = json!(bytes.len());
                    reply["revision"] = json!(revision);
                    reply["reduced"] = json!(reduced);
                }
                reply
            }
            m::LIST_WORKSPACE_DIRECTORY => {
                json!({ "checkoutId": "co-live", "directory": params["directory"], "entries": [], "truncated": false })
            }
            m::READ_WORKSPACE_FILE => {
                let bytes = self.chart.lock().unwrap().clone();
                json!({ "checkoutId": "co-live", "path": params["path"], "contentHash": format!("{:x}", Sha256::digest(&bytes)),
                        "size": bytes.len(), "text": String::from_utf8(bytes).unwrap(), "encoding": "utf8", "truncated": false })
            }
            m::READ_WORKSPACE_IMAGE => {
                assert_eq!(params["expectedCheckoutId"], "co-live");
                let (bytes, reduced) = copy_for(&params, self.chart.lock().unwrap().clone());
                let hash = format!("{:x}", Sha256::digest(&bytes));
                let offset = params["offset"].as_u64().unwrap() as usize;
                if offset > 0 && params["expectedContentHash"] != hash {
                    return Err(zeron_rpc::RpcError::Failed(
                        "Image changed between chunks".into(),
                    ));
                }
                let end = (offset + params["limit"].as_u64().unwrap() as usize).min(bytes.len());
                json!({ "checkoutId": "co-live", "contentHash": hash, "mimeType": "image/png",
                        "data": b64(&bytes[offset..end]), "nextOffset": end, "size": bytes.len(), "done": end == bytes.len(),
                        "reduced": reduced })
            }
            m::GET_CHAT_WALLPAPER => {
                let offset = params["offset"].as_u64().unwrap_or(0) as usize;
                let bytes = host_image();
                let known = params["hash"].as_str() == Some("art-1");
                let end = if offset == 0 && known {
                    bytes.len()
                } else {
                    (offset + 45_000).min(bytes.len())
                };
                let data = if offset == 0 && known {
                    String::new()
                } else {
                    b64(&bytes[offset..end])
                };
                json!({ "chatBackground": { "enabled": true, "placement": "full", "opacity": 0.5, "blur": 8.0, "scrim": false },
                        "effect": "ascii", "name": "art.png",
                        "image": { "hash": "art-1", "size": bytes.len(), "data": data, "nextOffset": end, "done": end == bytes.len() } })
            }
            m::WATCH_SESSIONS => {
                assert_eq!(params["changes"], true, "the whole list at every change fills the host's uplink");
                let row = |chat: &str, tasks: serde_json::Value| {
                    json!({ "chatId": chat, "deviceId": HOST, "status": "idle", "startedAt": null,
                            "updatedAt": Utc::now(), "backgroundTasks": tasks })
                };
                let shell = json!([{ "id": "sh1", "command": "npm run dev", "kind": "shell" }]);
                let items = [
                    json!([row("another", json!([])), row(CHAT, json!([]))]),
                    json!({ "changed": [row(CHAT, shell)], "removed": ["another"] }),
                ];
                return Ok(RpcReply::Stream(Box::pin(futures::StreamExt::chain(
                    futures::stream::iter(items),
                    futures::stream::pending(),
                ))));
            }
            m::MUTATE => {
                self.spaces
                    .lock()
                    .unwrap()
                    .push(params["spaceId"].as_str().unwrap_or_default().to_owned());
                json!({ "ok": true })
            }
            m::WATCH_CHECKOUT_CHANGE_REQUEST => {
                if *self.folder_gone.lock().unwrap() {
                    *self.refused_watches.lock().unwrap() += 1;
                    let why = "cwd is not a known checkout on this device";
                    return Err(zeron_rpc::RpcError::BadParams(why.into()));
                }
                let item = json!({
                    "checkoutId": "co-live", "deviceId": HOST, "cwd": params["cwd"], "branch": "feature/live",
                    "changeRequest": { "provider": "github", "number": 7, "title": "Live PR",
                        "url": "https://github.com/x/y/pull/7", "state": "open",
                        "baseRef": "main", "headRef": "feature/live" },
                    "updatedAt": Utc::now(),
                });
                let stream = futures::StreamExt::chain(
                    futures::stream::once(async move { item }),
                    futures::stream::pending(),
                );
                return Ok(RpcReply::Stream(Box::pin(stream)));
            }
            other => return Err(zeron_rpc::RpcError::UnknownMethod(other.to_owned())),
        };
        Ok(RpcReply::Value(value))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_is_asked_for_today_once_however_often_the_list_wants_it() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    {
        let (mut device, mut space, _) = host_rows(Utc::now());
        device.capabilities.push(zeron_proto::capabilities::PULL_REQUESTS_PAGE_V1.into());
        let mut doc = host.doc.lock().unwrap();
        doc.upsert_device(&device).unwrap();
        for path in ["/dev/gone", "/dev/known"] {
            (space.id, space.path) = (path.into(), path.into());
            doc.upsert_space(&space).unwrap();
        }
    }
    host.client.nudge();
    let service = Arc::new(HostService::default());
    let _relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        service.clone(),
        Arc::new(|_| true),
    );
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    until("the host and its projects", 10, || {
        let workspace = client.workspace();
        edge.relay_host_connected(HOST)
            && workspace.projects.len() == 3
            && workspace.device(HOST).is_some_and(|d| {
                d.online && d.capabilities.iter().any(|c| c == zeron_proto::capabilities::PULL_REQUESTS_PAGE_V1)
            })
    })
    .await;

    let refresh = || {
        let client = client.clone();
        zeron_client::runtime::run(async move {
            client.refresh_today().await;
            Ok(())
        })
    };
    let _ = tokio::join!(refresh(), refresh(), refresh(), refresh());
    refresh().await.unwrap();

    use zeron_rpc::methods as m;
    let asked = service.today.lock().unwrap().clone();
    let once: std::collections::BTreeSet<_> = asked.iter().collect();
    println!("{} questions, {} of them different", asked.len(), once.len());
    assert_eq!(asked.len(), once.len(), "{asked:#?}");
    let needs = client.workspace().today.pull_requests.clone();
    assert_eq!(needs.map(|prs| prs.count), Some(2), "one repository that refuses hides no other");

    let pull = || {
        let client = client.clone();
        zeron_client::runtime::run(async move {
            client.refresh_today_now().await;
            Ok(())
        })
    };
    pull().await.unwrap();
    let pulled = service.today.lock().unwrap()[asked.len()..].to_vec();
    let of = |all: &[String], what: &str| all.iter().filter(|a| a.contains(what)).count();
    for what in [m::GET_TODAY_RUNS, m::LIST_AGENT_ACCOUNTS, m::GET_CHANGE_REQUEST_REPOSITORY] {
        assert_eq!(of(&pulled, what), of(&asked, what), "a pull asks for everything again: {what}");
    }
    assert_eq!(of(&pulled, "\"refresh\":true"), of(&asked, m::LIST_CHANGE_REQUEST_PAGE), "and GitHub, not what is kept");

    service.folders_refuse.store(true, std::sync::atomic::Ordering::Relaxed);
    pull().await.unwrap();
    let needs = client.workspace().today.pull_requests.clone();
    assert_eq!(needs.map(|prs| prs.count), Some(2), "a folder that fails once keeps its pull requests");

    service.prs_held.store(true, std::sync::atomic::Ordering::Relaxed);
    let first = tokio::spawn(pull());
    until("the figures, before any pull request", 5, || client.workspace().today.prompts == 4).await;
    let second = tokio::spawn(pull());
    until("the second pull's, while the first still waits", 5, || client.workspace().today.prompts == 5).await;
    assert!(!first.is_finished() && !second.is_finished());
    service.prs_held.store(false, std::sync::atomic::Ordering::Relaxed);
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();

    {
        let mut space = host_rows(Utc::now()).1;
        (space.id, space.path) = ("/dev/new".into(), "/dev/new".into());
        host.doc.lock().unwrap().upsert_space(&space).unwrap();
    }
    host.client.nudge();
    until("the new project", 10, || client.workspace().projects.len() == 4).await;
    service.folders_refuse.store(false, std::sync::atomic::Ordering::Relaxed);
    service.folders_held.store(true, std::sync::atomic::Ordering::Relaxed);
    let before = service.today.lock().unwrap().len();
    let slow = tokio::spawn(pull());
    until("every folder is asked", 5, || {
        of(&service.today.lock().unwrap()[before..], m::GET_CHANGE_REQUEST_REPOSITORY) == 4
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    service.folders_refuse.store(true, std::sync::atomic::Ordering::Relaxed);
    pull().await.unwrap();
    service.folders_held.store(false, std::sync::atomic::Ordering::Relaxed);
    slow.await.unwrap().unwrap();
    let needs = client.workspace().today.pull_requests.clone();
    assert_eq!(needs.map(|prs| prs.count), Some(3), "a refusal later drops no answer to an earlier question");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_rpcs_ride_the_device_relay() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let service = Arc::new(HostService::default());
    let _relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        service.clone(),
        Arc::new(|_| true),
    );
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let start = Instant::now();
    while !(edge.relay_host_connected(HOST)
        && client.workspace().device(HOST).is_some_and(|d| d.online))
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "host never reachable"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let harnesses = zeron_client::runtime::run({
        let client = client.clone();
        async move { Ok(client.list_harnesses(HOST).await) }
    })
    .await
    .unwrap();
    assert_eq!(
        harnesses.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        ["claude-code"]
    );
    assert_eq!(harnesses[0].mid_turn_steering(), Some(true));

    let c = client.clone();
    let models =
        zeron_client::runtime::run(async move { Ok(c.list_models(HOST, "claude-code").await) })
            .await
            .unwrap();
    assert_eq!(models.len(), 1, "[1m] variant folded: {models:?}");
    assert_eq!(models[0].label, "Opus 5.5");

    let c = client.clone();
    let refs =
        zeron_client::runtime::run(async move { c.list_refs(HOST, "/Users/dev/live").await })
            .await
            .unwrap();
    assert_eq!(refs[1].worktree_path.as_deref(), Some("/wt/live"));

    let c = client.clone();
    let folders = zeron_client::runtime::run(async move { c.list_folders(HOST, None).await })
        .await
        .unwrap();
    assert!(folders.entries[0].is_repo);

    // Chunked upload (> one slice) with progress.
    let data: Vec<u8> = (0..1_200_000u32).map(|i| (i % 253) as u8).collect();
    let progress = Arc::new(Mutex::new(Vec::new()));
    let seen = progress.clone();
    let c = client.clone();
    let upload = data.clone();
    let path = zeron_client::runtime::run(async move {
        c.upload_attachment(
            HOST,
            "photo 1.png",
            upload,
            Some(Arc::new(move |f| seen.lock().unwrap().push(f))),
        )
        .await
    })
    .await
    .unwrap();
    assert!(path.ends_with("-photo_1.png"), "{path}");
    let committed = service.committed.lock().unwrap().last().cloned().unwrap();
    assert_eq!(committed.1, "photo_1.png");
    assert_eq!(committed.2, data);
    assert_eq!(progress.lock().unwrap().last().copied(), Some(1.0));

    let c = client.clone();
    let image =
        zeron_client::runtime::run(async move { c.read_attachment(HOST, HOST_IMAGE).await })
            .await
            .unwrap();
    assert_eq!(*image, host_image());
    let c = client.clone();
    let page = zeron_client::runtime::run(async move { c.read_attachment(HOST, HOST_PAGE).await })
        .await
        .unwrap();
    assert!(page.len() > 2 * READ_CHUNK_BYTES, "spans several chunks");
    assert_eq!(*page, host_page());

    let c = client.clone();
    let (wallpaper, art) =
        zeron_client::runtime::run(async move { c.chat_wallpaper(HOST, None).await })
            .await
            .unwrap();
    assert_eq!(art.as_deref(), Some(host_image().as_slice()));
    assert_eq!(wallpaper.effect, "ascii");
    assert!(wallpaper.chat_background.enabled && !wallpaper.chat_background.scrim);
    let c = client.clone();
    let (_, unchanged) =
        zeron_client::runtime::run(async move { c.chat_wallpaper(HOST, Some("art-1")).await })
            .await
            .unwrap();
    assert!(unchanged.is_none());

    let start = Instant::now();
    loop {
        let pr = client
            .workspace()
            .session(CHAT)
            .and_then(|r| r.pull_request.clone());
        if let Some(pr) = pr {
            assert_eq!(pr.number, 7);
            assert_eq!(client.workspace().pull_requests.open[0].id, CHAT);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "PR status never arrived"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let session = client.open_session(CHAT).unwrap();
    session.set_view_attached(true);
    wait_for("the host's row, from its list and then its change", Duration::from_secs(5), || {
        session.composer().background_shells == 1
    });
    let start = Instant::now();
    while !session.composer().host.capabilities.queued_attachments {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    session
        .send(SendRequest {
            text: "look at this".into(),
            attachments: vec![zeron_client::OutgoingAttachment {
                name: "shot.png".into(),
                mime_type: "image/png".into(),
                data: vec![1, 2, 3, 4, 5],
            }],
            worktree: None,
            busy: Default::default(),
        })
        .unwrap();
    let pending = session.snapshot().pending[0].clone();
    assert_eq!(pending.visible_text, "look at this");
    let reference = pending.images[0].clone();
    let (upload_id, name) = zeron_client::attachments::parse_pending_ref(&reference).unwrap();
    let (upload_id, name) = (upload_id.to_owned(), name.to_owned());
    let start = Instant::now();
    loop {
        let found = service
            .committed
            .lock()
            .unwrap()
            .iter()
            .any(|(id, n, bytes)| *id == upload_id && *n == name && bytes == &vec![1, 2, 3, 4, 5]);
        if found {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "escort never delivered"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let c = client.clone();
    let space_id =
        zeron_client::runtime::run(
            async move { c.create_project(HOST, "/Users/dev/new", true).await },
        )
        .await
        .unwrap();
    assert!(service.spaces.lock().unwrap().contains(&space_id));
    client.shutdown();
}

async fn reachable_host(edge: &MockEdge, service: &Arc<HostService>) -> zeron_rpc::HostRelay {
    let relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        service.clone(),
        Arc::new(|_| true),
    );
    while !edge.relay_host_connected(HOST) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    relay
}

async fn read(client: &Client, path: &str) -> Vec<u8> {
    let (client, path) = (client.clone(), path.to_owned());
    zeron_client::runtime::run(async move { client.read_attachment(HOST, &path).await })
        .await
        .unwrap()
        .to_vec()
}

/// A relaunch: the process ends without a word, so nothing is cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_seen_before_shows_after_a_relaunch_with_no_network() {
    let edge = MockEdge::start().await;
    let service = Arc::new(HostService::default());
    let relay = reachable_host(&edge, &service).await;
    let dir = tempfile::tempdir().unwrap();
    let page = format!(
        "/Users/dev/.zeron/uploads/html/chat-live/{:x}.html",
        Sha256::digest(host_page())
    );
    for (old, kept) in [(true, false), (false, true)] {
        service.old.store(old, std::sync::atomic::Ordering::Relaxed);
        *service.chart.lock().unwrap() = b"first".to_vec();
        let client = phone(&edge, dir.path());
        assert_eq!(read(&client, &page).await, host_page());
        assert_eq!(read(&client, CHART).await, b"first");
        drop(client);

        service.asked.lock().unwrap().clear();
        let client = phone(&edge, dir.path());
        assert_eq!(read(&client, &page).await, host_page());
        assert_eq!(*service.asked.lock().unwrap(), [], "a page never changes");
        *service.chart.lock().unwrap() = b"second".to_vec();
        let shown = read(&client, CHART).await;
        assert_eq!(shown == b"first", kept, "an old host cannot say it changed");
        let asked = |at| {
            service
                .asked
                .lock()
                .unwrap()
                .contains(&(CHART.to_owned(), at))
        };
        while kept && !(asked(u64::MAX) && asked(0)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        while read(&client, CHART).await != b"second" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    drop(relay);
    let client = phone(&edge, dir.path());
    assert_eq!(read(&client, CHART).await, b"second");
    client.shutdown();
    let mut left = std::fs::read_dir(dir.path().join("attachments")).unwrap();
    assert!(left.next().is_none(), "signing out takes the files");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_is_fetched_once_for_all_who_ask_and_goes_on_without_them() {
    let edge = MockEdge::start().await;
    let service = Arc::new(HostService::default());
    let _relay = reachable_host(&edge, &service).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let hold = |on: bool| *service.left.lock().unwrap() = on.then_some(0);
    let asked = |path: &str| service.pieces_of(path);
    let ask = async |path: &'static str| {
        let before = asked(path).len();
        let client = client.clone();
        let asker = tokio::spawn(async move { client.read_attachment(HOST, path).await });
        let start = Instant::now();
        while asked(path).len() == before && start.elapsed() < Duration::from_millis(500) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        asker
    };

    hold(true);
    let gone = ask(HOST_PAGE).await;
    let stays = ask(HOST_PAGE).await;
    gone.abort();
    client.on_background();
    let before = asked(HOST_PAGE);
    hold(false);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        asked(HOST_PAGE),
        before,
        "nothing is asked for in the background"
    );
    client.on_foreground();
    assert_eq!(**stays.await.unwrap().unwrap(), host_page());
    let mut once = asked(HOST_PAGE);
    once.dedup();
    assert_eq!(asked(HOST_PAGE), once);

    hold(true);
    ask(HOST_IMAGE).await.abort();
    hold(false);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let landed = asked(HOST_IMAGE);
    assert_eq!(read(&client, HOST_IMAGE).await, host_image());
    let mut again = asked(HOST_IMAGE);
    again.retain(|piece| *piece != u64::MAX);
    assert_eq!(again, landed, "it arrived with nobody waiting");

    hold(true);
    let asker = ask(CHART).await;
    client.shutdown();
    assert!(matches!(asker.await.unwrap(), Err(ClientError::Closed)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_viewer_ends_its_download_unless_a_row_waits_for_it() {
    let edge = MockEdge::start().await;
    let service = Arc::new(HostService::default());
    let _relay = reachable_host(&edge, &service).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let look = |path: &str| {
        let load = Arc::new(client.open_attachment(HOST, path, true, None));
        let looking = load.clone();
        (load, tokio::spawn(async move { looking.next().await }))
    };

    *service.left.lock().unwrap() = Some(6);
    let (load, looking) = look(HOST_PAGE);
    while load.progress().is_none_or(|part| part < 0.25) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    load.close();
    assert!(matches!(looking.await.unwrap(), Err(ClientError::Closed)));
    *service.left.lock().unwrap() = None;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = service.pieces_of(HOST_PAGE);
    assert!(
        asked.len() <= 6 + 4,
        "nobody wants more than was answered or on its way: {asked:?}"
    );

    let (load, looking) = look(HOST_PAGE);
    assert_eq!(**looking.await.unwrap().unwrap().unwrap(), host_page());
    assert!(load.next().await.unwrap().is_none());
    let all = service.pieces_of(HOST_PAGE);
    let mut once = all.clone();
    once.dedup();
    assert!(
        all.len() - once.len() <= 4,
        "only what was on its way is fetched again: {all:?}"
    );

    *service.left.lock().unwrap() = Some(0);
    let (load, looking) = look(HOST_IMAGE);
    let row = tokio::spawn({
        let client = client.clone();
        async move { client.read_attachment(HOST, HOST_IMAGE).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    load.close();
    assert!(looking.await.unwrap().is_err());
    *service.left.lock().unwrap() = None;
    assert_eq!(**row.await.unwrap().unwrap(), host_image());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_projects_file_shows_again_with_no_network() {
    let edge = MockEdge::start().await;
    let service = Arc::new(HostService::default());
    let first = vec![b'a'; 100_000];
    for path in ["shots/chart.png", "docs/notes.md"] {
        let relay = reachable_host(&edge, &service).await;
        let dir = tempfile::tempdir().unwrap();
        let look = |client: &Client| client.open_project_file(HOST, SPACE, path, None);
        *service.chart.lock().unwrap() = first.clone();
        let client = phone(&edge, dir.path());
        assert_eq!(**look(&client).next().await.unwrap().unwrap(), first);
        drop(client);

        *service.chart.lock().unwrap() = b"second".to_vec();
        let client = phone(&edge, dir.path());
        let load = look(&client);
        assert_eq!(**load.next().await.unwrap().unwrap(), first);
        let now = load.next().await.unwrap().unwrap();
        assert_eq!(**now, b"second"[..], "{path} changed since");
        assert!(load.next().await.unwrap().is_none());
        drop((client, load, relay));

        let client = phone(&edge, dir.path());
        let load = look(&client);
        assert_eq!(**load.next().await.unwrap().unwrap(), b"second"[..]);
        assert!(
            load.next().await.is_err(),
            "{path} may have changed since, and nothing says so"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_shows_as_a_lighter_copy_until_somebody_looks_closer() {
    async fn next(load: &zeron_client::attachments::FileLoad) -> Option<String> {
        let shown = load.next().await.unwrap()?;
        Some(String::from_utf8(shown.to_vec()).unwrap())
    }
    let edge = MockEdge::start().await;
    let service = Arc::new(HostService::default());
    let mut relay = Some(reachable_host(&edge, &service).await);
    let screen = Some([1320, 2868]);
    type Open = fn(&Client, Option<[u32; 2]>) -> zeron_client::attachments::FileLoad;
    let ways: [Open; 2] = [
        |client, fit| client.open_attachment(HOST, CHART, true, fit),
        |client, fit| client.open_project_file(HOST, SPACE, "chart.png", fit),
    ];
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    for (open, dir) in ways.iter().zip(&dirs) {
        *service.chart.lock().unwrap() = b"large".to_vec();
        let client = phone(&edge, dir.path());
        let load = open(&client, screen);
        assert_eq!(next(&load).await.unwrap(), "large in 440");
        assert_eq!(next(&load).await.unwrap(), "large in 1320");
        assert_eq!(next(&load).await, None);
        let turned = open(&client, Some([2868, 1320]));
        assert_eq!(next(&turned).await.unwrap(), "large in 1320", "the copy at hand");
        assert_eq!(next(&turned).await.unwrap(), "large in 2868");
        assert_eq!(next(&turned).await, None);
        drop((load, turned, client));

        *service.chart.lock().unwrap() = b"large, new".to_vec();
        let client = phone(&edge, dir.path());
        let load = open(&client, screen);
        assert_eq!(next(&load).await.unwrap(), "large in 1320");
        assert_eq!(next(&load).await.unwrap(), "large, new in 1320");
        assert_eq!(**load.original().await.unwrap(), b"large, new"[..]);
        assert_eq!(next(&load).await, None);

        *service.chart.lock().unwrap() = b"small".to_vec();
        let load = open(&client, screen);
        assert_eq!(next(&load).await.unwrap(), "large, new in 1320");
        assert_eq!(next(&load).await.unwrap(), "small");
        let load = open(&client, screen);
        assert_eq!(
            next(&load).await.unwrap(),
            "small",
            "the copy is out of date"
        );
        assert_eq!(next(&load).await, None);
        assert_eq!(**load.original().await.unwrap(), b"small"[..]);
        *service.chart.lock().unwrap() = b"large".to_vec();
        let load = open(&client, screen);
        while next(&load).await.is_some() {}
        load.original().await.unwrap();
    }
    relay.take();
    for (open, dir) in ways.iter().zip(&dirs) {
        let client = phone(&edge, dir.path());
        let load = open(&client, screen);
        assert_eq!(next(&load).await.unwrap(), "large in 1320");
        assert_eq!(
            **load.original().await.unwrap(),
            b"large"[..],
            "offline too"
        );
    }

    let _relay = reachable_host(&edge, &service).await;
    service
        .old
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let load = ways[0](&client, screen);
    assert_eq!(next(&load).await.unwrap(), "large", "an older host");
    assert_eq!(next(&load).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_chats_newest_pages_are_on_their_way_before_their_rows() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let service = Arc::new(HostService::default());
    let _relay = reachable_host(&edge, &service).await;
    let path = |name: &str| format!("/Users/dev/.zeron/uploads/html/chat-live/{name}.html");
    let host_doc = LoroDoc::new();
    let publish = |name: &str| {
        let before = host_doc.oplog_vv();
        let entry = serde_json::json!({ "id": name, "role": "assistant", "createdAt": 1000, "deviceId": HOST,
            "status": "complete", "parts": [{ "kind": "tool", "id": "h1", "resolved": true, "isError": false,
                "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": {} },
                "htmlRender": { "path": path(name), "title": name, "height": 400 } }] });
        SessionDoc::from_doc(host_doc.clone())
            .push_message(&serde_json::from_value(entry).unwrap())
            .unwrap();
        host_doc.commit();
        let update = host_doc.export(ExportMode::updates(&before)).unwrap();
        edge.inject(CHAT, HOST, update);
    };
    let asked = |name: &str| service.pieces_of(&path(name)).len();
    // (One more is what tells a host that sends as little at a time as it is asked for.)
    let whole = 1 + host_page().len().div_ceil(24 * 1024);
    let until = async |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    for name in ["first", "second", "third"] {
        publish(name);
    }
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    await_chat(&client, CHAT).await;
    let session = client.open_session(CHAT).unwrap();
    session.set_view_attached(true);
    until("the newest two", &|| {
        asked("second") + asked("third") == 2 * whole
    })
    .await;
    assert_eq!(asked("first"), 0);
    publish("fourth");
    until("one published meanwhile", &|| asked("fourth") == whole).await;
    let row = client.open_attachment(HOST, &path("fourth"), false, None);
    assert_eq!(**row.next().await.unwrap().unwrap(), host_page());
    assert_eq!(asked("fourth"), whole, "its row finds it here");

    let answer = |pieces| *service.left.lock().unwrap() = pieces;
    answer(Some(3));
    publish("fifth");
    until("it began", &|| asked("fifth") == 4).await;
    let tapped = client.clone();
    let tapped = tokio::spawn(async move { tapped.read_attachment(HOST, HOST_IMAGE).await });
    until("a picture is tapped", &|| {
        !service.pieces_of(HOST_IMAGE).is_empty()
    })
    .await;
    answer(Some(6));
    assert_eq!(**tapped.await.unwrap().unwrap(), host_image());
    let order = service.asked.lock().unwrap().clone();
    let mut picture = order.split(|(asked, _)| asked != HOST_IMAGE);
    let at_once = picture.find(|pieces| !pieces.is_empty()).unwrap();
    assert_eq!(at_once.len(), 3, "the page waits: {order:?}");
    until("the page goes on", &|| asked("fifth") == 7).await;

    session.set_view_attached(false);
    answer(None);
    publish("sixth");
    until("the chat goes on", &|| {
        session.snapshot().entry("sixth").is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(asked("sixth"), 0, "nobody is in the chat");
    assert_eq!(asked("fifth"), 7, "nor waits for what had begun");

    session.set_view_attached(true);
    until("both", &|| asked("sixth") == whole).await;
    // (Told again, and the piece that was on its way.)
    until("the rest of it", &|| asked("fifth") == whole + 2).await;
    service
        .old
        .store(true, std::sync::atomic::Ordering::Relaxed);
    publish("seventh");
    until("an older host", &|| asked("seventh") == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(asked("seventh"), 1, "its pieces are large");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pr_watch_waits_for_its_hosts_presence_instead_of_dialing() {
    let pr = |client: &Client| {
        client
            .workspace()
            .session(CHAT)
            .and_then(|r| r.pull_request.clone())
            .map(|pr| pr.number)
    };

    let edge = MockEdge::start().await;
    let doc = Arc::new(Mutex::new(RegistryDoc::new(HOST)));
    {
        let (device, space, chat) = host_rows(Utc::now());
        let mut doc = doc.lock().unwrap();
        doc.upsert_device(&device).unwrap();
        doc.upsert_space(&space).unwrap();
        doc.upsert_chat(&chat).unwrap();
    }
    let host = RegistryClient::connect(&edge.registry.url(), doc.clone(), HOST)
        .await
        .unwrap();
    host.nudge();
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    until("the chat to list", 10, || client.workspace().session(CHAT).is_some()).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(edge.relay_client_dials(HOST), 0, "dialed a host with no presence");

    let relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        Arc::new(HostService::default()),
        Arc::new(|_| true),
    );
    until("the host's relay", 10, || edge.relay_host_connected(HOST)).await;
    let beat = Instant::now();
    host.set_presence(zeron_client_now());
    until("the PR status", 10, || pr(&client) == Some(7)).await;
    assert!(
        beat.elapsed() < Duration::from_secs(3),
        "the watch waited {:?} after the host's beat",
        beat.elapsed()
    );

    drop(relay);
    host.set_presence(zeron_client_now() - 60_000);
    until("the host to read offline", 10, || {
        client.workspace().device(HOST).is_some_and(|d| !d.online)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let settled = edge.relay_client_dials(HOST);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(
        edge.relay_client_dials(HOST),
        settled,
        "kept dialing a host that went offline"
    );
    assert_eq!(pr(&client), Some(7), "the PR left the chat with its host");
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pull_request_watch_on_a_deleted_folder_ends_until_a_turn_runs_there() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    let service = Arc::new(HostService::default());
    *service.folder_gone.lock().unwrap() = true;
    let refused = || *service.refused_watches.lock().unwrap();
    let _relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        service.clone(),
        Arc::new(|_| true),
    );
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    until("the watch to be refused", 10, || refused() > 0).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let in_front = refused();
    client.on_background();
    client.on_foreground();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let returned = refused() - in_front;
    eprintln!("refused: {in_front} in the first 5 s, {returned} in the 2 s after a return");
    assert_eq!((in_front, returned), (1, 0));

    host.client.set_presence(zeron_client_now() - 46_000);
    until("the host to read offline", 10, || {
        client.workspace().device(HOST).is_some_and(|d| !d.online)
    })
    .await;
    host.client.set_presence(zeron_client_now());
    until("a host that was away to be asked again", 5, || refused() == 2).await;

    *service.folder_gone.lock().unwrap() = false;
    host.runs(true);
    until("the PR of the folder the turn made again", 5, || {
        client.workspace().session(CHAT).and_then(|r| r.pull_request.clone()).map(|pr| pr.number) == Some(7)
    })
    .await;
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_chat_that_ended_while_the_phone_was_away_reads_so_on_its_return() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    host.runs(true);
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let reads = |indicator| {
        client.workspace().session(CHAT).is_some_and(|r| r.host_indicator == indicator)
    };
    until("the running chat", 10, || reads(ChatIndicator::Working)).await;

    client.on_background();
    edge.hush_registry();
    host.runs(false);
    tokio::time::sleep(Duration::from_millis(8_100)).await;
    assert!(reads(ChatIndicator::Working), "the dead socket carried the change");
    let back = Instant::now();
    client.on_foreground();
    until("the row to read ended", 20, || !reads(ChatIndicator::Working)).await;
    let waited = back.elapsed();
    eprintln!("the list was current {waited:?} after the return");
    assert!(waited < Duration::from_secs(3), "waited {waited:?}");
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_host_leaves_what_the_phone_last_knew_of_its_models() {
    use zeron_client::model_menu::{MenuModels, MenuScope, ModelMenu, ModelProvider};
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    let service = Arc::new(HostService::default());
    let answers = |how: Models| *service.models.lock().unwrap() = how;
    let _relay = zeron_rpc::HostRelay::spawn(
        zeron_rpc::HostRelayConfig::new(
            edge.edge_url(),
            HOST,
            Arc::new(zeron_rpc::StaticToken("t".into())),
        ),
        service.clone(),
        Arc::new(|_| true),
    );
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    until("the host", 10, || {
        edge.relay_host_connected(HOST)
            && client.workspace().device(HOST).is_some_and(|d| d.online)
    })
    .await;
    let open = || {
        let scope = MenuScope { agents: true, accounts: true };
        client.open_model_menu(HOST, vec![ModelProvider::agent("claude-code")], scope, || {})
    };
    let shows = |menu: &ModelMenu| {
        let groups = menu.groups();
        let claude = groups.iter().find(|g| g.provider == ModelProvider::agent("claude-code"));
        claude.expect("the provider in use is always listed").models.clone()
    };
    let opus = |models: &MenuModels| {
        matches!(models, MenuModels::Ready(list) if list.len() == 1 && list[0].label == "Opus 5.5")
    };

    answers(Models::Silent);
    let asked = Instant::now();
    let menu = open();
    assert_eq!(shows(&menu), MenuModels::Loading, "nothing is known of a device never seen");
    until("the not-loaded state", 12, || shows(&menu) == MenuModels::Failed(None)).await;
    let gave_up = asked.elapsed();
    assert!(gave_up >= Duration::from_secs(9), "gave up after {gave_up:?}");
    answers(Models::Lists);
    until("the late answer", 5, || opus(&shows(&menu))).await;
    let agents: Vec<_> = menu.groups().into_iter().map(|g| g.provider.harness).collect();
    assert_eq!(agents, ["claude-code"], "an agent the host does not offer went away");

    answers(Models::Silent);
    let asked = Instant::now();
    let menu = open();
    let known = shows(&menu);
    let shown = asked.elapsed();
    assert!(opus(&known), "{known:?}");
    assert!(shown < gave_up / 2, "the known list took {shown:?}, as if it waited for the host");
    let ask = tokio::time::timeout(Duration::from_secs(2), client.list_models(HOST, "claude-code"));
    assert!(ask.await.is_err(), "the host answered");
    answers(Models::Refuses);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(opus(&shows(&menu)), "a refusal took the list away");
    eprintln!("nothing known: not loaded after {gave_up:?}; known: listed after {shown:?}");
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launch_with_no_network_dials_nothing_until_the_network_comes_back() {
    let edge = MockEdge::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    tokio::time::sleep(Duration::from_millis(50)).await;
    client.set_network_online(false);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(edge.connections(), 0, "dialed with no network");

    let back = Instant::now();
    client.set_network_online(true);
    while edge.connections() == 0 {
        assert!(back.elapsed() < Duration::from_secs(2), "didn't dial once the network was back");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_online_launch_dials_as_soon_as_the_network_is_reported() {
    let edge = MockEdge::start().await;
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let client = phone(&edge, dir.path());
    // From the report, not from the launch: building the client is most of a launch's
    // time beside eleven other tests, and isn't the wait this is about.
    let report = Instant::now();
    client.set_network_online(true);
    while edge.connections() == 0 {
        assert!(start.elapsed() < Duration::from_secs(2), "never dialed");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let reported = report.elapsed();
    assert!(reported < Duration::from_millis(150), "an online launch waited {reported:?}");
    client.shutdown();

    let edge = MockEdge::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let built = Instant::now();
    while edge.connections() == 0 {
        assert!(built.elapsed() < Duration::from_secs(10), "never dialed without a report");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let unreported = built.elapsed();
    // One second of patience, and room for a machine busy with the other tests.
    assert!(
        unreported < Duration::from_millis(2500),
        "a platform that never reports waited {unreported:?}"
    );
    eprintln!("first dial: reported online {reported:?}, never reported {unreported:?}");
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_born_sessions_reach_the_host_before_their_first_command() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    let start = Instant::now();
    while !client.workspace().synced || client.workspace().project(SPACE).is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "sync");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let chat_id = client
        .create_session(zeron_client::NewSession {
            target: zeron_client::SessionTarget::Project {
                space_id: SPACE.into(),
            },
            config: None,
            branch: None,
            cwd: None,
            title: None,
        })
        .unwrap();
    let session = client.open_session(&chat_id).unwrap();
    session.send(SendRequest::text("first words")).unwrap();
    let start = Instant::now();
    loop {
        let row = host.doc.lock().unwrap().chat(&chat_id).unwrap();
        if let Some(row) = row {
            assert_eq!(row.room_gen, Some(2));
            assert_eq!(row.device_id, HOST);
            assert_eq!(row.cwd.as_deref(), Some("/Users/dev/live"));
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "chat row never reached the host"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let start = Instant::now();
    while edge.rows(&chat_id).is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "command never reached the room"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(edge.host_hint(&chat_id).as_deref(), Some(HOST));
    client.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acked_command_recovers_failed_host_wake_without_opening_the_chat() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    edge.nudge_status(500);
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    await_chat(&client, CHAT).await;
    let session = client.open_session(CHAT).unwrap();
    session
        .send(SendRequest::text("wake the cold host"))
        .unwrap();
    let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
    let start = Instant::now();
    while edge.rows(CHAT).is_empty() || store.has_pending_chat_updates(CHAT).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let start = Instant::now();
    while edge.nudges(CHAT) < 2 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "host wake was not retried"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        store
            .sync_job_version(CHAT, "viewer-delivery")
            .unwrap()
            .is_some()
    );
    client.shutdown();
    drop(session);
    drop(client);
    let before = edge.nudges(CHAT);
    edge.nudge_status(200);
    let restarted = phone(&edge, dir.path());
    let start = Instant::now();
    while edge.nudges(CHAT) <= before
        || store
            .sync_job_version(CHAT, "viewer-delivery")
            .unwrap()
            .is_some()
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "ACKed command lost its host wake on restart"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    restarted.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_host_wake_settles_instead_of_retrying_forever() {
    let edge = MockEdge::start().await;
    let _host = HostRegistry::start(&edge).await;
    edge.nudge_status(403);
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    await_chat(&client, CHAT).await;
    let session = client.open_session(CHAT).unwrap();
    session
        .send(SendRequest::text("to a foreign host"))
        .unwrap();
    let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
    let start = Instant::now();
    while edge.rows(CHAT).is_empty()
        || store.has_pending_chat_updates(CHAT).unwrap()
        || store
            .sync_job_version(CHAT, "viewer-delivery")
            .unwrap()
            .is_some()
    {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "a refused wake kept its receipt"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let settled = edge.nudges(CHAT);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(edge.nudges(CHAT), settled, "a refused wake was retried");
    client.shutdown();
}

async fn await_chat(client: &Client, chat: &str) {
    let start = Instant::now();
    while client.workspace().session(chat).is_none() {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn immediate_exit_after_first_send_recovers_new_chat_on_each_host_platform() {
    for (platform, harness) in [
        ("windows", HarnessId::Codex),
        ("macos", HarnessId::Cursor),
        ("linux", HarnessId::ClaudeCode),
    ] {
        let edge = MockEdge::start().await;
        let host = HostRegistry::start(&edge).await;
        let (mut device, _, _) = host_rows(Utc::now());
        device.platform = platform.into();
        host.doc.lock().unwrap().upsert_device(&device).unwrap();
        host.client.nudge();
        edge.refuse_chat_joins(true);
        edge.nudge_status(500);
        let dir = tempfile::tempdir().unwrap();
        let client = phone(&edge, dir.path());
        await_chat(&client, CHAT).await;
        let chat = client
            .create_session(zeron_client::NewSession {
                target: zeron_client::SessionTarget::Project {
                    space_id: SPACE.into(),
                },
                config: Some(ChatConfig {
                    harness,
                    model: None,
                    reasoning: None,
                    unrecognized_reasoning: None,
                    unrecognized_sandbox: None,
                    model_options: Default::default(),
                    sandbox: SandboxLevel::WorkspaceWrite,
                    instructions: String::new(),
                    profile_id: None,
                    instance_id: None,
                    disabled_tools: Vec::new(),
                    access: Default::default(),
                    plan: false,
                    mission: None,
                    tandem: None,
                }),
                branch: None,
                cwd: None,
                title: None,
            })
            .unwrap();
        let session = client.open_session(&chat).unwrap();
        let SendOutcome::Started { message_id } = session
            .send(SendRequest::text("first message before closing"))
            .unwrap()
        else {
            panic!()
        };
        let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
        let saved = zeron_sync::load_registry(&store, "ios-live")
            .unwrap()
            .unwrap();
        assert!(
            saved.chat(&chat).unwrap().is_some(),
            "{platform}: first send returned before its registry row was saved"
        );
        assert!(!session.snapshot().working);
        client.shutdown();
        drop(session);
        drop(client);
        edge.refuse_chat_joins(false);
        edge.nudge_status(200);
        let restarted = phone(&edge, dir.path());
        assert!(
            restarted.workspace().session(&chat).is_some(),
            "{platform}: new registry row was not durable"
        );
        let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
        let start = Instant::now();
        while edge.rows(&chat).is_empty()
            || edge.nudges(&chat) == 0
            || store.has_pending_chat_updates(&chat).unwrap()
            || store
                .sync_job_version(&chat, "viewer-delivery")
                .unwrap()
                .is_some()
        {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{platform}: first send was stranded without a UI open"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let doc = SessionDoc::from_doc(LoroDoc::new());
        for row in edge.rows(&chat) {
            doc.doc().import(&row.bytes).unwrap();
        }
        let commands = doc.read_commands().unwrap();
        assert_eq!(
            commands.len(),
            1,
            "{platform}: recovery duplicated the command"
        );
        assert!(
            matches!(&commands[0].payload, SessionCommandPayload::Run { request, message_id: id } if id.as_str() == message_id.as_str() && request.harness == Some(harness))
        );
        restarted.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stalled_wakes_yield_delivery_capacity_to_later_chats() {
    let edge = MockEdge::start().await;
    let host = HostRegistry::start(&edge).await;
    edge.nudge_status(500);
    edge.nudge_status_for("z-healthy", 200);
    for n in 0..9 {
        let (_, _, mut row) = host_rows(Utc::now());
        row.id = if n == 8 {
            "z-healthy".into()
        } else {
            format!("a-stalled-{n}")
        };
        host.doc.lock().unwrap().upsert_chat(&row).unwrap();
    }
    host.client.nudge();
    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge, dir.path());
    await_chat(&client, "z-healthy").await;
    for n in 0..8 {
        client
            .open_session(&format!("a-stalled-{n}"))
            .unwrap()
            .send(SendRequest::text("stalled wake"))
            .unwrap();
    }
    let start = Instant::now();
    while edge.nudges("a-stalled-7") == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "delivery slots did not fill"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    client
        .open_session("z-healthy")
        .unwrap()
        .send(SendRequest::text("healthy destination"))
        .unwrap();
    let store = zeron_sync::DocsStore::open(dir.path()).unwrap();
    let start = Instant::now();
    while edge.nudges("z-healthy") == 0
        || store
            .sync_job_version("z-healthy", "viewer-delivery")
            .unwrap()
            .is_some()
    {
        assert!(
            start.elapsed() < Duration::from_secs(16),
            "stalled wakes starved the next delivery"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        store
            .sync_job_version("a-stalled-0", "viewer-delivery")
            .unwrap()
            .is_some(),
        "yielding must preserve the stalled obligation"
    );
    client.shutdown();
}
