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
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::tandem::{TandemLeg, TandemRecord};
use zeron_proto::{
    AccessMode, AgentEvent, ChatConfig, ChatTandem, Compaction, DoneStatus, HarnessId, Model,
    ReasoningLevel, RunRequest, SandboxLevel, Session, SessionStatus, SteeringMode,
};
use zeron_rpc::methods;

const PLANNER: &str = "planner-model";
const EXECUTOR: &str = "executor-model";

#[derive(Default)]
struct Stage {
    gates: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Each prompt the agent read, with the model it read it on.
    read: Mutex<Vec<(String, String)>>,
    /// The same prompts, with what Zeron added under them.
    whole: Mutex<Vec<String>>,
    launches: Mutex<u32>,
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

    fn note(&self, model: &Option<String>, prompt: &str) {
        self.whole.lock().unwrap().push(prompt.to_owned());
        self.read.lock().unwrap().push((
            model.clone().unwrap_or_default(),
            prompt.lines().next().unwrap_or_default().to_owned(),
        ));
    }

    fn read(&self) -> Vec<(String, String)> {
        self.read.lock().unwrap().clone()
    }
}

/// An agent that keeps one runtime, reads a steer while its turn is open, and
/// takes a new model in place (or, with `in_place` off, only as a new runtime).
struct Pair {
    in_place: bool,
    stage: Arc<Stage>,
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
impl Harness for Pair {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Pair"
    }
    fn supports_steering(&self) -> bool {
        true
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::StepBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    fn deterministic_turn_end(&self) -> bool {
        true
    }
    fn compaction(&self) -> Compaction {
        Compaction::Native
    }
    fn reconfigures_in_place(&self, _live: &RunRequest, _next: &RunRequest) -> bool {
        self.in_place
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
        let stage = self.stage.clone();
        *stage.launches.lock().unwrap() += 1;
        tokio::spawn(async move {
            let mut model = request.model.clone();
            let mut prompt = request.prompt.clone();
            let steered = AgentEvent::Steered {
                assistant_message_id: None,
                next_assistant_message_id: None,
            };
            loop {
                stage.note(&model, &prompt);
                let held = prompt
                    .lines()
                    .next()
                    .and_then(|line| line.strip_prefix("hold "));
                if let Some(name) = held {
                    let mut gate = stage.gate(name);
                    loop {
                        tokio::select! {
                            () = async { drop(gate.wait_for(|open| *open).await) } => break,
                            steer = controls.steering.recv() => {
                                let Some(steer) = steer else { return };
                                if let Some(config) = &steer.config {
                                    model = config.model.clone();
                                }
                                stage.note(&model, &steer.prompt);
                                let _ = tx.send(Ok(steered.clone())).await;
                            }
                            _ = controls.interrupt.cancelled() => {
                                let _ = tx.send(Ok(done(DoneStatus::Interrupted))).await;
                                return;
                            }
                        }
                    }
                }
                let _ = tx
                    .send(Ok(AgentEvent::TextDelta { text: "ok".into() }))
                    .await;
                let _ = tx.send(Ok(done(DoneStatus::Completed))).await;
                tokio::select! {
                    steer = controls.steering.recv() => {
                        let Some(steer) = steer else { return };
                        if let Some(config) = &steer.config {
                            model = config.model.clone();
                        }
                        prompt = steer.prompt;
                        let _ = tx.send(Ok(steered.clone())).await;
                    }
                    _ = controls.interrupt.cancelled() => return,
                }
            }
        });
        Ok(
            futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|e| (e, rx)) })
                .boxed(),
        )
    }
}

fn config() -> ChatConfig {
    ChatConfig {
        harness: HarnessId::Mock,
        model: Some(PLANNER.into()),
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
        tandem: Some(ChatTandem {
            harness: HarnessId::Mock,
            model: Some(EXECUTOR.into()),
            reasoning: None,
            device: None,
        }),
    }
}

