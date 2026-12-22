use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::mpsc;

use zeron_doc::{QueueSendNow, QueuedMessage, SessionCommandPayload};
use zeron_engine::doc_host::{
    BeginQueueEditOutcome, FinishQueueEditAction, FinishQueueEditOutcome,
};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SandboxLevel,
    SessionStatus, SteeringMode,
};

const CHAT: &str = "chat-queue-attachments";

#[derive(Default)]
struct Ledger {
    read: Mutex<Vec<(String, Vec<String>)>>,
    release: tokio::sync::Notify,
}

struct Recorder {
    ledger: Arc<Ledger>,
}

fn done(status: DoneStatus) -> AgentEvent {
    AgentEvent::Done {
        status,
        result: None,
        error: None,
        session_id: Some("provider-session".into()),
    }
}

#[async_trait]
impl Harness for Recorder {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Recorder"
    }
    fn supports_steering(&self) -> bool {
        true
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::StepBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[ReasoningLevel::Medium]
    }
    fn deterministic_turn_end(&self) -> bool {
        true
    }
    fn stops_turn_in_place(&self) -> bool {
        true
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        mut controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let ledger = self.ledger.clone();
        let (tx, rx) = mpsc::channel::<Result<AgentEvent, HarnessError>>(64);
        tokio::spawn(async move {
            let turn = controls.turn.clone();
            let send = |event: AgentEvent| {
                let tx = tx.clone();
                async move { tx.send(Ok(event)).await.is_ok() }
            };
            let _ = send(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "recorder".into(),
                tools: vec![],
                cwd: request.cwd.clone(),
                session_id: "provider-session".into(),
                assistant_message_id: "a0".into(),
            })
            .await;
            let read = |prompt: &str, files: &[String]| {
                ledger
                    .read
                    .lock()
                    .unwrap()
                    .push((prompt.to_owned(), files.to_vec()));
                prompt.contains("hold")
            };
            let mut holding = read(&request.prompt, &request.attachments);
            if !holding && !send(done(DoneStatus::Completed)).await {
                return;
            }
            loop {
                tokio::select! {
                    biased;
                    _ = controls.interrupt.cancelled() => {
                        let _ = send(done(DoneStatus::Interrupted)).await;
                        return;
                    }
                    _ = ledger.release.notified(), if holding => {
                        holding = false;
                        if !send(done(DoneStatus::Completed)).await {
                            return;
                        }
                    }
                    _ = turn.stop_requested() => {
                        holding = false;
                        if !send(done(DoneStatus::Interrupted)).await {
                            return;
                        }
                    }
                    steer = controls.steering.recv() => {
                        let Some(steer) = steer else { return };
                        if !send(AgentEvent::Steered {
                            assistant_message_id: None,
                            next_assistant_message_id: None,
                        })
                        .await
                        {
                            return;
                        }
                        let starts = !holding;
                        holding |= read(&steer.prompt, &steer.attachments);
                        if starts && !holding && !send(done(DoneStatus::Completed)).await {
                            return;
                        }
                    }
                }
            }
        });
        Ok(
            futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|e| (e, rx)) })
                .boxed(),
        )
    }
}

struct Rig {
    core: EngineCore,
    ledger: Arc<Ledger>,
    dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let ledger = Arc::new(Ledger::default());
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(Recorder {
        ledger: ledger.clone(),
    }));
    let dir = tempfile::tempdir().unwrap();
    let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
        .expect("engine core assembles");
    Rig { core, ledger, dir }
}

fn request(prompt: &str) -> RunRequest {
    RunRequest {
        mcp: None,
        env: Default::default(),
        prompt: prompt.into(),
        harness: Some(HarnessId::Mock),
        model: Some("recorder-1".into()),
        reasoning: Some(ReasoningLevel::Medium),
        model_options: Default::default(),
        cwd: "/tmp".into(),
        sandbox: SandboxLevel::WorkspaceWrite,
        auto_approve: false,
        access: Default::default(),
        plan: false,
        code_mode: false,
        zeron_mcp_only: false,
        attachments: Vec::new(),
        worktree: None,
        branch: None,
        resume: None,
        forked_at: None,
        computer_control: false,
        disabled_tools: Vec::new(),
        extra_mcp: Vec::new(),
        system_instructions: None,
        disable_native_subagents: false,
    }
}

fn status(core: &EngineCore) -> Option<SessionStatus> {
    core.sessions.session_status(CHAT).map(|s| s.status)
}

