use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use zeron_doc::{MessagePart, MessageRole, SessionCommandPayload, SessionMessageEntry};
use zeron_engine::delegation::{CommandEnd, CommandOutcome, CommandWait, Timing};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::delegation::wake_notice;
use zeron_proto::{
    AccessMode, AgentEvent, ChatConfig, ChildKind, DelegatedStatus, DelegatedTaskView, DeliveryState, DoneStatus,
    HarnessId, Model, NativeTurnOutcome, ReasoningLevel, RunRequest, SandboxLevel, Session, SessionStatus,
    SteeringMode, UserInputAnswer, UserInputQuestion, WaitingKind, WakeKind, WakeNotice,
};
use zeron_rpc::methods;

#[derive(Default)]
struct Stage {
    gates: Mutex<HashMap<String, watch::Sender<bool>>>,
    prompts: Mutex<Vec<String>>,
    /// The parent's run secret, when the engine hands runs one.
    secret: Mutex<Option<String>>,
}

impl Stage {
    fn gate(&self, name: &str) -> watch::Receiver<bool> {
        self.gates
            .lock()
            .unwrap()
            .entry(name.to_owned())
            .or_insert_with(|| watch::channel(false).0)
            .subscribe()
    }

    fn open(&self, name: &str) {
        drop(self.gate(name));
        self.gates.lock().unwrap()[name].send_replace(true);
    }
}

struct Scripted {
    id: HarnessId,
    persistent: bool,
    stage: Arc<Stage>,
}

fn done(status: DoneStatus, error: Option<String>) -> AgentEvent {
    AgentEvent::Done {
        status,
        result: None,
        error,
        session_id: Some("provider-session".into()),
    }
}

async fn play(
    stage: &Stage,
    prompt: &str,
    tx: &mpsc::Sender<Result<AgentEvent, HarnessError>>,
    controls: &mut RunControls,
) -> bool {
    stage.prompts.lock().unwrap().push(prompt.to_owned());
    let mut reply = format!("ok {}", prompt.chars().take(12).collect::<String>());
    // The gate's name is the first line: Zeron may add a reminder under the person's words.
    if let Some(name) = prompt.strip_prefix("hold ").and_then(|rest| rest.lines().next()) {
        let mut gate = stage.gate(name);
        tokio::select! {
            () = async { drop(gate.wait_for(|open| *open).await) } => {}
            _ = controls.interrupt.cancelled() => {
                let _ = tx.send(Ok(done(DoneStatus::Interrupted, None))).await;
                return false;
            }
        }
        reply = format!("result {name}");
    }
    if prompt.starts_with("ask") || prompt.starts_with("approve") || prompt.starts_with("consent") {
        let question = UserInputQuestion {
            id: "q1".into(),
            header: if prompt.starts_with("approve") { "Approve command".into() } else { "Branch".into() },
            question: "Which branch?".into(),
            options: if prompt.starts_with("approve") {
                vec!["Yes".into(), "No".into()]
            } else {
                vec!["main".into(), "next".into()]
            },
            multi_select: false,
            prefill: None,
            multiline: false,
            note: None,
            kind: prompt.starts_with("consent").then(|| zeron_proto::UserInputKind::Consent {
                scope: zeron_proto::computer::ComputerConsentScope::Call,
                app: None,
                tool: Some("browser".into()),
                params: None,
            }),
            action: None,
            details: Vec::new(),
            allow_note: false,
            quick: false,
            approval: prompt.starts_with("approve"),
        };
        let answers = (controls.request_input)(vec![question]).await.unwrap_or_default();
        reply = format!(
            "answered {}",
            answers.first().and_then(|a| a.labels.first()).cloned().unwrap_or_default()
        );
    }
    if prompt.starts_with("fail") {
        let _ = tx.send(Ok(done(DoneStatus::Errored, Some("boom".into())))).await;
        return false;
    }
    let _ = tx.send(Ok(AgentEvent::TextDelta { text: reply })).await;
    let _ = tx.send(Ok(done(DoneStatus::Completed, None))).await;
    true
}

#[async_trait]
impl Harness for Scripted {
    fn id(&self) -> HarnessId {
        self.id
    }
    fn display_name(&self) -> &str {
        "Scripted"
    }
    fn supports_steering(&self) -> bool {
        self.persistent
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    fn deterministic_turn_end(&self) -> bool {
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
        let (tx, rx) = mpsc::channel(16);
        let (stage, persistent) = (self.stage.clone(), self.persistent);
        if self.id == HarnessId::Mock
            && let Some(secret) = request
                .mcp
                .as_ref()
                .and_then(|server| server.env.get(zeron_rpc::COMPUTER_RUN_SECRET_ENV))
        {
            *stage.secret.lock().unwrap() = Some(secret.clone());
        }
        tokio::spawn(async move {
            if !play(&stage, &request.prompt, &tx, &mut controls).await || !persistent {
                return;
            }
            loop {
                tokio::select! {
                    steer = controls.steering.recv() => {
                        let Some(steer) = steer else { return };
                        let _ = tx
                            .send(Ok(AgentEvent::Steered { assistant_message_id: None, next_assistant_message_id: None }))
                            .await;
                        if !play(&stage, &steer.prompt, &tx, &mut controls).await {
                            return;
                        }
                    }
                    _ = controls.interrupt.cancelled() => {
                        let _ = tx.send(Ok(done(DoneStatus::Interrupted, None))).await;
                        return;
                    }
                }
            }
        });
        Ok(tokio_stream(rx))
    }
}

fn tokio_stream(
    rx: mpsc::Receiver<Result<AgentEvent, HarnessError>>,
) -> BoxStream<'static, Result<AgentEvent, HarnessError>> {
    futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|e| (e, rx)) }).boxed()
}

fn fast() -> Timing {
    Timing {
        coalesce: Duration::from_millis(150),
        question_grace: Duration::from_millis(100),
        tick: Duration::from_millis(100),
        reply_local: Duration::from_secs(2),
        reply_remote: Duration::from_millis(300),
    }
}

struct Rig {
    core: EngineCore,
    stage: Arc<Stage>,
    seen: Arc<Mutex<Vec<Session>>>,
}

fn assemble(dir: &Path, stage: &Arc<Stage>, parent_persistent: bool) -> EngineCore {
    let registry = HarnessRegistry::new();
    for (id, persistent) in [
        (HarnessId::Mock, parent_persistent),
        (HarnessId::Codex, true),
        (HarnessId::Opencode, false),
    ] {
        registry.register(Arc::new(Scripted {
            id,
            persistent,
            stage: stage.clone(),
        }));
    }
    let core = EngineCore::assemble(dir, Arc::new(registry), HarnessId::Mock, None).unwrap();
    core.sessions.delegations().set_timing(fast());
    core
}

fn config(harness: HarnessId) -> ChatConfig {
    ChatConfig {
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
        access: AccessMode::FullAccess,
        plan: false,
        mission: None,
        tandem: None,
    }
}

