//! In a file of its own: tests of one file share the client's two threads, and this one keeps them busy for a minute.

mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use loro::{ExportMode, LoroDoc};
use serde_json::json;
use support::mock_edge::MockEdge;
use zeron_client::events::NullListener;
use zeron_client::{Client, ClientConfig, Credentials, MessageRole, SendRequest};
use zeron_doc::{MessagePart, RegistryDoc, SessionDoc, SessionMessageEntry};
use zeron_proto::Chat;
use zeron_sync::RegistryClient;

const HOST: &str = "dev-mac";
const CHAT: &str = "chat-live";
const SPACE: &str = "space-live";

fn chat(id: &str, preview: Option<String>) -> Chat {
    let now = Utc::now();
    serde_json::from_value(json!({
        "id": id,
        "deviceId": HOST,
        "title": "Live chat",
        "archived": false,
        "cwd": "/Users/dev/live",
        "config": { "harness": "claude-code", "sandbox": "workspace-write" },
        "lastReplyPreview": preview,
        "lastMessageAt": now,
        "createdAt": now,
        "spaceId": SPACE,
        "roomGen": 2,
    }))
    .unwrap()
}

fn host_rows() -> RegistryDoc {
    let now = Utc::now();
    let device = json!({
        "id": HOST,
        "name": "MacBook Pro",
        "platform": "macos",
        "lastSeenAt": now,
        "createdAt": now,
        "version": env!("CARGO_PKG_VERSION"),
        "capabilities": zeron_client::rpc::capability::ALL_QUEUE,
    });
    let space = json!({
        "id": SPACE,
        "deviceId": HOST,
        "path": "/Users/dev/live",
        "name": "Live",
        "gitDetected": true,
        "createdAt": now,
    });
    let mut doc = RegistryDoc::new(HOST);
    doc.upsert_device(&serde_json::from_value(device).unwrap())
        .unwrap();
    doc.upsert_space(&serde_json::from_value(space).unwrap())
        .unwrap();
    doc.upsert_chat(&chat(CHAT, None)).unwrap();
    doc
}

fn phone(edge_url: &str, dir: &std::path::Path) -> Client {
    let mut config = ClientConfig::new(edge_url, dir);
    config.device_id = "ios-live".into();
    let credentials = Credentials::Dev {
        user_id: "user-1".into(),
        org_id: "org-1".into(),
    };
    Client::new(config, credentials, Arc::new(NullListener)).unwrap()
}

fn noise(seed: usize, len: usize) -> String {
    let mut state = (seed as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(b'0' + (state % 75) as u8)
        })
        .collect()
}

fn reply(id: String, text: String) -> SessionMessageEntry {
    SessionMessageEntry {
        id,
        role: MessageRole::Assistant,
        parts: vec![MessagePart::Text {
            id: "t0".into(),
            text,
        }],
        created_at: Utc::now().timestamp_millis(),
        device_id: HOST.into(),
        status: Some(zeron_doc::MessageStatus::Complete),
        continuation_of: None,
        duration_ms: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
    }
}

/// The bytes a client's store was asked to hold, counted by the database itself.
struct WrittenBytes(zeron_sync::DocsStore);

impl WrittenBytes {
    fn count(dir: &std::path::Path) -> Self {
        let store = zeron_sync::DocsStore::open(dir).unwrap();
        let mut sql = "INSERT INTO processed_commands VALUES ('written', 0);".to_owned();
        for (table, event) in [
            ("snapshots", "INSERT"),
            ("snapshots", "UPDATE OF bytes"),
            ("row_deltas", "INSERT"),
            ("snapshot_deltas", "INSERT"),
            ("chat_inbox", "INSERT"),
            ("chat_outbox", "INSERT"),
        ] {
            sql += &format!(
                "CREATE TRIGGER \"count {event} {table}\" AFTER {event} ON {table} BEGIN
                     UPDATE processed_commands SET processed_at = processed_at + length(NEW.bytes)
                     WHERE command_id = 'written';
                 END;"
            );
        }
        store.exec_sql_for_test(&sql).unwrap();
        Self(store)
    }

    fn total(&self) -> i64 {
        self.0
            .processed_commands()
            .unwrap()
            .iter()
            .find(|(id, _)| id == "written")
            .unwrap()
            .1
    }