async fn wait_for(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn read_for(rig: &Rig, words: &str) -> Option<(String, Vec<String>)> {
    rig.ledger
        .read
        .lock()
        .unwrap()
        .iter()
        .find(|(p, _)| p.starts_with(words))
        .cloned()
}

fn files(rig: &Rig) -> Vec<String> {
    let dir = rig.dir.path().join("files");
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("shot.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    let txt = dir.join("note.txt");
    std::fs::write(&txt, b"hello").unwrap();
    vec![
        png.to_string_lossy().into_owned(),
        txt.to_string_lossy().into_owned(),
    ]
}

async fn running(rig: &Rig) {
    rig.core
        .sessions
        .dispatch(CHAT, HarnessId::Mock, request("hold: working"), None)
        .await
        .unwrap();
    wait_for(
        || status(&rig.core) == Some(SessionStatus::Working) && read_for(rig, "hold").is_some(),
        "the turn to run",
    )
    .await;
}

fn queue(rig: &Rig, text: &str, attachments: Vec<String>) -> String {
    rig.core
        .doc_host
        .queue_message_with_behavior(CHAT, text, attachments, true)
        .unwrap()
}

fn rows(rig: &Rig) -> Vec<QueuedMessage> {
    rig.core
        .doc_host
        .open(CHAT)
        .unwrap()
        .doc()
        .read_queue()
        .unwrap()
}

fn queued(rig: &Rig) -> usize {
    rows(rig).len()
}

const UPLOADING: &str = "pending://up-1/shot.png";

fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as i64
}

async fn send_now(rig: &Rig, method: &str, id: &str) -> serde_json::Value {
    zeron_rpc::memory_client(rig.core.rpc_service())
        .call(method, serde_json::json!({ "chatId": CHAT, "id": id }))
        .await
        .unwrap()
}

/// The bytes of [`UPLOADING`] arrive, as the phone sends them.
async fn land(rig: &Rig) -> String {
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
    client
        .call(
            zeron_rpc::methods::UPLOAD_CHUNK,
            serde_json::json!({ "uploadId": "up-1", "seq": 0, "data": png }),
        )
        .await
        .unwrap();
    let reply = client
        .call(
            zeron_rpc::methods::UPLOAD_COMMIT,
            serde_json::json!({ "uploadId": "up-1", "fileName": "shot.png" }),
        )
        .await
        .unwrap();
    reply["path"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_queued_row_with_files_steers_with_them_as_attachments() {
    let rig = rig();
    running(&rig).await;
    let files = files(&rig);
    let id = queue(&rig, "look at these", files.clone());
    assert!(
        rig.core.doc_host.steer_queued_now(CHAT, &id).await.unwrap(),
        "the row steers"
    );
    wait_for(|| read_for(&rig, "look at these").is_some(), "the steer").await;
    let (_, got) = read_for(&rig, "look at these").unwrap();
    assert_eq!(got, files, "its files ride the steer as attachments");
    assert_eq!(queued(&rig), 0);
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_row_from_another_device_steers_once_its_bytes_land() {
    let rig = rig();
    running(&rig).await;
    queue(&rig, "written first", Vec::new());
    let id = queue(&rig, "from my phone", vec![UPLOADING.to_string()]);
    wait_for(|| rows(&rig)[1].awaiting_files, "the row to say it waits").await;
    let reply = send_now(&rig, zeron_rpc::methods::STEER_QUEUED_MESSAGE_NOW, &id).await;
    assert_eq!(
        reply,
        serde_json::json!({ "sent": true, "waitsForFiles": true })
    );
    assert_eq!(rows(&rig)[0].id, id, "it goes next");
    assert_eq!(rows(&rig)[0].send_now, Some(QueueSendNow::Steer));
    assert!(
        read_for(&rig, "from my phone").is_none(),
        "not without its file"
    );
    let landed = land(&rig).await;
    wait_for(|| read_for(&rig, "from my phone").is_some(), "the steer").await;
    let (prompt, got) = read_for(&rig, "from my phone").unwrap();
    assert_eq!(got, vec![landed.clone()], "by this device's path");
    assert!(
        !prompt.contains("pending://"),
        "no ref left in the words: {prompt}"
    );
    assert!(
        read_for(&rig, "written first").is_none(),
        "the turn it joined goes on: the other row still waits for its end"
    );
    assert_eq!(rows(&rig).len(), 1);
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_row_sent_now_interrupts_once_its_bytes_land() {
    let rig = rig();
    running(&rig).await;
    let id = queue(&rig, "hold: look at this", vec![UPLOADING.to_string()]);
    let reply = send_now(&rig, zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW, &id).await;
    assert_eq!(reply["sent"], true);
    assert_eq!(rows(&rig)[0].send_now, Some(QueueSendNow::Interrupt));
    assert_eq!(
        status(&rig.core),
        Some(SessionStatus::Working),
        "the turn runs on meanwhile"
    );
    let landed = land(&rig).await;
    wait_for(
        || read_for(&rig, "hold: look at this").is_some(),
        "the send",
    )
    .await;
    assert_eq!(
        read_for(&rig, "hold: look at this").unwrap().1,
        vec![landed]
    );
    assert_eq!(queued(&rig), 0);
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_send_now_a_phone_wrote_into_the_chat_needs_no_call() {
    let rig = rig();
    running(&rig).await;
    let doc = rig.core.doc_host.open(CHAT).unwrap();
    let write = |id: &str, words: &str, attachments: Vec<String>, how: QueueSendNow| {
        let mut row = QueuedMessage::new(id, words, "phone");
        row.attachments = attachments;
        row.issued_at = now_ms();
        row.send_now = Some(how);
        doc.doc().push_queued(&row).unwrap();
    };
    write("row-words", "not that file", Vec::new(), QueueSendNow::Steer);
    wait_for(|| read_for(&rig, "not that file").is_some(), "the words to steer").await;

    write("row-photo", "this one", vec![UPLOADING.to_string()], QueueSendNow::Steer);
    wait_for(|| rows(&rig).iter().any(|row| row.awaiting_files), "the row to say it waits").await;
    assert!(read_for(&rig, "this one").is_none(), "not without its file");
    let landed = land(&rig).await;
    wait_for(|| read_for(&rig, "this one").is_some(), "the picture to steer").await;
    assert_eq!(read_for(&rig, "this one").unwrap().1, vec![landed]);
    assert_eq!(queued(&rig), 0);
    assert_eq!(status(&rig.core), Some(SessionStatus::Working), "into the turn that ran");

    write("row-stop", "hold: stop, this", vec!["pending://up-2/shot.png".into()], QueueSendNow::Interrupt);
    wait_for(|| rows(&rig).iter().any(|row| row.awaiting_files), "the interrupt to wait").await;
    assert!(rows(&rig)[0].send_now.is_some(), "the turn it was pressed in still runs");
    rig.core.uploads.append("up-2", "iVBORw0KGgo=", Some(0)).unwrap();
    rig.core.uploads.commit("up-2", "shot.png").unwrap();
    rig.core.doc_host.kick_drains();
    wait_for(|| read_for(&rig, "hold: stop, this").is_some(), "the interrupt").await;
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn an_interrupt_that_waited_out_its_turn_spares_the_next_one() {
    let rig = rig();
    running(&rig).await;
    let photo = queue(&rig, "look at this", vec![UPLOADING.to_string()]);
    send_now(&rig, zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW, &photo).await;
    // Another chat's message, as this device's own would wait behind the photo.
    let handle = rig.core.doc_host.open(CHAT).unwrap();
    let mut other = QueuedMessage::new("other", "hold: the next turn", "another-device");
    other.hold_for_turn_end = true;
    handle.doc().push_queued(&other).unwrap();
    rig.ledger.release.notify_one();
    wait_for(
        || read_for(&rig, "hold: the next turn").is_some(),
        "the next turn to begin",
    )
    .await;
    wait_for(
        || rows(&rig)[0].send_now.is_none(),
        "the wish to end with its turn",
    )
    .await;
    land(&rig).await;
    wait_for(|| !rows(&rig)[0].awaiting_files, "the photo to land").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        read_for(&rig, "look at this").is_none(),
        "that turn goes on"
    );
    assert_eq!(status(&rig.core), Some(SessionStatus::Working));
    rig.ledger.release.notify_one();
    wait_for(|| read_for(&rig, "look at this").is_some(), "it goes next").await;
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn an_interrupt_pressed_again_is_for_the_turn_running_then() {
    let rig = rig();
    running(&rig).await;
    let photo = queue(&rig, "look at this", vec![UPLOADING.to_string()]);
    send_now(&rig, zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW, &photo).await;
    let handle = rig.core.doc_host.open(CHAT).unwrap();
    let mut other = QueuedMessage::new("other", "hold: the next turn", "another-device");
    other.hold_for_turn_end = true;
    handle.doc().push_queued(&other).unwrap();
    rig.ledger.release.notify_one();
    let mark = || rows(&rig)[0].send_now;
    wait_for(
        || read_for(&rig, "hold: the next turn").is_some() && mark().is_none(),
        "the wish to end with its turn",
    )
    .await;

    // As a phone presses it: written into the chat.
    let again = Some(QueueSendNow::Interrupt);
    handle.doc().set_queued_send_now(&photo, again).unwrap();
    rig.core.doc_host.kick_drains();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(mark(), again, "the second press stands");
    land(&rig).await;
    wait_for(
        || read_for(&rig, "look at this").is_some(),
        "it to interrupt the turn that would have gone on",
    )
    .await;
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn an_edit_or_a_stop_takes_back_a_send_now_that_waits() {
    let rig = rig();
    running(&rig).await;
    let id = queue(&rig, "changed my mind", vec![UPLOADING.to_string()]);
    let sent = zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW;
    send_now(&rig, sent, &id).await;
    let (lease, hash) = edit_lease(&rig, &id).await;
    rig.core
        .doc_host
        .finish_queued_message_edit_with_attachments(
            CHAT,
            &id,
            &lease,
            FinishQueueEditAction::Cancel,
            None,
            Some(&hash),
            None,
        )
        .await
        .unwrap();
    assert_eq!(rows(&rig)[0].send_now, None, "an edit takes it back");

    send_now(&rig, sent, &id).await;
    rig.core
        .doc_host
        .queue_command(CHAT, SessionCommandPayload::Interrupt { teardown: false })
        .unwrap();
    wait_for(
        || rows(&rig)[0].send_now.is_none(),
        "the Stop to take it back",
    )
    .await;
    land(&rig).await;
    wait_for(
        || !rows(&rig)[0].awaiting_files,
        "the row to say its file is here",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(read_for(&rig, "changed my mind").is_none());
    assert_eq!(queued(&rig), 1, "it waits like any other row");
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_row_sent_now_whose_bytes_are_lost_fails_during_the_turn() {
    let rig = rig();
    running(&rig).await;
    let id = queue(&rig, "never came", vec![UPLOADING.to_string()]);
    send_now(&rig, zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW, &id).await;
    let handle = rig.core.doc_host.open(CHAT).unwrap();
    let mut row = handle.doc().read_queue().unwrap().remove(0);
    row.issued_at -= 16 * 60 * 1000;
    handle.doc().remove_queued(&id).unwrap();
    handle.doc().push_queued(&row).unwrap();
    wait_for(
        || {
            handle.doc().read_commands().unwrap().iter().any(|c| {
                c.status == zeron_doc::SessionCommandStatus::Rejected
                    && c.resolution.as_deref() == Some("attachments never arrived")
            })
        },
        "the row to fail",
    )
    .await;
    assert_eq!(queued(&rig), 0);
    assert_eq!(status(&rig.core), Some(SessionStatus::Working));
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_row_with_files_sent_now_or_drained_keeps_them() {
    let rig = rig();
    running(&rig).await;
    let files = files(&rig);
    let now = queue(&rig, "send this now", files.clone());
    assert!(rig.core.doc_host.send_queued_now(CHAT, &now).await.unwrap());
    wait_for(|| read_for(&rig, "send this now").is_some(), "the send").await;
    assert_eq!(read_for(&rig, "send this now").unwrap().1, files);
    wait_for(
        || status(&rig.core) == Some(SessionStatus::Idle),
        "that turn to end",
    )
    .await;

    rig.core
        .sessions
        .dispatch(CHAT, HarnessId::Mock, request("hold: again"), None)
        .await
        .unwrap();
    wait_for(
        || status(&rig.core) == Some(SessionStatus::Working),
        "the next turn",
    )
    .await;
    queue(&rig, "after the turn", files.clone());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        read_for(&rig, "after the turn").is_none(),
        "held for the turn"
    );
    rig.ledger.release.notify_one();
    wait_for(|| read_for(&rig, "after the turn").is_some(), "the drain").await;
    assert_eq!(read_for(&rig, "after the turn").unwrap().1, files);
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn files_with_no_words_queue_and_reach_the_agent() {
    let rig = rig();
    running(&rig).await;
    let files = files(&rig);
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    client
        .call(
            zeron_rpc::methods::QUEUE_MESSAGE,
            serde_json::json!({
                "chatId": CHAT,
                "text": "",
                "attachments": files,
                "holdForTurnEnd": true,
            }),
        )
        .await
        .expect("a message of files alone is queued");
    assert_eq!(queued(&rig), 1, "it waits in the queue, its files with it");
    rig.ledger.release.notify_one();
    wait_for(
        || read_for(&rig, "See the attached image(s).").is_some(),
        "the drain",
    )
    .await;
    assert_eq!(
        read_for(&rig, "See the attached image(s).").unwrap().1,
        files
    );
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_message_with_no_words_and_no_files_is_refused() {
    let rig = rig();
    assert!(
        rig.core
            .doc_host
            .queue_message_with_behavior(CHAT, "  ", Vec::new(), true)
            .is_err()
    );
    rig.core.sessions.shutdown().await;
}

async fn edit_lease(rig: &Rig, id: &str) -> (String, String) {
    let BeginQueueEditOutcome::Acquired {
        lease_id,
        base_text_hash,
        ..
    } = rig
        .core
        .doc_host
        .begin_queued_message_edit(CHAT, id, "phone", "view-1")
        .await
        .unwrap()
    else {
        panic!("the edit is acquired");
    };
    (lease_id, base_text_hash)
}

#[tokio::test]
async fn clearing_the_words_of_a_row_with_files_keeps_it() {
    let rig = rig();
    running(&rig).await;
    let files = files(&rig);
    let id = queue(&rig, "look at these", files.clone());
    let (lease, hash) = edit_lease(&rig, &id).await;
    assert!(matches!(
        rig.core
            .doc_host
            .finish_queued_message_edit_with_attachments(
                CHAT,
                &id,
                &lease,
                FinishQueueEditAction::Commit,
                Some(""),
                Some(&hash),
                Some(&files),
            )
            .await
            .unwrap(),
        FinishQueueEditOutcome::Committed
    ));
    let rows = rig
        .core
        .doc_host
        .open(CHAT)
        .unwrap()
        .doc()
        .read_queue()
        .unwrap();
    assert_eq!(rows.len(), 1, "the row stays");
    assert_eq!(rows[0].text, "See the attached image(s).");
    assert_eq!(rows[0].attachments, files);

    let (lease, hash) = edit_lease(&rig, &id).await;
    rig.core
        .doc_host
        .finish_queued_message_edit_with_attachments(
            CHAT,
            &id,
            &lease,
            FinishQueueEditAction::Commit,
            Some(""),
            Some(&hash),
            Some(&[]),
        )
        .await
        .unwrap();
    assert_eq!(queued(&rig), 0, "no words and no files: it goes");
    rig.core.sessions.shutdown().await;
}

const THEIRS: &str = r"C:\Users\ADMIN\AppData\Local\Zeron\uploads\2fbd2b3b-image.png";

async fn committed_here(rig: &Rig) -> String {
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    client
        .call(
            zeron_rpc::methods::UPLOAD_CHUNK,
            serde_json::json!({
                "uploadId": "2fbd2b3b-9c1e",
                "seq": 0,
                "data": base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n"),
            }),
        )
        .await
        .unwrap();
    let reply = client
        .call(
            zeron_rpc::methods::UPLOAD_COMMIT,
            serde_json::json!({ "uploadId": "2fbd2b3b-9c1e", "fileName": "image.png" }),
        )
        .await
        .unwrap();
    reply["path"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_row_naming_another_users_path_reaches_the_agent_by_this_devices_copy() {
    let rig = rig();
    running(&rig).await;
    let here = committed_here(&rig).await;
    let id = queue(&rig, "steered with it", vec![THEIRS.into()]);
    assert!(rig.core.doc_host.steer_queued_now(CHAT, &id).await.unwrap());
    wait_for(|| read_for(&rig, "steered with it").is_some(), "the steer").await;
    let (prompt, got) = read_for(&rig, "steered with it").unwrap();
    assert_eq!(got, vec![here.clone()]);
    assert!(
        prompt.contains(&here) && !prompt.contains("ADMIN"),
        "got: {prompt}"
    );
    queue(&rig, "drained with it", vec![THEIRS.into()]);
    rig.ledger.release.notify_one();
    wait_for(|| read_for(&rig, "drained with it").is_some(), "the drain").await;
    let (prompt, got) = read_for(&rig, "drained with it").unwrap();
    assert_eq!(got, vec![here.clone()]);
    assert!(
        prompt.contains(&here) && !prompt.contains("ADMIN"),
        "got: {prompt}"
    );
    rig.core.sessions.shutdown().await;
}

#[tokio::test]
async fn a_path_this_device_cant_place_goes_as_it_was() {
    let rig = rig();
    running(&rig).await;
    let id = queue(&rig, "nothing here", vec![THEIRS.into()]);
    assert!(rig.core.doc_host.steer_queued_now(CHAT, &id).await.unwrap());
    wait_for(|| read_for(&rig, "nothing here").is_some(), "the steer").await;
    assert_eq!(
        read_for(&rig, "nothing here").unwrap().1,
        vec![THEIRS.to_string()]
    );
    rig.core.sessions.shutdown().await;
}