fn run_request(harness: HarnessId, prompt: &str) -> RunRequest {
    RunRequest {
        prompt: prompt.into(),
        harness: Some(harness),
        model: None,
        reasoning: None,
        model_options: Default::default(),
        cwd: std::env::temp_dir().display().to_string(),
        sandbox: SandboxLevel::WorkspaceWrite,
        auto_approve: false,
        access: AccessMode::FullAccess,
        plan: false,
        code_mode: false,
        zeron_mcp_only: false,
        resume: None,
        attachments: Vec::new(),
        worktree: None,
        branch: None,
        forked_at: None,
        computer_control: false,
        disabled_tools: Vec::new(),
        mcp: None,
        env: Default::default(),
        extra_mcp: Vec::new(),
        system_instructions: None,
        disable_native_subagents: false,
    }
}

impl Rig {
    fn new(dir: &Path, parent_persistent: bool) -> Self {
        let stage = Arc::new(Stage::default());
        let core = assemble(dir, &stage, parent_persistent);
        core.workspace
            .create_chat(
                "parent",
                None,
                Some(&core.device_id),
                Some(config(HarnessId::Mock)),
                Some(std::env::temp_dir().display().to_string()),
            )
            .unwrap();
        Self::watch(core, stage)
    }

    fn watch(core: EngineCore, stage: Arc<Stage>) -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut rows = core.sessions.watch_sessions();
        let log = seen.clone();
        tokio::spawn(async move {
            while rows.changed().await.is_ok() {
                if let Some(row) = rows.borrow_and_update().iter().find(|s| s.chat_id == "parent") {
                    log.lock().unwrap().push(row.clone());
                }
            }
        });
        Self { core, stage, seen }
    }

    fn child(&self, id: &str, harness: HarnessId, device: &str) {
        self.core
            .workspace
            .create_child_chat(
                id,
                None,
                Some(device),
                Some(config(harness)),
                Some(std::env::temp_dir().display().to_string()),
                Some("parent"),
                Some(ChildKind::Subagent),
            )
            .unwrap();
    }

    fn send(&self, chat: &str, harness: HarnessId, prompt: &str) -> String {
        let message_id = uuid::Uuid::new_v4().to_string();
        self.core
            .doc_host
            .queue_command(
                chat,
                SessionCommandPayload::Run {
                    request: run_request(harness, prompt),
                    message_id: message_id.clone(),
                },
            )
            .unwrap();
        message_id
    }

    async fn rpc(&self, method: &str, params: Value) -> Result<Value, String> {
        zeron_rpc::memory_client(self.core.rpc_service())
            .call(method, params)
            .await
            .map_err(|e| e.to_string())
    }

    async fn delegate(&self, child: &str, harness: HarnessId, prompt: &str, wake: &str) -> String {
        let message_id = uuid::Uuid::new_v4().to_string();
        let task = self
            .rpc(
                methods::REGISTER_DELEGATED_TASK,
                json!({ "chatId": "parent", "childChatId": child, "messageId": message_id, "title": child, "completionWake": wake }),
            )
            .await
            .unwrap();
        self.core
            .doc_host
            .queue_command(
                child,
                SessionCommandPayload::Run {
                    request: run_request(harness, prompt),
                    message_id,
                },
            )
            .unwrap();
        task["taskId"].as_str().unwrap().to_owned()
    }

    async fn tasks(&self) -> Vec<DelegatedTaskView> {
        serde_json::from_value(
            self.rpc(methods::LIST_DELEGATED_TASKS, json!({ "chatId": "parent" }))
                .await
                .unwrap(),
        )
        .unwrap()
    }

    fn row(&self) -> Session {
        self.core.sessions.session_status("parent").expect("the parent has a row")
    }

    fn status_of(&self, chat: &str) -> Option<SessionStatus> {
        self.core.sessions.session_status(chat).map(|s| s.status)
    }

    fn entries(&self, chat: &str) -> Vec<SessionMessageEntry> {
        self.core.doc_host.open(chat).unwrap().doc().read_entries().unwrap()
    }

    fn wakes(&self) -> Vec<(WakeNotice, String)> {
        self.entries("parent")
            .iter()
            .filter(|e| e.role == MessageRole::User)
            .filter_map(|e| match &e.parts[0] {
                MessagePart::Text { text, .. } => wake_notice(text).map(|(n, body)| (n, body.to_owned())),
                _ => None,
            })
            .collect()
    }

    async fn parent_working(&self) {
        self.send("parent", HarnessId::Mock, "hold main");
        self.until("the parent works", |r| r.status_of("parent") == Some(SessionStatus::Working)).await;
    }

    async fn parent_parked(&self) {
        self.stage.open("main");
        self.until("the parent waits", |r| {
            let row = r.row();
            row.status == SessionStatus::Idle && row.waiting.is_some()
        })
        .await;
    }

    async fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "never: {what}\nparent: {:?}\ntasks: {:#?}",
                self.core.sessions.session_status("parent"),
                self.core.sessions.delegations().of_parent("parent"),
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn finished(&self) {
        self.until("the parent finishes", |r| {
            let Some(row) = r.core.sessions.session_status("parent") else {
                return false;
            };
            row.status == SessionStatus::Idle && row.waiting.is_none() && row.last_completed_turn.is_some()
        })
        .await;
    }

    fn never_completed(&self) {
        for row in self.seen.lock().unwrap().iter() {
            assert!(row.last_completed_turn.is_none(), "a completion flickered: {row:?}");
            assert!(row.last_turn_outcome.is_none(), "an outcome flickered: {row:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fan_out_parks_the_parent_and_one_wake_brings_every_result() {
    for persistent in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig::new(dir.path(), persistent);
        rig.child("a", HarnessId::Codex, &rig.core.device_id);
        rig.child("b", HarnessId::Opencode, &rig.core.device_id);
        rig.parent_working().await;
        rig.delegate("a", HarnessId::Codex, "hold a", "always").await;
        rig.delegate("b", HarnessId::Opencode, "hold b", "always").await;
        rig.parent_parked().await;
        let row = rig.row();
        let on = &row.waiting.as_ref().unwrap().on;
        assert_eq!(on.len(), 2);
        assert!(on.iter().all(|w| w.kind == WaitingKind::SubagentChat));
        assert_eq!(on[0].child_chat_id.as_deref(), Some("a"));
        assert_eq!(on[0].device_id.as_deref(), Some(rig.core.device_id.as_str()));
        assert_eq!(on[0].harness, Some(HarnessId::Codex));
        rig.until("both run", |r| {
            r.core
                .sessions
                .delegations()
                .of_parent("parent")
                .iter()
                .all(|t| t.status == DelegatedStatus::Running)
        })
        .await;

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(rig.row().waiting.is_some());
        rig.never_completed();
        assert!(rig.wakes().is_empty());

        rig.stage.open("a");
        rig.stage.open("b");
        rig.finished().await;
        let wakes = rig.wakes();
        assert_eq!(wakes.len(), 1, "persistent {persistent}: one wake for both");
        let (notice, body) = &wakes[0];
        assert_eq!(notice.kind, WakeKind::Results);
        assert_eq!(notice.tasks.len(), 2);
        assert_eq!(notice.open, 0);
        assert!(notice.tasks.iter().all(|t| t.status == DelegatedStatus::Completed));
        assert!(body.contains("result a") && body.contains("result b"), "{body}");
        assert!(rig.tasks().await.iter().all(|t| t.task.delivery_state == DeliveryState::Acknowledged));
        let seen = rig.seen.lock().unwrap().clone();
        let woke = seen.iter().rposition(|r| r.status == SessionStatus::Working).unwrap();
        for row in &seen[..woke] {
            assert!(row.last_completed_turn.is_none(), "{row:?}");
        }
        assert!(
            rig.core.workspace.chat("parent").unwrap().unwrap().last_message_preview.is_none_or(|p| !p.contains("delegated")),
            "a wake is no preview"
        );
        rig.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_result_wakes_the_parent_and_only_the_last_one_finishes_it() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.child("b", HarnessId::Opencode, &rig.core.device_id);
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Codex, "fail now", "always").await;
    rig.delegate("b", HarnessId::Opencode, "hold b", "always").await;
    rig.parent_parked().await;
    rig.until("the failure is told", |r| r.wakes().len() == 1).await;
    let (notice, body) = rig.wakes().remove(0);
    assert_eq!(notice.tasks[0].status, DelegatedStatus::Failed);
    assert_eq!(notice.open, 1);
    assert!(body.contains("Still running: b"), "{body}");
    rig.until("it waits again", |r| {
        let row = r.row();
        row.status == SessionStatus::Idle && row.waiting.as_ref().is_some_and(|w| w.on.len() == 1)
    })
    .await;
    rig.never_completed();
    rig.send("parent", HarnessId::Mock, "how is it going");
    rig.until("their message is answered", |r| {
        r.stage.prompts.lock().unwrap().iter().any(|p| p == "how is it going")
            && r.status_of("parent") == Some(SessionStatus::Idle)
    })
    .await;
    assert!(rig.row().waiting.is_some());
    rig.never_completed();
    rig.stage.open("b");
    rig.finished().await;
    assert_eq!(rig.wakes().len(), 2);
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settled_only_waits_for_its_whole_cohort() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    for child in ["a", "b"] {
        rig.child(child, HarnessId::Opencode, &rig.core.device_id);
    }
    rig.parent_working().await;
    for child in ["a", "b"] {
        rig.delegate(child, HarnessId::Opencode, &format!("hold {child}"), "settledOnly").await;
    }
    rig.parent_parked().await;
    rig.stage.open("a");
    rig.until("a is in", |r| {
        r.row().waiting.as_ref().is_some_and(|w| w.on.len() == 1)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rig.wakes().is_empty());
    rig.stage.open("b");
    rig.finished().await;
    assert_eq!(rig.wakes().len(), 1);
    assert_eq!(rig.wakes()[0].0.tasks.len(), 2);
    rig.core.shutdown().await;
}

/// A Stop on a waiting parent stops what it delegated, and nothing of it
/// comes back: the parent reads stopped, never finished.
/// The agent's own tool, end to end: \`create_chat\` starts a subagent child
/// whose result wakes its parent once, through the delegation supervisor and
/// no other way, and Stop subagents ends the next child it starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_chat_wakes_its_parent_once_and_stop_subagents_ends_its_working_child() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let tools =
        zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(rig.core.rpc_service()), "parent")
            .with_delegation(zeron_mcp::Delegation::Parent);
    rig.parent_working().await;
    let started = tools
        .call(
            "create_chat",
            &json!({ "prompt": "hold a", "harness": "codex", "title": "Audit" }),
        )
        .await
        .unwrap();
    let child = started["chatId"].as_str().unwrap().to_owned();
    let chat = rig.core.workspace.chat(&child).unwrap().unwrap();
    assert_eq!(chat.child_kind, Some(ChildKind::Subagent));
    assert_eq!(chat.created_by_chat_id.as_deref(), Some("parent"));
    let tasks = rig.tasks().await;
    assert_eq!(tasks.len(), 1);
    assert_eq!(json!(tasks[0].task.task_id), started["taskId"]);
    assert_eq!(tasks[0].task.child_chat_id, child);
    rig.until("the child works", |r| {
        r.status_of(&child) == Some(SessionStatus::Working)
    })
    .await;
    rig.parent_parked().await;
    rig.stage.open("a");
    rig.finished().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let wakes = rig.wakes();
    assert_eq!(wakes.len(), 1, "one wake");
    assert!(wakes[0].1.contains("result a"), "{}", wakes[0].1);
    let asked = rig
        .entries("parent")
        .iter()
        .filter(|e| e.role == MessageRole::User)
        .count();
    assert_eq!(asked, 2, "its own message and the one wake, nothing else");
    let status = tools.call("task_status", &json!({})).await.unwrap();
    assert_eq!(status["tasks"][0]["status"], "completed");
    assert_eq!(status["tasks"][0]["workState"], "result_available");

    rig.send("parent", HarnessId::Mock, "hold again");
    rig.until("the parent works again", |r| {
        r.status_of("parent") == Some(SessionStatus::Working)
    })
    .await;
    let second = tools
        .call(
            "create_chat",
            &json!({ "prompt": "hold b", "harness": "codex" }),
        )
        .await
        .unwrap();
    let second_child = second["chatId"].as_str().unwrap().to_owned();
    let studio: zeron_proto::Device = serde_json::from_value(
        json!({ "id": "other-device", "name": "Studio", "platform": "macos", "lastSeenAt": null }),
    )
    .unwrap();
    rig.core.workspace.upsert_device_row(&studio);
    while !tools.call("list_devices", &json!({})).await.unwrap().to_string().contains("Studio") {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let far = tools
        .call(
            "create_chat",
            &json!({ "prompt": "hold far", "harness": "codex", "device": "Studio" }),
        )
        .await
        .unwrap();
    let far_child = far["chatId"].as_str().unwrap().to_owned();
    let row = rig.core.workspace.chat(&far_child).unwrap().unwrap();
    assert_eq!(
        (
            row.device_id.as_str(),
            row.child_kind,
            row.created_by_chat_id.as_deref()
        ),
        ("other-device", Some(ChildKind::Subagent), Some("parent"))
    );
    let far_task = rig
        .tasks()
        .await
        .into_iter()
        .find(|t| t.task.child_chat_id == far_child)
        .unwrap();
    assert_eq!(json!(far_task.task.task_id), far["taskId"]);
    assert_eq!(far_task.task.target_device_id, "other-device");
    let commands = || {
        rig.core
            .doc_host
            .open(&far_child)
            .unwrap()
            .doc()
            .read_commands()
            .unwrap()
    };
    assert!(commands().iter().any(|c| matches!(
        &c.payload,
        SessionCommandPayload::Run { message_id, request } if *message_id == far_task.task.message_id && request.prompt == "hold far"
    )));
    let followed = tools
        .call(
            "send_message_to_thread",
            &json!({ "threadId": far_child, "text": "and the tests" }),
        )
        .await
        .unwrap();
    assert!(commands().iter().any(|c| matches!(
        &c.payload,
        SessionCommandPayload::Run { message_id, request } if json!(message_id) == followed["messageId"] && request.prompt.ends_with("and the tests")
    )));
    let far_tasks = rig.tasks().await;
    assert_eq!(
        far_tasks.iter().filter(|t| t.task.child_chat_id == far_child).count(),
        2,
        "the follow-up is a task of its own"
    );
    tools
        .call("read_thread", &json!({ "threadId": far_child }))
        .await
        .unwrap();
    rig.until("the second child works", |r| {
        r.status_of(&second_child) == Some(SessionStatus::Working)
    })
    .await;
    rig.rpc(
        methods::STOP_WAITING,
        json!({ "chatId": "parent", "delegated": true }),
    )
    .await
    .unwrap();
    rig.until("the second child is stopped", |r| {
        r.status_of(&second_child) == Some(SessionStatus::Idle)
    })
    .await;
    assert!(
        commands()
            .iter()
            .any(|c| matches!(c.payload, SessionCommandPayload::Interrupt { .. })),
        "the other device's child is asked to stop through its chat"
    );
    rig.stage.open("b");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rig.wakes().len(), 1, "a stopped child wakes nobody");
    let task = rig
        .tasks()
        .await
        .into_iter()
        .find(|t| t.task.child_chat_id == second_child)
        .unwrap();
    assert_eq!(task.task.status, DelegatedStatus::Cancelled);
    assert_eq!(task.task.delivery_state, DeliveryState::Disposed);
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parents_stop_ends_only_its_turn_and_its_children_still_wake_it() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.child("early", HarnessId::Codex, &rig.core.device_id);
    rig.child("far", HarnessId::Codex, "other-device");
    let stop = |rig: &Rig| {
        rig.core
            .doc_host
            .queue_command("parent", SessionCommandPayload::Interrupt { teardown: false })
            .unwrap()
    };
    let settled = |rig: &Rig, child: &str| {
        rig.core
            .sessions
            .delegations()
            .of_parent("parent")
            .iter()
            .any(|t| t.child_chat_id == child && t.status.is_settled())
    };
    let far_stops = |rig: &Rig| {
        let far = rig.core.doc_host.open("far").unwrap();
        let commands = far.doc().read_commands().unwrap();
        commands
            .into_iter()
            .filter(|c| matches!(c.payload, SessionCommandPayload::Interrupt { teardown: true }))
            .count()
    };
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Codex, "hold a", "always").await;
    rig.delegate("far", HarnessId::Codex, "hold far", "always").await;
    rig.delegate("early", HarnessId::Codex, "quick", "always").await;
    rig.until("a works", |r| r.status_of("a") == Some(SessionStatus::Working)).await;
    rig.until("early is back", |r| settled(r, "early")).await;
    stop(&rig);
    rig.until("the parent's turn stops", |r| r.status_of("parent") == Some(SessionStatus::Idle)).await;
    // A second press finds no turn to stop.
    stop(&rig);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rig.status_of("a"), Some(SessionStatus::Working));
    assert_eq!(far_stops(&rig), 0);
    assert_eq!(rig.row().waiting.map(|w| w.on.len()), Some(2), "a and far");
    assert!(rig.wakes().is_empty(), "what was back by the Stop doesn't undo it");

    rig.stage.open("a");
    rig.until("a's result wakes the parent", |r| r.wakes().len() == 1).await;
    let (notice, body) = rig.wakes().remove(0);
    let mut told: Vec<&str> = notice.tasks.iter().map(|t| t.chat_id.as_str()).collect();
    told.sort_unstable();
    assert_eq!(told, ["a", "early"]);
    assert!(notice.tasks.iter().all(|t| t.status == DelegatedStatus::Completed));
    assert!(body.contains("result a"), "{body}");

    rig.until("the parent waits on far", |r| {
        let row = r.row();
        row.status == SessionStatus::Idle && row.waiting.is_some()
    })
    .await;
    rig.rpc(methods::STOP_WAITING, json!({ "chatId": "parent", "delegated": true })).await.unwrap();
    rig.until("nothing is waited on", |r| r.row().waiting.is_none()).await;
    assert_eq!(far_stops(&rig), 1, "Stop subagents reaches the other device");
    let far = rig.tasks().await.into_iter().find(|t| t.task.child_chat_id == "far").unwrap();
    assert_eq!(far.task.status, DelegatedStatus::Cancelled);
    assert_eq!(far.task.delivery_state, DeliveryState::Disposed);

    // With nothing left running, the stopped parent reads stopped, and the
    // result it wasn't told goes after the person's next turn.
    let more = rig.send("parent", HarnessId::Mock, "hold more");
    // (Working alone may still be the turn a's result started, which Stop subagents ended.)
    rig.until("the parent works again", |r| {
        r.status_of("parent") == Some(SessionStatus::Working)
            && r.entries("parent").iter().rev().find(|e| e.role == MessageRole::User).is_some_and(|e| e.id == more)
    })
    .await;
    rig.delegate("early", HarnessId::Codex, "quick", "always").await;
    rig.until("early is back again", |r| {
        r.core.sessions.delegations().of_parent("parent").last().is_some_and(|t| t.status.is_settled())
    })
    .await;
    stop(&rig);
    rig.until("the parent reads stopped", |r| {
        let row = r.row();
        row.waiting.is_none() && row.last_turn_outcome.map(|o| o.status) == Some(DoneStatus::Interrupted)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rig.wakes().len(), 1);
    rig.send("parent", HarnessId::Mock, "go on");
    rig.until("the result follows that turn", |r| r.wakes().len() == 2).await;
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn archiving_the_parent_stops_its_children() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Codex, "hold a", "always").await;
    rig.until("a works", |r| r.status_of("a") == Some(SessionStatus::Working)).await;
    rig.parent_parked().await;
    rig.core.workspace.set_chat_archived("parent", true).unwrap();
    rig.until("a is stopped", |r| r.status_of("a") == Some(SessionStatus::Idle)).await;
    rig.until("nothing is waited on", |r| r.row().waiting.is_none()).await;
    assert!(rig.wakes().is_empty());
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_watched_thread_on_another_device_that_asks_wakes_its_watcher_here_once() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), false);
    rig.core
        .workspace
        .create_chat("far", None, Some("other-device"), Some(config(HarnessId::Codex)), None)
        .unwrap();
    rig.rpc(methods::SET_THREAD_WATCHES, json!({ "chatId": "parent", "add": ["far"] }))
        .await
        .unwrap();
    let woken = |rig: &Rig| {
        let doc = rig.core.doc_host.open("parent").unwrap();
        let queued = doc.doc().read_queue().unwrap().into_iter().map(|q| q.text);
        let said = rig.entries("parent").into_iter().filter_map(|e| match e.parts.first() {
            Some(MessagePart::Text { text, .. }) => Some(text.clone()),
            _ => None,
        });
        queued.chain(said).filter(|t| t.contains("Watched thread far (")).count()
    };
    // Its row says it waits before its question reaches this device's copy.
    rig.core.workspace.record_session(&remote_row("far", None, SessionStatus::AwaitingInput));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(woken(&rig), 0);
    rig.core
        .doc_host
        .open("far")
        .unwrap()
        .doc()
        .push_message(&SessionMessageEntry {
            id: "a-ask".into(),
            role: MessageRole::Assistant,
            parts: vec![MessagePart::Input {
                id: "ask".into(),
                request_id: "req-far".into(),
                questions: vec![serde_json::from_value::<UserInputQuestion>(json!({
                    "id": "q-plan", "header": "Plan", "question": "Which plan?", "options": ["A", "B"]
                }))
                .unwrap()],
                resolved: false,
                answers: None,
                asked_at_ms: None,
                answered_at_ms: None,
            }],
            created_at: 1,
            device_id: "other-device".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
    rig.until("the watcher here is woken", |r| woken(r) == 1).await;
    rig.core.workspace.record_session(&remote_row("far", None, SessionStatus::AwaitingInput));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(woken(&rig), 1, "one wake per question");
    rig.until("the wake reaches the agent", |r| {
        r.stage.prompts.lock().unwrap().iter().any(|p| p.starts_with("Watched thread far ("))
    })
    .await;
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn access_raised_from_another_device_reaches_the_running_turn_here() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), false);
    let supervised = ChatConfig { access: AccessMode::Supervised, ..config(HarnessId::Codex) };
    rig.core
        .workspace
        .create_chat("a", None, Some(&rig.core.device_id), Some(supervised.clone()), None)
        .unwrap();
    rig.core
        .doc_host
        .queue_command(
            "a",
            SessionCommandPayload::Run {
                request: RunRequest { access: AccessMode::Supervised, ..run_request(HarnessId::Codex, "hold a") },
                message_id: "m-a".into(),
            },
        )
        .unwrap();
    rig.until("a works", |r| r.status_of("a") == Some(SessionStatus::Working)).await;
    let access = |r: &Rig| r.core.sessions.last_request("a").map(|request| request.access);
    assert_eq!(access(&rig), Some(AccessMode::Supervised));
    // The registry row changes as a sync from the other device would change it.
    rig.core
        .workspace
        .set_chat_config("a", &ChatConfig { access: AccessMode::FullAccess, ..supervised })
        .unwrap();
    rig.until("the running turn has full access", |r| access(r) == Some(AccessMode::FullAccess)).await;
    rig.stage.open("a");
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_taken_over_goes_on_for_the_person_and_one_handed_back_reports_once() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let tools =
        zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(rig.core.rpc_service()), "parent")
            .with_delegation(zeron_mcp::Delegation::Parent);
    rig.parent_working().await;
    let started = tools
        .call("create_chat", &json!({ "prompt": "hold a", "harness": "codex", "title": "Audit" }))
        .await
        .unwrap();
    let child = started["chatId"].as_str().unwrap().to_owned();
    rig.until("the child works", |r| r.status_of(&child) == Some(SessionStatus::Working)).await;
    rig.parent_parked().await;
    let change = |change: &str| {
        rig.rpc(methods::MUTATE, json!({ "op": "changeThread", "chatId": child, "change": change }))
    };
    let chat = |r: &Rig| r.core.workspace.chat(&child).unwrap().unwrap();
    change("takeOver").await.unwrap();
    change("takeOver").await.expect_err("it is the person's already");
    rig.finished().await;
    let wakes = rig.wakes();
    assert_eq!(wakes.len(), 1);
    assert!(wakes[0].1.contains("The person took this thread over"), "{}", wakes[0].1);
    assert_eq!(rig.status_of(&child), Some(SessionStatus::Working), "its turn goes on");
    rig.stage.open("a");
    rig.until("the child ends", |r| r.status_of(&child) == Some(SessionStatus::Idle)).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rig.wakes().len(), 1, "what it says is the person's now");
    assert!(!chat(&rig).archived);
    assert!(tools.call("cancel_task", &json!({ "task": child })).await.is_err(), "it is no task of the lead's");
    assert!(tools.call("resume_task", &json!({ "task": child })).await.is_err(), "nor one to run again");
    let nudge = json!({ "threadId": child, "text": "go on" });
    assert!(tools.call("send_message_to_thread", &nudge).await.unwrap_err().contains("isn't your child chat"));

    change("handOver").await.unwrap();
    rig.until("its last reply reaches the lead", |r| r.wakes().len() == 2).await;
    let (_, body) = rig.wakes().remove(1);
    assert!(body.contains("result a") && body.contains("the person handed you this thread"), "{body}");
    rig.until("read, it is put away as any other", |r| chat(r).archived).await;
    let here = rig.core.device_id.clone();
    rig.core.workspace.create_chat("peer", None, Some(&here), Some(config(HarnessId::Mock)), None).unwrap();
    rig.core.doc_host.set_thread_watches_for("parent", &["peer".into()], &[]).unwrap();
    rig.core.workspace.set_chat_watching("parent", &[]).unwrap();
    rig.core.shutdown().await;
    let stage = rig.stage.clone();
    drop(rig);
    let rig = Rig::watch(assemble(dir.path(), &stage, true), stage);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(rig.wakes().len(), 2, "a restart hands it over no second time");
    let watching = rig.core.workspace.chat("parent").unwrap().unwrap().watching;
    assert_eq!(watching, ["peer"], "what it watches is on its row again");
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_handed_over_on_another_device_wakes_its_lead_here() {
    use zeron_proto::threads::ThreadChange;
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let mut far = rig.core.workspace.open_thread("parent", "far").unwrap();
    far.device_id = "other-device".into();
    far.last_message_at = Some(chrono::Utc::now());
    rig.core.workspace.import_chat_row(&far).unwrap();
    assert!(rig.core.workspace.change_thread("far", ThreadChange::HandOver).unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut handed = rig.core.workspace.chat("far").unwrap().unwrap();
    assert!(handed.awaits_its_lead(), "its own device takes note of it, not this one");

    handed.delegation = Some(
        serde_json::from_value(json!({
            "delegatedByChatId": "parent", "depth": 1, "anchor": "asked", "wake": "always", "status": "running",
            "startedAt": chrono::Utc::now(), "autoArchive": true, "handed": true,
        }))
        .unwrap(),
    );
    rig.core.workspace.record_session(&remote_row("far", None, SessionStatus::Working));
    rig.core.workspace.import_chat_row(&handed).unwrap();
    rig.until("the lead waits for it", |r| r.core.sessions.delegations().of_parent("parent").len() == 1).await;
    rig.core.workspace.record_session(&remote_row("far", Some("turn-1"), SessionStatus::Idle));
    handed.delegation.as_mut().unwrap().status = zeron_proto::DelegationStatus::Completed;
    rig.core.workspace.import_chat_row(&handed).unwrap();
    rig.until("it is told of the end", |r| r.wakes().len() == 1).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!((rig.wakes().len(), rig.core.sessions.delegations().of_parent("parent").len()), (1, 1));
    rig.core.shutdown().await;
}

fn remote_row(chat: &str, completed: Option<&str>, status: SessionStatus) -> Session {
    let now = chrono::Utc::now();
    Session {
        last_turn_outcome: completed.map(|_| NativeTurnOutcome {
            status: DoneStatus::Completed,
            finished_at: now,
            resumes: false,
        }),
        terminal_activity: None,
        last_completed_turn: completed.map(str::to_owned),
        chat_id: chat.into(),
        device_id: "other-device".into(),
        status,
        started_at: None,
        updated_at: now,
        running_subagents: 0,
        running_subagent_models: Vec::new(),
        held_by_subagents: false,
        compacting: false,
        compact_plan: None,
        compact_hold: None,
        background_tasks: Vec::new(),
        waiting: None,
        blocked_on_wait: false,
        goal: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_on_another_device_survives_a_restart_and_a_quiet_spell() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), false);
    rig.child("far", HarnessId::Codex, "other-device");
    rig.parent_working().await;
    rig.delegate("far", HarnessId::Codex, "hold far", "always").await;
    rig.core.workspace.record_session(&remote_row("far", None, SessionStatus::Working));
    rig.parent_parked().await;
    rig.until("it runs over there", |r| {
        r.core.sessions.delegations().of_parent("parent")[0].status == DelegatedStatus::Running
    })
    .await;
    let stage = rig.stage.clone();
    rig.core.shutdown().await;
    drop(rig);

    let rig = Rig::watch(assemble(dir.path(), &stage, false), stage);
    rig.until("it waits again after the restart", |r| {
        r.core
            .sessions
            .session_status("parent")
            .and_then(|s| s.waiting)
            .is_some_and(|w| w.on.len() == 1 && w.on[0].child_chat_id.as_deref() == Some("far"))
    })
    .await;
    let mut quiet = remote_row("far", None, SessionStatus::Working);
    quiet.updated_at -= chrono::Duration::hours(6);
    rig.core.workspace.record_session(&quiet);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let task = rig.tasks().await.remove(0);
    assert_eq!(task.task.status, DelegatedStatus::Running);
    assert!(task.unreachable, "said to be out of reach, not failed");
    assert!(rig.wakes().is_empty());

    rig.core.workspace.record_session(&remote_row("far", Some("turn-1"), SessionStatus::Idle));
    rig.finished().await;
    let (notice, body) = rig.wakes().remove(0);
    assert_eq!(notice.tasks[0].device_id, "other-device");
    assert_eq!(notice.tasks[0].status, DelegatedStatus::Completed);
    // (Its transcript never reached this device: said so, not made up.)
    assert!(body.contains("read_thread"), "{body}");
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_lost_to_a_restart_is_sent_again() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), false);
    rig.child("far", HarnessId::Codex, "other-device");
    rig.parent_working().await;
    rig.delegate("far", HarnessId::Codex, "hold far", "always").await;
    rig.parent_parked().await;
    let stage = rig.stage.clone();
    let mut task = json!(rig.tasks().await.remove(0).task);
    rig.core.shutdown().await;
    // As a build from before tasks stood on their chats left it: all in the file, nothing on the row.
    rig.core.workspace.delete_chat("far").unwrap();
    rig.child("far", HarnessId::Codex, "other-device");
    rig.core.workspace.shutdown();
    drop(rig);
    task["status"] = json!("completed");
    task["result"] = json!("the parser is fixed");
    task["deliveryState"] = json!("delivered");
    task["deliveryMessageId"] = json!("delegated-lost");
    let store = find(dir.path(), "delegated-tasks.json");
    std::fs::write(&store, serde_json::to_vec(&json!({ "tasks": [task] })).unwrap()).unwrap();

    let rig = Rig::watch(assemble(dir.path(), &stage, false), stage);
    rig.finished().await;
    assert_eq!(rig.wakes().len(), 1);
    assert!(rig.wakes()[0].1.contains("the parser is fixed"));
    let order = rig.core.workspace.chat("far").unwrap().unwrap().order.expect("it moved to its chat's row");
    assert_eq!((json!(order.id), order.delivery), (task["taskId"].clone(), DeliveryState::Acknowledged));
    let left: Value = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    assert_eq!(left["tasks"], json!([]));
    rig.core.shutdown().await;
    rig.core.workspace.shutdown();
    let stage = rig.stage.clone();
    drop(rig);

    let rig = Rig::watch(assemble(dir.path(), &stage, false), stage);
    assert_eq!(rig.tasks().await[0].task.result.as_deref(), Some("the parser is fixed"));
    rig.core.shutdown().await;
}