    async fn settled(&self) -> i64 {
        let mut last = (self.total(), Instant::now());
        while last.1.elapsed() < Duration::from_secs(3) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let total = self.total();
            if total != last.0 {
                last = (total, Instant::now());
            }
        }
        last.0
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_chat_and_a_large_list_save_only_what_changed_and_survive_a_crash() {
    const LIST: usize = 3000;
    const MESSAGES: usize = 100;
    const CHANGES: usize = 60;
    let edge = MockEdge::start().await;
    let list: Vec<zeron_doc::RowOp> = (0..LIST)
        .flat_map(|n| {
            let mut doc = RegistryDoc::new(HOST);
            doc.upsert_chat(&chat(&format!("list-{n}"), Some(noise(n, 2000))))
                .unwrap();
            doc.take_pushable().remove(0).ops
        })
        .collect();
    for (n, ops) in list.chunks(300).enumerate() {
        let push = json!({ "batch": format!("list-{n}"), "ops": ops });
        edge.registry.apply_push(HOST, &push.to_string()).unwrap();
    }
    let host_list = Arc::new(Mutex::new(host_rows()));
    let host = RegistryClient::connect(&edge.registry.url(), host_list.clone(), HOST)
        .await
        .unwrap();
    host.nudge();
    host.set_presence(Utc::now().timestamp_millis());
    let host_doc = SessionDoc::init(CHAT).unwrap();
    let mut sent = loro::VersionVector::default();
    let mut publish = |edge: &MockEdge| {
        host_doc.doc().commit();
        edge.inject(
            CHAT,
            HOST,
            host_doc.doc().export(ExportMode::updates(&sent)).unwrap(),
        );
        sent = host_doc.doc().oplog_vv();
    };
    for n in 0..MESSAGES {
        host_doc
            .push_message(&reply(format!("m{n}"), noise(n, 40_000)))
            .unwrap();
        if n % 10 == 9 {
            publish(&edge);
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let client = phone(&edge.edge_url(), dir.path());
    let written = WrittenBytes::count(dir.path());
    // Messages of the chat, rows of the list, and new titles in it.
    let shown = |client: &Client| {
        let messages = client
            .open_session(CHAT)
            .map_or(0, |s| s.snapshot().transcript().len());
        let workspace = client.workspace();
        let rows = (0..LIST).filter_map(|n| workspace.session(&format!("list-{n}")));
        let titles = rows.map(|row| row.title.starts_with("Title "));
        let titles: Vec<bool> = titles.collect();
        let renamed = titles.iter().filter(|new| **new).count();
        (messages, titles.len(), renamed)
    };
    let reach = async |client: &Client, wanted: (usize, usize, usize)| {
        let start = Instant::now();
        loop {
            let now = shown(client);
            if now == wanted {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "shows {now:?}, not {wanted:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let start = Instant::now();
    while client.workspace().session(CHAT).is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "no list");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let session = client.open_session(CHAT).unwrap();
    session.set_view_attached(true);
    reach(&client, (MESSAGES, LIST, 0)).await;
    let before = written.settled().await;

    for n in 0..CHANGES {
        host_list
            .lock()
            .unwrap()
            .rename_chat(&format!("list-{n}"), &format!("Title {n}"))
            .unwrap();
        host.nudge();
        host_doc
            .push_message(&reply(format!("live{n}"), noise(n, 200)))
            .unwrap();
        publish(&edge);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let after = (MESSAGES + CHANGES, LIST, CHANGES);
    reach(&client, after).await;
    let streamed = written.settled().await - before;
    eprintln!("{CHANGES} changed rows and {CHANGES} streamed replies wrote {streamed} bytes");
    assert!(
        streamed < 1_000_000,
        "saved {streamed} bytes for what changed"
    );

    edge.registry.set_refuse_joins(true);
    edge.registry.drop_all_connections();
    edge.refuse_chat_joins(true);
    edge.kick(CHAT);
    client
        .rename_session("list-100", "Renamed before the crash")
        .unwrap();
    session
        .send(SendRequest::text("sent before the crash"))
        .unwrap();
    let crashed = tempfile::tempdir().unwrap();
    let copy = crashed.path().join(written.0.path().file_name().unwrap());
    written
        .0
        .exec_sql_for_test(&format!("VACUUM INTO '{}'", copy.display()))
        .unwrap();
    client.shutdown();
    drop(session);
    drop(client);

    let offline = phone("http://127.0.0.1:9", crashed.path());
    reach(&offline, after).await;
    offline.shutdown();
    drop(offline);

    edge.registry.set_refuse_joins(false);
    edge.refuse_chat_joins(false);
    let restarted = phone(&edge.edge_url(), crashed.path());
    let start = Instant::now();
    loop {
        let sent = SessionDoc::from_doc(LoroDoc::new());
        for row in edge.rows(CHAT) {
            sent.doc().import(&row.bytes).unwrap();
        }
        let delivered = sent.read_commands().unwrap().len() == 1;
        let renamed = host_list
            .lock()
            .unwrap()
            .chat("list-100")
            .unwrap()
            .and_then(|c| c.title);
        if delivered && renamed.as_deref() == Some("Renamed before the crash") {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "an unsent write was lost: delivered {delivered}, title {renamed:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    restarted.shutdown();
}