struct Rig {
    core: EngineCore,
    stage: Arc<Stage>,
    seen: Arc<Mutex<Vec<Session>>>,
}

impl Rig {
    fn new(dir: &Path, in_place: bool) -> Self {
        let stage = Arc::new(Stage::default());
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(Pair {
            in_place,
            stage: stage.clone(),
        }));
        let core = EngineCore::assemble(dir, Arc::new(registry), HarnessId::Mock, None).unwrap();
        core.workspace
            .create_chat(
                "pair",
                None,
                Some(&core.device_id),
                Some(config()),
                Some(std::env::temp_dir().display().to_string()),
            )
            .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut rows = core.sessions.watch_sessions();
        let log = seen.clone();
        tokio::spawn(async move {
            while rows.changed().await.is_ok() {
                if let Some(row) = rows
                    .borrow_and_update()
                    .iter()
                    .find(|s| s.chat_id == "pair")
                {
                    log.lock().unwrap().push(row.clone());
                }
            }
        });
        Self { core, stage, seen }
    }

    /// The person's message, as the composer sends it: with the chat's own model.
    fn send(&self, prompt: &str) {
        let config = config();
        self.core
            .doc_host
            .queue_command(
                "pair",
                SessionCommandPayload::Run {
                    request: RunRequest {
                        prompt: prompt.into(),
                        harness: Some(config.harness),
                        model: config.model,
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
                    },
                    message_id: uuid::Uuid::new_v4().to_string(),
                },
            )
            .unwrap();
    }

    fn steer(&self, prompt: &str) {
        self.core
            .doc_host
            .queue_command(
                "pair",
                SessionCommandPayload::Steer {
                    prompt: prompt.into(),
                    message_id: Some(uuid::Uuid::new_v4().to_string()),
                },
            )
            .unwrap();
    }

    async fn rpc(&self, method: &str, params: Value) -> Result<Value, String> {
        zeron_rpc::memory_client(self.core.rpc_service())
            .call(method, params)
            .await
            .map_err(|e| e.to_string())
    }

    fn entries(&self) -> Vec<SessionMessageEntry> {
        self.core
            .doc_host
            .open("pair")
            .unwrap()
            .doc()
            .read_entries()
            .unwrap()
    }

    fn dividers(&self) -> Vec<TandemRecord> {
        self.entries()
            .iter()
            .filter(|entry| entry.role == MessageRole::System)
            .flat_map(|entry| entry.parts.iter())
            .filter_map(|part| match part {
                MessagePart::Tandem { record, .. } => Some(record.clone()),
                _ => None,
            })
            .collect()
    }

    async fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "never: {what}\nread: {:#?}\nrow: {:?}",
                self.stage.read(),
                self.core.sessions.session_status("pair"),
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn reading(&self, prompt: &str) {
        self.until(&format!("the agent reads {prompt:?}"), |r| {
            r.stage
                .read()
                .last()
                .is_some_and(|(_, read)| read.starts_with(prompt))
        })
        .await;
    }

    async fn settled(&self) {
        self.until("the chat settles", |r| {
            r.core.sessions.session_status("pair").is_some_and(|row| {
                row.status == SessionStatus::Idle && row.last_completed_turn.is_some()
            })
        })
        .await;
    }

    fn completions(&self) -> usize {
        let mut turns: Vec<String> = self
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|row| row.last_completed_turn.clone())
            .collect();
        turns.dedup();
        turns.len()
    }
}

fn models(read: &[(String, String)]) -> Vec<&str> {
    read.iter().map(|(model, _)| model.as_str()).collect()
}