fn find(dir: &Path, name: &str) -> std::path::PathBuf {
    let mut left = vec![dir.to_path_buf()];
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(&at).unwrap().flatten() {
            if entry.path().is_dir() {
                left.push(entry.path());
            } else if entry.file_name() == name {
                return entry.path();
            }
        }
    }
    panic!("no {name}");
}

async fn answer(rig: &Rig, child: &str, label: &str) {
    let request_id = rig
        .entries(child)
        .iter()
        .flat_map(|e| e.parts.clone())
        .find_map(|p| match p {
            MessagePart::Input { request_id, resolved: false, .. } => Some(request_id),
            _ => None,
        })
        .unwrap();
    rig.core
        .doc_host
        .queue_command(
            child,
            SessionCommandPayload::RespondInput {
                request_id,
                answers: vec![UserInputAnswer {
                    question_id: "q1".into(),
                    labels: vec![label.into()],
                    note: None,
                }],
            },
        )
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_childs_question_wakes_the_parent() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Opencode, &rig.core.device_id);
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Opencode, "ask", "always").await;
    rig.parent_parked().await;
    rig.until("the parent is asked", |r| r.wakes().len() == 1).await;
    let (notice, body) = rig.wakes().remove(0);
    assert_eq!(notice.kind, WakeKind::Question);
    assert_eq!(notice.tasks[0].chat_id, "a");
    assert!(body.contains("Which branch?") && body.contains("main | next") && body.contains("request="), "{body}");
    rig.until("it waits on", |r| {
        let row = r.row();
        row.status == SessionStatus::Idle && row.waiting.is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(rig.wakes().len(), 1);
    answer(&rig, "a", "next").await;
    rig.finished().await;
    assert_eq!(rig.wakes().len(), 2);
    assert!(rig.wakes()[1].1.contains("answered next"));
    rig.core.shutdown().await;
}

/// A question the person answers before the parent is asked never reaches
/// it; an approval or a browser consent card never does at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_answered_first_and_every_approval_stay_the_persons() {
    for (prompt, label, grace) in [
        ("ask", "main", Duration::from_secs(600)),
        ("approve", "Yes", Duration::from_millis(50)),
        ("consent", "Allow", Duration::from_millis(50)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig::new(dir.path(), true);
        rig.core.sessions.delegations().set_timing(Timing { question_grace: grace, ..fast() });
        rig.child("a", HarnessId::Opencode, &rig.core.device_id);
        rig.core
            .workspace
            .create_chat("watcher", None, Some(&rig.core.device_id), Some(config(HarnessId::Mock)), None)
            .unwrap();
        rig.rpc(methods::SET_THREAD_WATCHES, json!({ "chatId": "watcher", "add": ["a"] })).await.unwrap();
        rig.parent_working().await;
        rig.delegate("a", HarnessId::Opencode, prompt, "always").await;
        rig.parent_parked().await;
        rig.until("the child asks", |r| {
            r.core.sessions.delegations().of_parent("parent")[0].status == DelegatedStatus::AwaitingInput
        })
        .await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(rig.wakes().is_empty(), "{prompt}");
        let watcher_woken =
            rig.core.doc_host.open("watcher").unwrap().doc().read_queue().unwrap().len() + rig.entries("watcher").len() > 0;
        assert_eq!(watcher_woken, prompt != "consent", "{prompt}: a watcher of the child");
        answer(&rig, "a", label).await;
        rig.finished().await;
        let wakes = rig.wakes();
        assert_eq!(wakes.len(), 1, "{prompt}: the result alone");
        assert_eq!(wakes[0].0.kind, WakeKind::Results);
        assert!(rig.tasks().await[0].task.input.is_none());
        rig.core.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acknowledged_and_cancelled_tasks_release_the_parent_without_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), false);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.child("b", HarnessId::Codex, &rig.core.device_id);
    rig.parent_working().await;
    let a = rig.delegate("a", HarnessId::Codex, "hold a", "always").await;
    let b = rig.delegate("b", HarnessId::Codex, "hold b", "always").await;
    rig.until("b works", |r| r.status_of("b") == Some(SessionStatus::Working)).await;
    rig.parent_parked().await;
    let update = |task: &str, action: &str| {
        json!({ "chatId": "parent", "taskId": task, "action": action, "status": "completed" })
    };
    rig.rpc(methods::UPDATE_DELEGATED_TASK, update(&a, "acknowledge")).await.unwrap();
    rig.never_completed();
    let cancelled = rig.rpc(methods::UPDATE_DELEGATED_TASK, update(&b, "cancel")).await.unwrap();
    assert_eq!(cancelled["ok"], true);
    rig.until("b is stopped", |r| r.status_of("b") == Some(SessionStatus::Idle)).await;
    rig.finished().await;
    assert!(rig.wakes().is_empty());
    assert_eq!(rig.row().last_turn_outcome.map(|o| o.status), Some(DoneStatus::Completed));
    let other = rig
        .rpc(methods::UPDATE_DELEGATED_TASK, json!({ "chatId": "a", "taskId": b, "action": "cancel" }))
        .await
        .unwrap();
    assert_eq!(other["ok"], false);
    rig.rpc(
        methods::REGISTER_DELEGATED_TASK,
        json!({ "chatId": "a", "childChatId": "b", "messageId": "m" }),
    )
    .await
    .unwrap_err();
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follow_up_is_a_task_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Codex, "first", "always").await;
    rig.parent_parked().await;
    rig.finished().await;
    let first_end = rig.row().last_completed_turn;
    rig.delegate("a", HarnessId::Codex, "hold second", "always").await;
    rig.until("it waits on the follow-up", |r| r.row().waiting.is_some()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(rig.wakes().len(), 1);
    rig.stage.open("second");
    rig.until("the follow-up's result finishes it", |r| {
        let row = r.row();
        row.waiting.is_none() && row.last_completed_turn != first_end
    })
    .await;
    assert_eq!(rig.wakes().len(), 2);
    assert!(rig.wakes()[1].1.contains("result second"));
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_childs_command_is_not_the_person_writing_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let tools = zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(rig.core.rpc_service()), "parent")
        .with_delegation(zeron_mcp::Delegation::Parent);
    rig.parent_working().await;
    let started = tools
        .call("create_chat", &json!({ "prompt": "hold a", "harness": "codex", "title": "Audit" }))
        .await
        .unwrap();
    let child = started["chatId"].as_str().unwrap().to_owned();
    rig.until("the child works", |r| r.status_of(&child) == Some(SessionStatus::Working)).await;
    let waits = rig.core.sessions.delegations();
    waits.wait_on_command(CommandWait {
        chat_id: child.clone(),
        id: "cmd-1".into(),
        device: None,
        device_name: None,
        command: "cargo test".into(),
        started_at: chrono::Utc::now(),
        end: None,
        message_id: None,
    });
    rig.stage.open("a");
    rig.until("the child waits on its command", |r| r.status_of(&child) == Some(SessionStatus::Idle)).await;
    waits.end_command("cmd-1", CommandEnd::new(CommandOutcome::Exited { code: Some(0) }, None, Some("ok")));
    rig.until("the child hears of its command", |r| {
        r.entries(&child).iter().filter(|e| e.role == MessageRole::User).count() == 2
    })
    .await;
    rig.parent_parked().await;
    rig.finished().await;
    let told: Vec<String> = rig
        .entries("parent")
        .iter()
        .filter(|e| e.role == MessageRole::User)
        .filter_map(|e| match &e.parts[0] {
            MessagePart::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(!told.iter().any(|text| text.contains("The person wrote")), "{told:#?}");
    rig.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_the_engines_stop_cut_off_goes_on_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.child("a", HarnessId::Codex, &rig.core.device_id);
    rig.parent_working().await;
    rig.delegate("a", HarnessId::Codex, "hold a", "always").await;
    rig.until("a works", |r| r.status_of("a") == Some(SessionStatus::Working)).await;
    rig.parent_parked().await;
    let stage = rig.stage.clone();
    rig.core.shutdown().await;
    assert!(rig.wakes().is_empty());
    drop(rig);

    let rig = Rig::watch(assemble(dir.path(), &stage, true), stage);
    rig.until("a is picked back up", |r| r.status_of("a") == Some(SessionStatus::Working)).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(rig.wakes().is_empty(), "{:?}", rig.wakes());
    rig.until("its parent waits on", |r| {
        r.core.sessions.session_status("parent").is_some_and(|s| s.waiting.is_some())
    })
    .await;
    rig.stage.open("a");
    rig.finished().await;
    assert_eq!(rig.wakes().len(), 1);
    assert_eq!(rig.wakes()[0].0.tasks[0].status, DelegatedStatus::Completed);
    rig.core.shutdown().await;
}


fn tandem_dividers(rig: &Rig) -> Vec<zeron_proto::tandem::TandemRecord> {
    rig.entries("parent")
        .iter()
        .filter(|e| e.role == MessageRole::System)
        .flat_map(|e| e.parts.iter())
        .filter_map(|part| match part {
            MessagePart::Tandem { record, .. } => Some(record.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tandem_executor_on_another_agent_keeps_one_chat_and_wakes_the_planner_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let mut pair = config(HarnessId::Mock);
    pair.tandem = Some(zeron_proto::ChatTandem {
        harness: HarnessId::Codex,
        model: None,
        reasoning: None,
        device: None,
    });
    rig.core.workspace.set_chat_config("parent", &pair).unwrap();
    // As the chat's own tool server does: a later plan is a message from this chat, which only its run may send.
    rig.core.sessions.set_ipc_port(1);
    rig.parent_working().await;
    rig.until("the planner's run carries a secret", |r| r.stage.secret.lock().unwrap().is_some())
        .await;
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let secret = rig.stage.secret.lock().unwrap().clone().unwrap();
    client
        .call(methods::BIND_RUN, json!({ "chatId": "parent", "runSecret": secret }))
        .await
        .unwrap();
    let tools = zeron_mcp::ThreadTools::new(client, "parent").with_delegation(zeron_mcp::Delegation::Parent);
    let executors = |rig: &Rig| -> Vec<zeron_proto::Chat> {
        rig.core
            .workspace
            .read_chats()
            .unwrap()
            .into_iter()
            .filter(|chat| chat.delegation.as_ref().is_some_and(|d| d.tandem))
            .collect()
    };

    let first = tools
        .call("tandem_handoff", &json!({ "plan": "rename the parser", "replanIf": "a test fails" }))
        .await
        .unwrap();
    let child = first["chat"].as_str().expect("the executor's chat").to_owned();
    let chat = rig.core.workspace.chat(&child).unwrap().unwrap();
    assert_eq!(chat.config.as_ref().map(|c| c.harness), Some(HarnessId::Codex));
    assert!(chat.tandem().is_none(), "the executor plans for nobody");
    rig.stage.open("main");
    rig.until("the planner is woken with the report", |r| r.wakes().len() == 1).await;
    rig.finished().await;

    rig.send("parent", HarnessId::Mock, "hold again");
    rig.until("the planner works again", |r| r.status_of("parent") == Some(SessionStatus::Working))
        .await;
    let second = tools
        .call("tandem_handoff", &json!({ "plan": "now the lexer" }))
        .await
        .unwrap();
    assert_eq!(second["chat"], json!(child), "the second plan goes to the same chat");
    rig.stage.open("again");
    rig.until("the planner is woken a second time", |r| r.wakes().len() == 2).await;
    rig.finished().await;

    assert_eq!(executors(&rig).len(), 1, "one executor chat for both plans");
    let plans: Vec<String> = rig
        .entries(&child)
        .iter()
        .filter(|e| e.role == MessageRole::User)
        .filter_map(|e| match &e.parts[0] {
            MessagePart::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(plans.len(), 2, "{plans:?}");
    assert!(plans[0].contains("rename the parser") && plans[0].contains("Hand back if: a test fails"), "{}", plans[0]);
    assert!(plans[1].contains("now the lexer"), "{}", plans[1]);

    use zeron_proto::tandem::TandemLeg;
    let dividers = tandem_dividers(&rig);
    let legs: Vec<TandemLeg> = dividers.iter().map(|d| d.leg).collect();
    assert_eq!(
        legs,
        [TandemLeg::Executor, TandemLeg::Planner, TandemLeg::Executor, TandemLeg::Planner],
        "{dividers:#?}"
    );
    assert!(dividers.iter().all(|d| d.chat.as_deref() == Some(child.as_str())));
    assert_eq!(dividers[0].text.as_deref(), Some("rename the parser"));
    assert_eq!(dividers[0].replan_if.as_deref(), Some("a test fails"));
    assert_eq!(dividers[0].why.as_deref(), Some("plan ready"));
    assert_eq!(dividers[1].why.as_deref(), Some("finished"));
    assert!(dividers[1].text.as_deref().is_some_and(|report| report.starts_with("ok ")), "{:?}", dividers[1].text);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tandem_executor_on_another_device_keeps_one_chat_there() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    let studio: zeron_proto::Device = serde_json::from_value(
        json!({ "id": "other-device", "name": "Studio", "platform": "macos", "lastSeenAt": null }),
    )
    .unwrap();
    rig.core.workspace.upsert_device_row(&studio);
    let mut pair = config(HarnessId::Mock);
    pair.tandem = Some(zeron_proto::ChatTandem {
        harness: HarnessId::Codex,
        model: None,
        reasoning: None,
        device: Some("other-device".into()),
    });
    rig.core.workspace.set_chat_config("parent", &pair).unwrap();
    let tools =
        zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(rig.core.rpc_service()), "parent")
            .with_delegation(zeron_mcp::Delegation::Parent);
    rig.parent_working().await;
    // The device list reaches the tools a moment after its row is written.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !tools
        .call("list_devices", &json!({}))
        .await
        .is_ok_and(|devices| devices.to_string().contains("other-device"))
    {
        assert!(tokio::time::Instant::now() < deadline, "the device never listed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let first = tools
        .call("tandem_handoff", &json!({ "plan": "rename the parser" }))
        .await
        .unwrap();
    let child = first["chat"].as_str().expect("the executor's chat").to_owned();
    let row = rig.core.workspace.chat(&child).unwrap().unwrap();
    assert_eq!(row.device_id, "other-device");
    assert!(row.delegation.as_ref().is_some_and(|d| d.tandem), "{:?}", row.delegation);
    assert!(
        row.config
            .as_ref()
            .is_some_and(|c| c.harness == HarnessId::Codex && c.tandem.is_none()),
        "{:?}",
        row.config
    );
    let second = tools
        .call("tandem_handoff", &json!({ "plan": "now the lexer" }))
        .await
        .unwrap();
    assert_eq!(second["chat"], json!(child), "the second plan goes to the same chat on that device");
    assert_eq!(
        rig.tasks().await.iter().filter(|t| t.task.child_chat_id == child).count(),
        2,
        "each plan is a task of its own"
    );
    let dividers = tandem_dividers(&rig);
    assert_eq!(dividers.len(), 2, "{dividers:#?}");
    assert!(
        dividers
            .iter()
            .all(|d| d.chat.as_deref() == Some(child.as_str()) && d.device.as_deref() == Some("other-device")),
        "{dividers:#?}"
    );
    assert_eq!(dividers[1].why.as_deref(), Some("plan revised"));
}
