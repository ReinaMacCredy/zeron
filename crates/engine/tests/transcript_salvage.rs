use std::sync::Arc;
use std::time::Duration;

use zeron_doc::{MessagePart, MessageRole, MessageStatus, SessionDoc, SessionMessageEntry};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_proto::HarnessId;

const CHAT: &str = "chat-salvage";
const CURRENT: &str = "chat-current";

fn assemble(dir: &std::path::Path) -> EngineCore {
    EngineCore::assemble(dir, Arc::new(HarnessRegistry::new()), HarnessId::Mock, None)
        .expect("engine core assembles")
}

fn entry(
    id: &str,
    role: MessageRole,
    text: &str,
    status: Option<MessageStatus>,
) -> SessionMessageEntry {
    SessionMessageEntry {
        id: id.into(),
        role,
        parts: vec![MessagePart::Text {
            id: "t0".into(),
            text: text.into(),
        }],
        created_at: 1_700_000_000_000,
        device_id: "lost-device".into(),
        status,
        continuation_of: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
        duration_ms: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn blank_journaled_chat_recovers_entries_from_fat_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");

    {
        let core = assemble(&dir);
        let client = zeron_rpc::memory_client(core.rpc_service());
        for chat in [CHAT, CURRENT] {
            client
                .call(
                    zeron_rpc::methods::MUTATE,
                    serde_json::json!({
                        "op": "createChat",
                        "chatId": chat,
                        "deviceId": core.device_id,
                    }),
                )
                .await
                .expect("createChat");
        }
        core.shutdown().await;
    }

    let org_dir = dir.join("orgs").join("dev-org").join("dev-user");
    let journals = org_dir.join("journals");
    std::fs::create_dir_all(&journals).unwrap();
    for chat in [CHAT, CURRENT] {
        std::fs::write(
            journals.join(format!("{chat}.jsonl")),
            "{\"seq\":1,\"event\":{\"type\":\"sessionStarted\"}}\n",
        )
        .unwrap();
    }
    let fat = SessionDoc::init(CHAT).unwrap();
    fat.push_message(&entry(
        "u-1",
        MessageRole::User,
        "the codeword is PINEAPPLE",
        None,
    ))
    .unwrap();
    fat.push_message(&entry(
        "a-1",
        MessageRole::Assistant,
        "acknowledged: PINEAPPLE",
        Some(MessageStatus::Complete),
    ))
    .unwrap();
    let fat_bytes = fat.export_snapshot().unwrap();
    {
        let store = zeron_sync::DocsStore::open(&org_dir).unwrap();
        store
            .save_snapshot(&format!("{CHAT}.pre-chat2"), &fat_bytes)
            .unwrap();
        // Decoding this one fails and owes a retry, so a salvage that reads it shows.
        store
            .save_verified_snapshot_with_cursor(CURRENT, b"not a document", 1, 2)
            .unwrap();
    }

    let core = assemble(&dir);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let entries = loop {
        let entries = core
            .doc_host
            .open(CHAT)
            .ok()
            .and_then(|h| h.doc().read_entries().ok())
            .unwrap_or_default();
        if entries.len() == 2 {
            break entries;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "salvage never refilled the transcript: {entries:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(entries[0].id, "u-1");
    assert_eq!(entries[0].role, MessageRole::User);
    assert_eq!(entries[1].id, "a-1");
    assert_eq!(entries[1].status, Some(MessageStatus::Complete));

    core.shutdown().await;
    drop(core);
    let core = assemble(&dir);
    tokio::time::sleep(Duration::from_secs(7)).await;
    let after = core
        .doc_host
        .open(CHAT)
        .ok()
        .and_then(|h| h.doc().read_entries().ok())
        .unwrap_or_default();
    assert_eq!(
        after.len(),
        2,
        "salvage duplicated entries on reboot: {after:?}"
    );
    assert_eq!(
        core.doc_host
            .store()
            .sync_job_version(CURRENT, "recovery")
            .unwrap(),
        None,
        "a chat in the current form was loaded and decoded"
    );
    core.shutdown().await;
}