async fn a_plan_runs_on_the_executor_and_the_turn_comes_back(in_place: bool) {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), in_place);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    let refused = rig
        .rpc(
            methods::TANDEM_RETURN,
            json!({ "chatId": "pair", "why": "nothing" }),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("planner"), "{refused}");
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "edit the parser", "replanIf": "a test fails twice" }),
    )
    .await
    .unwrap();
    assert!(
        rig.dividers().is_empty(),
        "nothing is handed over while the planner's turn runs"
    );
    rig.stage.open("plan");
    rig.reading("The executor finished its turn").await;
    rig.settled().await;

    let read = rig.stage.read();
    assert_eq!(models(&read), [PLANNER, EXECUTOR, PLANNER], "{read:#?}");
    assert_eq!(read[1].1, "edit the parser");
    assert_eq!(
        *rig.stage.launches.lock().unwrap(),
        if in_place { 1 } else { 3 },
        "an agent that takes a model in place keeps its runtime"
    );
    let dividers = rig.dividers();
    assert_eq!(dividers.len(), 2, "{dividers:#?}");
    assert_eq!(dividers[0].leg, TandemLeg::Executor);
    assert_eq!(dividers[0].planner.model.as_deref(), Some(PLANNER));
    assert_eq!(dividers[0].executor.model.as_deref(), Some(EXECUTOR));
    assert_eq!(dividers[0].text.as_deref(), Some("edit the parser"));
    assert_eq!(dividers[0].replan_if.as_deref(), Some("a test fails twice"));
    assert_eq!(dividers[1].leg, TandemLeg::Planner);
    rig.until("the completion", |rig| rig.completions() > 0)
        .await;
    assert_eq!(
        rig.completions(),
        1,
        "the hand-offs read as one piece of work"
    );
    assert_eq!(
        rig.core
            .workspace
            .chat_config("pair")
            .unwrap()
            .model
            .as_deref(),
        Some(PLANNER),
        "the chat's own model stays the planner's"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_runs_on_the_executor_in_place_and_the_turn_comes_back() {
    a_plan_runs_on_the_executor_and_the_turn_comes_back(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_runs_on_the_executor_in_a_new_runtime_and_the_turn_comes_back() {
    a_plan_runs_on_the_executor_and_the_turn_comes_back(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_executor_hands_back_with_its_reason_and_the_planner_plans_again() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "hold work" }),
    )
    .await
    .unwrap();
    rig.stage.open("plan");
    rig.reading("hold work").await;
    let refused = rig
        .rpc(
            methods::TANDEM_HANDOFF,
            json!({ "chatId": "pair", "plan": "more" }),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("executor"), "{refused}");
    rig.rpc(
        methods::TANDEM_RETURN,
        json!({ "chatId": "pair", "why": "the test still fails", "report": "step 2 broke the lexer" }),
    )
    .await
    .unwrap();
    rig.stage.open("work");
    rig.reading("The executor handed back: the test still fails")
        .await;
    rig.settled().await;

    let dividers = rig.dividers();
    assert_eq!(dividers[1].why.as_deref(), Some("the test still fails"));
    assert_eq!(dividers[1].text.as_deref(), Some("step 2 broke the lexer"));
    let back = rig
        .entries()
        .iter()
        .rev()
        .find(|entry| entry.role == MessageRole::User)
        .cloned()
        .unwrap();
    assert_eq!(
        zeron_proto::tandem::leg_of(&back.id),
        Some(TandemLeg::Planner)
    );
    assert!(
        matches!(&back.parts[0], MessagePart::Text { text, .. } if text.contains("step 2 broke the lexer")),
        "{back:?}"
    );
    assert_eq!(models(&rig.stage.read()), [PLANNER, EXECUTOR, PLANNER]);

    // The whole note comes once, then a line in its place until the agent's context is a new one.
    let told = |at: usize| rig.stage.whole.lock().unwrap()[at].contains("Tandem mode is on");
    assert!(
        told(0) && !told(2),
        "{:#?}",
        rig.stage.whole.lock().unwrap()
    );
    rig.core.sessions.switch_harness("pair").await.unwrap();
    rig.send("again");
    rig.until("a fourth prompt", |rig| rig.stage.read().len() == 4)
        .await;
    rig.settled().await;
    assert!(told(3), "{:#?}", rig.stage.whole.lock().unwrap());

    // The chat says so once, where the first reply begins.
    let entries = rig.entries();
    let said: Vec<usize> = (0..entries.len())
        .filter(|&at| {
            entries[at]
                .parts
                .iter()
                .any(|part| matches!(part, MessagePart::TandemStart { .. }))
        })
        .collect();
    assert_eq!(said, [1], "{entries:#?}");
    assert_eq!(
        (entries[0].role, entries[2].role),
        (MessageRole::User, MessageRole::Assistant)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_while_the_executor_works_reaches_the_planner() {
    a_message_while_the_executor_works_reaches_the_planner_sent(false).await;
}

/// The composer queues the message and asks for it to be steered at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_typed_while_the_executor_works_reaches_the_planner() {
    a_message_while_the_executor_works_reaches_the_planner_sent(true).await;
}

async fn a_message_while_the_executor_works_reaches_the_planner_sent(typed: bool) {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "hold work" }),
    )
    .await
    .unwrap();
    rig.stage.open("plan");
    rig.reading("hold work").await;
    if typed {
        rig.rpc(
            methods::QUEUE_MESSAGE,
            json!({ "chatId": "pair", "text": "stop, use the other parser", "steerNow": true }),
        )
        .await
        .unwrap();
    } else {
        rig.steer("stop, use the other parser");
    }
    rig.reading("stop, use the other parser").await;
    rig.stage.open("work");
    rig.settled().await;

    let read = rig.stage.read();
    assert_eq!(models(&read), [PLANNER, EXECUTOR, PLANNER], "{read:#?}");
    assert_eq!(
        *rig.stage.launches.lock().unwrap(),
        1,
        "the live run takes the planner's model in place"
    );
    assert_eq!(
        rig.dividers().len(),
        1,
        "the person's message took the turn back: no hand-back follows it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_typed_after_a_plan_was_handed_off_cancels_the_plan() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "edit the parser" }),
    )
    .await
    .unwrap();
    rig.rpc(
        methods::QUEUE_MESSAGE,
        json!({ "chatId": "pair", "text": "wait, not the parser", "steerNow": true }),
    )
    .await
    .unwrap();
    rig.reading("wait, not the parser").await;
    rig.stage.open("plan");
    rig.settled().await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let read = rig.stage.read();
    assert_eq!(models(&read), [PLANNER, PLANNER], "{read:#?}");
    let whole = rig.stage.whole.lock().unwrap().clone();
    assert!(
        whole[1].contains("did not run"),
        "the planner is told with the message that overtook its plan: {whole:#?}"
    );
    assert!(rig.dividers().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tandem_turned_off_while_the_executor_works_ends_the_run_there() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "hold work" }),
    )
    .await
    .unwrap();
    rig.stage.open("plan");
    rig.reading("hold work").await;
    rig.core
        .workspace
        .set_chat_config(
            "pair",
            &ChatConfig {
                tandem: None,
                ..config()
            },
        )
        .unwrap();
    rig.stage.open("work");
    rig.settled().await;
    assert_eq!(models(&rig.stage.read()), [PLANNER, EXECUTOR]);
    assert_eq!(
        rig.dividers().len(),
        1,
        "no hand-back to a planner that is gone"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_planner_hands_nothing_off() {
    let dir = tempfile::tempdir().unwrap();
    let rig = Rig::new(dir.path(), true);
    rig.send("hold plan");
    rig.reading("hold plan").await;
    rig.rpc(
        methods::TANDEM_HANDOFF,
        json!({ "chatId": "pair", "plan": "edit the parser" }),
    )
    .await
    .unwrap();
    rig.core
        .doc_host
        .queue_command("pair", SessionCommandPayload::Interrupt { teardown: false })
        .unwrap();
    rig.until("the turn stops", |r| {
        r.core
            .sessions
            .session_status("pair")
            .is_some_and(|row| row.status == SessionStatus::Idle)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(models(&rig.stage.read()), [PLANNER]);
    assert!(rig.dividers().is_empty());
}
