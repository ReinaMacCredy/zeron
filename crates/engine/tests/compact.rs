//! Manual context compaction: the engine runs the harness's own compaction,
//! appends exactly one `system` boundary entry, resets the context meter, and
//! refuses a second compaction or one on a busy chat.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;

use zeron_doc::{
    MessagePart, MessageRole, MessageStatus, SessionCommandPayload, SessionMessageEntry,
};
use zeron_engine::registry::CompactionSettings;
use zeron_proto::tools::ToolSettings;
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, ChatPlan, Compaction, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest,
    SandboxLevel, SteeringMode, TaskStep,
};

const CHAT: &str = "chat-compact";
const WINDOW: u64 = 200_000;
/// A prompt the in-place harness compacts for by itself, before it answers.
const FILLS_THE_WINDOW: &str = "one message too many";

/// A `/compact`-capable harness whose compaction run the test can gate and
/// whose every request is recorded.
struct TestHarness {
    requests: Arc<Mutex<Vec<RunRequest>>>,
    /// False makes the compaction run end with a result and no `Compacted`.
    compacts: AtomicBool,
    /// True makes a completed turn PARK its run in the chat's slot, the way
    /// every real steerable harness does.
    steerable: AtomicBool,
    /// False reports `Compaction::None`, like Pi or an ACP agent without `/compact`.
    can_compact: AtomicBool,
    in_place: AtomicBool,
    step_boundary: AtomicBool,
    mailbox: Arc<Mutex<Vec<String>>>,
    /// Held by the next run until the test releases it.
    gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    first_reading: AtomicU64,
    tokens: AtomicU64,
    background: Mutex<Vec<zeron_proto::BackgroundTask>>,
    /// Background work counted on the runtime only, the way Codex counts its open commands.
    shells: std::sync::atomic::AtomicUsize,
    compact_gate: Arc<Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>,
    turn: Mutex<Option<zeron_harness::TurnControl>>,
}

impl TestHarness {
    fn new(requests: Arc<Mutex<Vec<RunRequest>>>, steerable: bool) -> Self {
        Self {
            requests,
            compacts: AtomicBool::new(true),
            steerable: AtomicBool::new(steerable),
            can_compact: AtomicBool::new(true),
            in_place: AtomicBool::new(false),
            step_boundary: AtomicBool::new(false),
            mailbox: Arc::new(Mutex::new(Vec::new())),
            gate: Mutex::new(None),
            first_reading: AtomicU64::new(1_000),
            tokens: AtomicU64::new(22_762),
            background: Mutex::new(Vec::new()),
            shells: std::sync::atomic::AtomicUsize::new(0),
            compact_gate: Arc::new(Mutex::new(None)),
            turn: Mutex::new(None),
        }
    }
}

#[async_trait]
impl Harness for TestHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Compactor"
    }
    fn supports_steering(&self) -> bool {
        self.steerable.load(Ordering::SeqCst)
    }
    fn steering_mode(&self) -> SteeringMode {
        if self.step_boundary.load(Ordering::SeqCst) {
            SteeringMode::StepBoundary
        } else {
            SteeringMode::TurnBoundary
        }
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[ReasoningLevel::Medium]
    }
    fn compaction(&self) -> Compaction {
        if self.can_compact.load(Ordering::SeqCst) {
            Compaction::SlashText("/compact".into())
        } else {
            Compaction::None
        }
    }
    fn compacts_in_place(&self) -> bool {
        self.in_place.load(Ordering::SeqCst)
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let interrupt = controls.interrupt.clone();
        let compacting = request.prompt.starts_with("/compact");
        self.requests.lock().unwrap().push(request.clone());
        let gate = self.gate.lock().unwrap().take();
        let mut events: Vec<Result<AgentEvent, HarnessError>> =
            vec![Ok(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "mock-1".into(),
                tools: vec![],
                cwd: request.cwd.clone(),
                session_id: "sess-compact".into(),
                assistant_message_id: "a-1".into(),
            })];
        if compacting {
            if self.compacts.load(Ordering::SeqCst) {
                events.push(Ok(AgentEvent::Compacted {
                    pre_tokens: Some(22_762),
                    post_tokens: Some(2_326),
                }));
                events.push(Ok(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: Some(String::new()),
                    error: None,
                    session_id: Some("sess-compact".into()),
                }));
            } else {
                events.push(Ok(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: Some("Not enough messages to compact.".into()),
                    error: None,
                    session_id: Some("sess-compact".into()),
                }));
            }
        } else {
            controls
                .turn
                .set_background(self.shells.load(Ordering::SeqCst));
            *self.turn.lock().unwrap() = Some(controls.turn.clone());
            let tasks = self.background.lock().unwrap().clone();
            if !tasks.is_empty() {
                events.push(Ok(AgentEvent::BackgroundTasks { tasks }));
            }
            for tokens in [&self.first_reading, &self.tokens] {
                events.push(Ok(AgentEvent::ContextUsage {
                    tokens: Some(tokens.load(Ordering::SeqCst)),
                    window: Some(WINDOW),
                }));
            }
            events.push(Ok(AgentEvent::TextDelta {
                text: format!("ack: {}", request.prompt),
            }));
            events.push(Ok(AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: Some("sess-compact".into()),
            }));
        }
        if self.in_place.load(Ordering::SeqCst) && !compacting {
            return Ok(live_run(
                events,
                controls,
                self.mailbox.clone(),
                self.compact_gate.clone(),
            ));
        }
        // The child stays warm after `Done` and ends only on its interrupt
        // token — the persistent-session shape a parked run depends on.
        Ok(futures::stream::once(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            futures::stream::iter(events)
        })
        .flatten()
        .chain(futures::stream::once(async move {
            interrupt.cancelled().await;
            Ok(AgentEvent::Done {
                status: DoneStatus::Interrupted,
                result: None,
                error: None,
                session_id: None,
            })
        }))
        .boxed())
    }
}

fn live_run(
    events: Vec<Result<AgentEvent, HarnessError>>,
    controls: RunControls,
    mailbox: Arc<Mutex<Vec<String>>>,
    compact_gate: Arc<Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>,
) -> BoxStream<'static, Result<AgentEvent, HarnessError>> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let RunControls {
        mut steering,
        interrupt,
        turn,
        ..
    } = controls;
    tokio::spawn(async move {
        let send = |events: Vec<AgentEvent>| {
            for event in events {
                let _ = tx.unbounded_send(Ok(event));
            }
        };
        for event in events {
            let _ = tx.unbounded_send(event);
        }
        let steered = || AgentEvent::Steered {
            assistant_message_id: None,
            next_assistant_message_id: None,
        };
        let done = |result: Option<String>| AgentEvent::Done {
            status: DoneStatus::Completed,
            result,
            error: None,
            session_id: Some("sess-compact".into()),
        };
        loop {
            tokio::select! {
                _ = interrupt.cancelled() => {
                    send(vec![AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        result: None,
                        error: None,
                        session_id: None,
                    }]);
                    return;
                }
                command = turn.compact_requested() => {
                    mailbox.lock().unwrap().push(command);
                    send(vec![steered(), AgentEvent::Compacting { active: true }]);
                    let gate = compact_gate.lock().unwrap().take();
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    send(vec![
                        AgentEvent::Compacted {
                            pre_tokens: Some(22_762),
                            post_tokens: Some(2_326),
                        },
                        done(Some(String::new())),
                    ]);
                }
                Some(steer) = steering.recv() => {
                    mailbox.lock().unwrap().push(steer.prompt.clone());
                    send(vec![steered()]);
                    if steer.prompt.starts_with(FILLS_THE_WINDOW) {
                        send(vec![
                            AgentEvent::Compacting { active: true },
                            AgentEvent::Compacting { active: false },
                            AgentEvent::Compacted {
                                pre_tokens: Some(199_000),
                                post_tokens: Some(2_326),
                            },
                        ]);
                    }
                    send(vec![
                        AgentEvent::TextDelta { text: format!("ack: {}", steer.prompt) },
                        done(None),
                    ]);
                }
            }
        }
    });
    rx.boxed()
}

async fn wait_for<F: FnMut() -> bool>(mut predicate: F, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

fn entries(core: &EngineCore) -> Vec<SessionMessageEntry> {
    core.doc_host
        .open(CHAT)
        .ok()
        .and_then(|h| h.doc().read_entries().ok())
        .unwrap_or_default()
}

fn entry_text(entry: &SessionMessageEntry) -> String {
    entry
        .parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn run_payload(message_id: &str, cwd: &str) -> SessionCommandPayload {
    SessionCommandPayload::Run {
        request: RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: "hello".into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: Default::default(),
            cwd: cwd.into(),
            sandbox: SandboxLevel::WorkspaceWrite,
            auto_approve: true,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            attachments: Vec::new(),
            resume: None,
            worktree: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            mcp: None,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        },
        message_id: message_id.into(),
    }
}

/// Engine + a pre-titled chat (so the auto-titler never spawns a run) whose
/// first turn has already completed.
async fn engine_with_one_turn(
    dir: &std::path::Path,
) -> (EngineCore, Arc<TestHarness>, Arc<Mutex<Vec<RunRequest>>>) {
    engine_with_one_turn_on(dir, false).await
}

async fn engine_with_one_turn_on(
    dir: &std::path::Path,
    steerable: bool,
) -> (EngineCore, Arc<TestHarness>, Arc<Mutex<Vec<RunRequest>>>) {
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), steerable));
    let core = engine_with_one_turn_by(dir, harness.clone()).await;
    (core, harness, requests)
}

async fn engine_with_one_turn_by(dir: &std::path::Path, harness: Arc<TestHarness>) -> EngineCore {
    let registry = HarnessRegistry::new();
    registry.register(harness.clone());
    let core = EngineCore::assemble(&dir.join("data"), Arc::new(registry), HarnessId::Mock, None)
        .expect("engine core assembles");
    let client = zeron_rpc::memory_client(core.rpc_service());
    client
        .call(
            zeron_rpc::methods::MUTATE,
            serde_json::json!({
                "op": "createChat",
                "chatId": CHAT,
                "deviceId": core.device_id,
                "cwd": dir.to_string_lossy(),
            }),
        )
        .await
        .expect("createChat");
    core.workspace
        .rename_chat(CHAT, "Pre-titled")
        .expect("rename chat");
    core.doc_host
        .queue_command(CHAT, run_payload("msg-1", &dir.to_string_lossy()))
        .expect("queue run");
    wait_for(|| entries(&core).len() >= 2, "first turn").await;
    wait_for(
        || {
            !core.sessions.turn_in_flight(CHAT)
                || core
                    .sessions
                    .session_status(CHAT)
                    .is_some_and(|s| s.compacting)
        },
        "first turn settles",
    )
    .await;
    core
}

#[tokio::test(flavor = "multi_thread")]
async fn set_chat_config_with_a_note_appends_one_system_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, _requests) = engine_with_one_turn(tmp.path()).await;
    let client = zeron_rpc::memory_client(core.rpc_service());
    let config = serde_json::json!({
        "harness": "mock",
        "model": "mock-b",
        "reasoning": null,
        "modelOptions": {},
        "sandbox": "workspace-write",
    });

    let before = entries(&core);
    client
        .call(
            zeron_rpc::methods::MUTATE,
            serde_json::json!({
                "op": "setChatConfig",
                "chatId": CHAT,
                "config": config,
                "note": { "text": "Model changed from Mock A to Mock B.", "hint": "Re-read next turn." },
            }),
        )
        .await
        .expect("setChatConfig with note");
    let after = entries(&core);
    assert_eq!(after.len(), before.len() + 1, "exactly one new entry");
    let note = after.last().expect("note entry");
    assert_eq!(note.role, MessageRole::System);
    let texts: Vec<&str> = note
        .parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        ["Model changed from Mock A to Mock B.", "Re-read next turn."]
    );
    assert_eq!(
        core.workspace.chat_config(CHAT).and_then(|c| c.model),
        Some("mock-b".into()),
        "the config landed with the note"
    );

    // Without a note the mutation stays a pure row write.
    client
        .call(
            zeron_rpc::methods::MUTATE,
            serde_json::json!({ "op": "setChatConfig", "chatId": CHAT, "config": config }),
        )
        .await
        .expect("setChatConfig without note");
    assert_eq!(entries(&core).len(), after.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn compaction_appends_one_system_entry_and_resets_the_meter() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, requests) = engine_with_one_turn(tmp.path()).await;

    let before = entries(&core);
    let usage_before = core.doc_host.open(CHAT).unwrap().doc().context_usage();
    assert_eq!(usage_before.and_then(|u| u.window), Some(WINDOW));

    let outcome = core.sessions.compact(CHAT, None).await.expect("compaction");
    assert!(outcome.compacted);
    assert_eq!(outcome.pre_tokens, Some(22_762));
    assert_eq!(outcome.post_tokens, Some(2_326));
    assert_eq!(outcome.message, None);

    // The compaction run is the chat's own session resumed, prompted with the
    // command alone — no user entry, no attachments.
    let compaction_request = requests.lock().unwrap().last().cloned().expect("recorded");
    assert_eq!(compaction_request.prompt, "/compact");
    assert_eq!(compaction_request.resume.as_deref(), Some("sess-compact"));

    let after = entries(&core);
    assert_eq!(after.len(), before.len() + 1, "exactly one new entry");
    assert_eq!(&after[..before.len()], &before[..], "history untouched");
    let boundary = after.last().expect("boundary entry");
    assert_eq!(boundary.role, MessageRole::System);
    assert_eq!(
        entry_text(boundary),
        "Context compacted · 22.8k → 2.3k tokens"
    );

    let usage = core
        .doc_host
        .open(CHAT)
        .unwrap()
        .doc()
        .context_usage()
        .expect("meter reset, not blanked");
    assert_eq!(usage.tokens, Some(2_326));
    assert_eq!(usage.window, Some(WINDOW), "the window survives the reset");
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_compaction_says_why_it_ran() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, _requests) = engine_with_one_turn(tmp.path()).await;

    assert!(core.sessions.compact_idle(CHAT).await.unwrap().compacted);
    assert_eq!(
        entry_text(entries(&core).last().expect("boundary entry")),
        "Compacted while idle, before the prompt cache expired · 22.8k → 2.3k tokens"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_resume_compacts_a_large_chat_first_unless_turned_off() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, requests) = engine_with_one_turn(tmp.path()).await;
    let resume = async |before_resume: bool| -> Vec<String> {
        core.registry
            .set_compaction_settings(CompactionSettings {
                min_tokens: 20_000,
                before_resume,
                ..Default::default()
            })
            .unwrap();
        let continuation = zeron_engine::resume_schedule::Continuation {
            chat_id: CHAT.into(),
            after_user: core.doc_host.last_user_entry(CHAT).unwrap(),
        };
        let before = requests.lock().unwrap().len();
        assert!(
            core.doc_host
                .resume_after_limit(&continuation)
                .await
                .unwrap()
        );
        let prompts = || -> Vec<String> {
            requests.lock().unwrap()[before..]
                .iter()
                .map(|r| r.prompt.clone())
                .collect()
        };
        wait_for(
            || prompts().iter().any(|p| p.starts_with(zeron_proto::RESUME_PROMPT)),
            "the resume turn",
        )
        .await;
        wait_for(|| !core.sessions.turn_in_flight(CHAT), "the resume settles").await;
        prompts()
    };

    let compacted = resume(true).await;
    assert_eq!(compacted.len(), 2, "{compacted:?}");
    assert!(
        compacted[0].starts_with("/compact ") && compacted[0].contains("usage limit"),
        "{compacted:?}"
    );
    assert!(compacted[1].starts_with(zeron_proto::RESUME_PROMPT), "{compacted:?}");
    let boundary = entries(&core)
        .into_iter()
        .find(|e| e.role == MessageRole::System)
        .expect("boundary entry");
    assert_eq!(
        entry_text(&boundary),
        format!(
            "{} · 22.8k → 2.3k tokens",
            zeron_proto::compaction::COMPACTED_AT_LIMIT_RESET
        )
    );

    assert_eq!(resume(false).await, [zeron_proto::RESUME_PROMPT]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_compaction_waits_for_its_turn_then_continues() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, requests) = engine_with_one_turn(tmp.path()).await;
    // Below the 2.3k the compaction leaves: the follow-up must still go out bare.
    remind_at(&core, 2_000);
    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue second run");
    wait_for(|| core.sessions.turn_in_flight(CHAT), "second turn starts").await;
    wait_for(|| requests.lock().unwrap().len() == 2, "its prompt is built").await;

    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "focus": "keep the plan", "continueWith": "go on" }),
        )
        .await
        .expect("request compact");
    let plan = || core.sessions.session_status(CHAT).and_then(|s| s.compact_plan);
    assert_eq!(plan(), Some(zeron_proto::CompactPlan::Agent));
    let prompts = || -> Vec<String> {
        requests.lock().unwrap().iter().map(|r| r.prompt.clone()).collect()
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!prompts().iter().any(|p| p.starts_with("/compact")), "never under the asking turn");

    let _ = release.send(());
    wait_for(|| prompts().iter().any(|p| p.starts_with("go on")), "the agent's follow-up").await;
    let sent = prompts();
    assert_eq!(sent[sent.len() - 2], "/compact keep the plan");
    let follow = &sent[sent.len() - 1];
    assert!(follow.starts_with("go on\n\n<system-reminder>\nThis chat's context was just compacted"), "{follow}");
    for kept in [
        "- The compaction was asked to keep: keep the plan",
        "- The person's messages in this chat, oldest first, word for word up to each cut:\n  - hello",
        "- Earlier turns in full: read_thread with threadId chat-compact",
    ] {
        assert!(follow.contains(kept), "{kept} in {follow}");
    }
    let entries = entries(&core);
    let boundary = entries
        .iter()
        .find(|e| e.role == MessageRole::System)
        .expect("boundary entry");
    assert_eq!(entry_text(boundary), "Agent compacted · 22.8k → 2.3k tokens");
    let follow_up = entries
        .iter()
        .find(|e| e.role == MessageRole::User && entry_text(e) == "go on")
        .expect("follow-up entry");
    assert_eq!(follow_up.from_chat_id.as_deref(), Some(CHAT));
    assert_eq!(plan(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn an_in_place_agent_compaction_runs_on_one_worker() {
    let tmp = tempfile::tempdir().unwrap();
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), true));
    harness.in_place.store(true, Ordering::SeqCst);
    let core = engine_with_one_turn_by(tmp.path(), harness.clone()).await;

    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "focus": "keep the plan", "continueWith": "go on" }),
        )
        .await
        .expect("request compact");
    let mailbox = || harness.mailbox.lock().unwrap().clone();
    wait_for(|| mailbox().len() == 2, "the compaction and its follow-up").await;
    assert_eq!(mailbox()[0], "/compact keep the plan");
    assert!(mailbox()[1].starts_with("go on\n\n<system-reminder>"), "{:?}", mailbox());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_during_a_compaction_waits_for_it() {
    let tmp = tempfile::tempdir().unwrap();
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), true));
    harness.in_place.store(true, Ordering::SeqCst);
    harness.step_boundary.store(true, Ordering::SeqCst);
    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.compact_gate.lock().unwrap() = Some(gate);
    let core = engine_with_one_turn_by(tmp.path(), harness.clone()).await;
    let client = zeron_rpc::memory_client(core.rpc_service());
    client
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT }),
        )
        .await
        .expect("request compact");
    wait_for(
        || {
            core.sessions
                .session_status(CHAT)
                .is_some_and(|s| s.compacting)
        },
        "the compaction runs",
    )
    .await;
    client
        .call(
            zeron_rpc::methods::QUEUE_MESSAGE,
            serde_json::json!({ "chatId": CHAT, "text": "one more thing", "holdForTurnEnd": true, "steerNow": true }),
        )
        .await
        .expect("the person steers");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let queued = || {
        core.doc_host
            .open(CHAT)
            .ok()
            .and_then(|h| h.doc().read_queue().ok())
            .unwrap_or_default()
            .iter()
            .any(|row| row.text == "one more thing")
    };
    let sent = || {
        entries(&core)
            .iter()
            .any(|e| e.role == MessageRole::User && entry_text(e) == "one more thing")
    };
    assert!(queued(), "it waits in the queue");
    assert!(!sent(), "not in the transcript while compacting");

    let _ = release.send(());
    wait_for(sent, "it goes once the compaction is over").await;
    assert!(!queued());
    let mailbox = || harness.mailbox.lock().unwrap().clone();
    wait_for(|| mailbox().len() == 2, "the agent gets it").await;
    assert!(mailbox()[0].starts_with("/compact"), "{:?}", mailbox());
    assert!(mailbox()[1].starts_with("one more thing"), "{:?}", mailbox());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_answered_after_a_compaction_stands_under_it() {
    let tmp = tempfile::tempdir().unwrap();
    let harness = Arc::new(TestHarness::new(Arc::default(), true));
    harness.in_place.store(true, Ordering::SeqCst);
    harness.step_boundary.store(true, Ordering::SeqCst);
    let core = engine_with_one_turn_by(tmp.path(), harness).await;
    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::QUEUE_MESSAGE,
            serde_json::json!({ "chatId": CHAT, "text": FILLS_THE_WINDOW, "holdForTurnEnd": true, "steerNow": true }),
        )
        .await
        .expect("the person sends");
    wait_for(|| entries(&core).len() >= 5, "the reply after the compaction").await;
    let told: Vec<(MessageRole, String)> = entries(&core)
        .iter()
        .skip(2)
        .map(|entry| (entry.role, entry_text(entry).chars().take(25).collect()))
        .collect();
    assert_eq!(
        told,
        [
            (MessageRole::System, "Compacted, window full · ".to_owned()),
            (MessageRole::User, FILLS_THE_WINDOW.to_owned()),
            (MessageRole::Assistant, format!("ack: {FILLS_THE_WINDOW}")),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_before_the_agent_compaction_cancels_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, requests) = engine_with_one_turn(tmp.path()).await;
    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue second run");
    wait_for(|| core.sessions.turn_in_flight(CHAT), "second turn starts").await;
    wait_for(|| requests.lock().unwrap().len() == 2, "its prompt is built").await;

    let client = zeron_rpc::memory_client(core.rpc_service());
    let request = || {
        client.call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "continueWith": "wait for task X, then merge" }),
        )
    };
    let first = request().await.expect("request compact");
    assert_eq!(first["replaced"], false);
    assert_eq!(request().await.expect("again")["replaced"], true);
    let told = core.sessions.compacted_note(CHAT).expect("the CLI compacts on its own");
    assert!(
        told.starts_with("Your queued compaction was cancelled: the chat compacted on its own before it ran.")
            && told.contains("Its continueWith was: wait for task X, then merge\n\nThis chat's context was just compacted"),
        "{told}"
    );
    assert_eq!(
        core.sessions.session_status(CHAT).and_then(|s| s.compact_plan),
        None
    );
    assert_eq!(request().await.expect("asked anew")["replaced"], false);
    core.doc_host
        .queue_message(CHAT, "task X is done, merge it now", Vec::new())
        .expect("the person writes");
    let _ = release.send(());

    let prompts = || -> Vec<String> {
        requests.lock().unwrap().iter().map(|r| r.prompt.clone()).collect()
    };
    wait_for(|| prompts().len() == 3, "the person's message").await;
    wait_for(|| !core.sessions.turn_in_flight(CHAT), "its turn settles").await;
    assert!(prompts()[2].starts_with(
        "task X is done, merge it now\n\n<system-reminder>\nYour queued compaction was cancelled"
    ));
    assert!(prompts()[2].contains("Its continueWith was: wait for task X, then merge"));
    assert_eq!(
        core.sessions.session_status(CHAT).and_then(|s| s.compact_plan),
        None
    );
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(prompts().len(), 3, "no compaction and no stale follow-up: {:?}", prompts());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_during_the_agent_compaction_drops_its_continue_with() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, requests) = engine_with_one_turn(tmp.path()).await;
    remind_at(&core, 150_000);
    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "continueWith": "go on" }),
        )
        .await
        .expect("request compact");
    let prompts = || -> Vec<String> {
        requests.lock().unwrap().iter().map(|r| r.prompt.clone()).collect()
    };
    wait_for(|| prompts().iter().any(|p| p == "/compact"), "the compaction starts").await;
    core.doc_host
        .queue_message(CHAT, "a new question", Vec::new())
        .expect("the person writes");
    let _ = release.send(());

    wait_for(|| prompts().iter().any(|p| p.starts_with("a new question")), "the person's message").await;
    wait_for(|| !core.sessions.turn_in_flight(CHAT), "its turn settles").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let sent = prompts();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(sent[1], "/compact");
    assert!(sent[2].starts_with("a new question\n\n<system-reminder>\nThis chat's context was just compacted"), "{sent:?}");
    assert!(sent[2].ends_with("\nYour compaction's continueWith was not sent because this message reached you first. It was: go on\n</system-reminder>"), "{sent:?}");
    assert!(
        entries(&core)
            .iter()
            .any(|e| e.role == MessageRole::System && entry_text(e).starts_with("Agent compacted"))
    );
}

fn sleeping_shell() -> Vec<zeron_proto::BackgroundTask> {
    vec![zeron_proto::BackgroundTask {
        id: "b7wb5vp5o".into(),
        kind: zeron_proto::BackgroundTaskKind::Shell,
        command: "sleep 300 && echo done".into(),
        started_at: chrono::Utc::now(),
        description: None,
        output_path: None,
    }]
}

/// A parked run can open its own turn (a finished background shell); interrupting it loses that turn.
/// Its background work survives an in-place compaction, so the compaction does not wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_compaction_queues_into_the_parked_run() {
    let tmp = tempfile::tempdir().unwrap();
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), true));
    harness.in_place.store(true, Ordering::SeqCst);
    *harness.background.lock().unwrap() = sleeping_shell();
    let core = engine_with_one_turn_by(tmp.path(), harness.clone()).await;
    remind_at(&core, 150_000);

    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "focus": "keep the plan", "continueWith": "go on" }),
        )
        .await
        .expect("request compact");
    wait_for(
        || entries(&core).iter().any(|e| e.role == MessageRole::System),
        "the boundary entry",
    )
    .await;
    assert_eq!(requests.lock().unwrap().len(), 1, "no second process");
    let mailbox = || harness.mailbox.lock().unwrap().clone();
    assert_eq!(mailbox()[0], "/compact keep the plan");

    wait_for(
        || {
            entries(&core)
                .iter()
                .any(|e| e.role == MessageRole::Assistant && entry_text(e).starts_with("ack: go on"))
        },
        "the follow-up's reply",
    )
    .await;
    assert_eq!(mailbox()[0], "/compact keep the plan");
    assert!(mailbox()[1].starts_with("go on\n\n<system-reminder>"), "{:?}", mailbox());
    let entries = entries(&core);
    assert_eq!(entries.len(), 5, "{entries:#?}");
    let boundaries: Vec<String> = entries
        .iter()
        .filter(|e| e.role == MessageRole::System)
        .map(entry_text)
        .collect();
    assert_eq!(boundaries, ["Agent compacted · 22.8k → 2.3k tokens"]);
    assert!(
        entries
            .iter()
            .all(|entry| entry.status != Some(MessageStatus::Aborted)),
        "{entries:#?}"
    );
    assert_eq!(
        core.sessions
            .session_status(CHAT)
            .and_then(|s| s.compact_plan),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_that_would_restart_over_background_work_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), true));
    harness.shells.store(1, Ordering::SeqCst);
    let core = engine_with_one_turn_by(tmp.path(), harness.clone()).await;
    let refused = zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "continueWith": "go on" }),
        )
        .await
        .expect_err("refused");
    assert!(refused.to_string().contains("background work"), "{refused}");
    assert_eq!(
        core.sessions
            .session_status(CHAT)
            .and_then(|s| s.compact_plan),
        None
    );
    let refused = core.sessions.compact(CHAT, None).await.expect_err("refused");
    assert!(refused.to_string().contains("background work"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_for_a_changed_setting_says_what_background_work_it_ended() {
    let tmp = tempfile::tempdir().unwrap();
    let requests: Arc<Mutex<Vec<RunRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let harness = Arc::new(TestHarness::new(requests.clone(), true));
    *harness.background.lock().unwrap() = sleeping_shell();
    let core = engine_with_one_turn_by(tmp.path(), harness.clone()).await;
    wait_for(
        || {
            core.sessions
                .session_status(CHAT)
                .is_some_and(|s| s.background_tasks.len() == 1)
        },
        "the shell on the session",
    )
    .await;
    let mut run = run_payload("msg-2", &tmp.path().to_string_lossy());
    if let SessionCommandPayload::Run { request, .. } = &mut run {
        request.plan = true;
    }
    core.doc_host
        .queue_command(CHAT, run)
        .expect("queue second run");
    wait_for(|| requests.lock().unwrap().len() == 2, "the replacing run").await;
    let prompt = requests.lock().unwrap()[1].prompt.clone();
    assert!(
        prompt.contains("Zeron restarted your process")
            && prompt.contains("1 background process (sleep 300 && echo done)"),
        "{prompt}"
    );
    let entries = entries(&core);
    assert!(
        entries.iter().any(|e| e.role == MessageRole::System
            && entry_text(e).starts_with("Restarting the agent ended its background work")),
        "{entries:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_auto_continue_keeps_its_caption() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, _requests) = engine_with_one_turn_on(tmp.path(), true).await;
    let (_release, gate) = tokio::sync::oneshot::channel::<()>();
    *harness.gate.lock().unwrap() = Some(gate);
    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue second run");
    wait_for(|| core.sessions.turn_in_flight(CHAT), "second turn starts").await;

    let last_user = core.doc_host.last_user_entry(CHAT).unwrap();
    assert!(
        core.doc_host
            .queue_auto_continue(CHAT, "go on", last_user.as_deref(), || true)
            .await
            .expect("queue auto-continue")
    );
    let row = core.doc_host.open(CHAT).unwrap().doc().read_queue().unwrap()[0].id.clone();
    assert!(core.doc_host.steer_queued_now(CHAT, &row).await.expect("steer"));
    core.doc_host
        .queue_command(CHAT, SessionCommandPayload::Interrupt { teardown: false })
        .expect("stop");
    wait_for(|| !core.sessions.turn_in_flight(CHAT), "the turn stops").await;

    let queued = core.doc_host.open(CHAT).unwrap().doc().read_queue().unwrap();
    assert_eq!(
        queued.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        [row.as_str()],
        "the Stop holds it in the queue"
    );
    assert_eq!(queued[0].from_chat_id.as_deref(), Some(CHAT));
    assert!(!entries(&core).iter().any(|e| e.id == row), "not in the transcript unrun");

    assert!(core.doc_host.send_queued_now(CHAT, &row).await.expect("send it now"));
    wait_for(|| entries(&core).iter().any(|e| e.id == row), "the sent row's entry").await;
    let entry = entries(&core).into_iter().find(|e| e.id == row).unwrap();
    assert_eq!(entry.from_chat_id.as_deref(), Some(CHAT));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_cancels_the_agents_queued_compaction() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, requests) = engine_with_one_turn(tmp.path()).await;
    let (_release, gate) = tokio::sync::oneshot::channel::<()>();
    *harness.gate.lock().unwrap() = Some(gate);
    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue second run");
    wait_for(|| requests.lock().unwrap().len() == 2, "second turn starts").await;
    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::REQUEST_COMPACT,
            serde_json::json!({ "chatId": CHAT, "continueWith": "go on" }),
        )
        .await
        .expect("request compact");
    core.doc_host
        .queue_command(CHAT, SessionCommandPayload::Interrupt { teardown: false })
        .expect("stop");
    wait_for(|| !core.sessions.turn_in_flight(CHAT), "the turn stops").await;
    assert_eq!(
        core.sessions
            .session_status(CHAT)
            .and_then(|s| s.compact_plan),
        None
    );
    core.doc_host
        .queue_command(CHAT, run_payload("msg-3", &tmp.path().to_string_lossy()))
        .expect("queue third run");
    wait_for(|| requests.lock().unwrap().len() == 3, "the next message").await;
    wait_for(|| !core.sessions.turn_in_flight(CHAT), "its turn settles").await;
    let prompt = requests.lock().unwrap()[2].prompt.clone();
    assert!(
        prompt.contains("Your queued compaction was cancelled: this turn was stopped before it ran.")
            && prompt.contains("Its continueWith was: go on"),
        "{prompt}"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(requests.lock().unwrap().len(), 3, "no continueWith ran after the stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_turn_is_reminded_once_at_each_ask_stop() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, _requests) = engine_with_one_turn(tmp.path()).await;
    let usage = |tokens: u64| {
        core.doc_host
            .open(CHAT)
            .unwrap()
            .doc()
            .update_context_usage(Some(tokens), Some(1_000_000))
            .unwrap()
    };
    usage(900_000);
    assert_eq!(
        core.sessions.mid_turn_nudge(CHAT),
        None,
        "without an ask point the CLI's own compaction is left to the PreCompact keep-list"
    );
    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::MUTATE,
            serde_json::json!({
                "op": "setChatConfig",
                "chatId": CHAT,
                "config": {
                    "harness": "mock",
                    "model": null,
                    "reasoning": null,
                    "modelOptions": { "askAt": "300k" },
                    "sandbox": "workspace-write",
                },
            }),
        )
        .await
        .expect("setChatConfig");
    let asked = "This chat has reached the point where it decides whether to carry its history further. If the step you just finished closes a piece of work and the rest needs only its conclusions, call compact with continueWith naming the remaining steps and end your turn. Otherwise keep going: nothing else is needed.";
    usage(266_000);
    assert_eq!(core.sessions.mid_turn_nudge(CHAT), None, "below the ask point");
    usage(270_000);
    assert_eq!(core.sessions.mid_turn_nudge(CHAT).as_deref(), Some(asked));
    assert_eq!(core.sessions.mid_turn_nudge(CHAT), None, "once per stop");
    usage(380_000);
    assert_eq!(
        core.sessions.mid_turn_nudge(CHAT).as_deref(),
        Some(asked),
        "going on extends to the next stop, 367K"
    );
    let asks = || core.doc_host.open(CHAT).unwrap().doc().context_asks().iter().map(|ask| ask.stop).collect::<Vec<_>>();
    assert_eq!(asks(), [267_000, 367_000], "each stop reached is on the chat's record");
    usage(120_000);
    assert_eq!(core.sessions.mid_turn_nudge(CHAT), None);
    assert!(asks().is_empty(), "a compaction clears the record");
    usage(270_000);
    assert_eq!(
        core.sessions.mid_turn_nudge(CHAT).as_deref(),
        Some(asked),
        "a compaction starts the stops over"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_compaction_is_told_the_last_message() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, _requests) = engine_with_one_turn(tmp.path()).await;
    let note = core.sessions.pre_compact_note(CHAT).expect("a chat with a message");
    assert!(
        note.starts_with("Keep in the summary:\n- The person's last message, word for word: hello"),
        "{note}"
    );
    let after = core.sessions.compacted_note(CHAT).expect("a chat with a message");
    assert!(
        after.starts_with("This chat's context was just compacted")
            && after.contains("word for word up to each cut:\n  - hello")
            && after.len() < 10_000,
        "{after}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filling_context_nudges_the_agent_on_every_message() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, requests) = engine_with_one_turn(tmp.path()).await;
    let missions = |missions: bool| {
        core.registry
            .set_compaction_settings(CompactionSettings {
                nudge_tokens: 20_000,
                missions,
                ..Default::default()
            })
            .unwrap();
    };
    missions(false);
    let cwd = tmp.path().to_string_lossy().to_string();
    let send_text = async |id: &str, text: &str| {
        let before = requests.lock().unwrap().len();
        let mut payload = run_payload(id, &cwd);
        if let SessionCommandPayload::Run { request, .. } = &mut payload {
            request.prompt = text.into();
        }
        core.doc_host
            .queue_command(CHAT, payload)
            .expect("queue run");
        wait_for(
            || requests.lock().unwrap().len() == before + 1,
            "run starts",
        )
        .await;
        wait_for(|| !core.sessions.turn_in_flight(CHAT), "run settles").await;
        requests.lock().unwrap().last().unwrap().prompt.clone()
    };
    let send = async |id: &str| send_text(id, "hello").await;
    let nudged = "hello\n\n<system-reminder>\nThis chat is long. Before answering, decide what this message's work needs from the chat so far: the conversation itself, or only what it concluded. The conversation, as with any follow-up question or change to what was just done: do not compact. Only the conclusions, as with a new task or topic or the next stage after a finished one, and the current work is finished: call compact first, with the message as continueWith and those conclusions in focus, and do nothing else this turn; it runs after the turn ends. Unsure: do not compact. New task or topic that does not need this chat, and the current work is unfinished: do not do it here and do not compact. If it can be briefed in full and only its result matters, call create_chat and report the result here. If the person will have to steer it, call create_thread with what it needs to know and say here where it went.\n</system-reminder>";
    assert_eq!(
        send("msg-2").await,
        nudged,
        "a plain chat ignores the missions switch"
    );
    assert_eq!(
        send("msg-3").await,
        nudged,
        "the reminder repeats until the chat compacts"
    );
    let picked = zeron_proto::invocation::Invocation::Command {
        name: "config".into(),
    }
    .link();
    assert!(
        !send_text("msg-3b", &picked)
            .await
            .contains("<system-reminder>"),
        "a command picked from the list goes without the reminder"
    );
    harness.can_compact.store(false, Ordering::SeqCst);
    assert_eq!(
        send("msg-4").await,
        "hello",
        "no reminder when the harness cannot compact"
    );
    harness.can_compact.store(true, Ordering::SeqCst);
    core.registry.set_tool_settings(ToolSettings {
        disabled_tools: vec!["create_thread".into()],
        ..Default::default()
    });
    assert_eq!(
        send("msg-4b").await,
        "hello\n\n<system-reminder>\nThis chat is long. Before answering, decide what this message's work needs from the chat so far: the conversation itself, or only what it concluded. The conversation, as with any follow-up question or change to what was just done: do not compact. Only the conclusions, as with a new task or topic or the next stage after a finished one: call compact first, with the message as continueWith and those conclusions in focus, and do nothing else this turn; it runs after the turn ends. Unsure: do not compact.\n</system-reminder>",
        "without create_thread the reminder offers only compact"
    );
    core.registry.set_tool_settings(ToolSettings::default());

    core.workspace
        .set_chat_plan(CHAT, Some(&ChatPlan::default()), false)
        .unwrap();
    let watched = |plan: bool| {
        let chats = core.workspace.watch_chats();
        let steps = core.workspace.watch_task_steps();
        move || {
            let lead = chats
                .borrow()
                .iter()
                .any(|c| c.id == CHAT && c.plan.is_some());
            let step = steps
                .borrow()
                .iter()
                .any(|s| s.chat_id.as_deref() == Some(CHAT));
            (lead, step) == (plan, !plan)
        }
    };
    wait_for(watched(true), "the chat leads a mission").await;
    assert_eq!(
        send("msg-5").await,
        "hello",
        "missions off: a lead is left alone"
    );
    missions(true);
    assert_eq!(
        send("msg-6").await,
        nudged,
        "missions on: a lead follows the same rule"
    );

    missions(false);
    core.workspace.set_chat_plan(CHAT, None, false).unwrap();
    core.workspace
        .create_chat_from("lead-x", None, Some(&core.device_id), None, None, None)
        .unwrap();
    let step: TaskStep = serde_json::from_value(serde_json::json!({
        "id": "step-1", "ownerChatId": "lead-x", "title": "Step", "chatId": CHAT,
    }))
    .unwrap();
    core.workspace.create_task_step(&step).unwrap();
    wait_for(watched(false), "the chat runs a step").await;
    assert_eq!(
        send("msg-7").await,
        "hello",
        "missions off: a step thread is left alone"
    );

    let typed: Vec<String> = entries(&core)
        .iter()
        .filter(|e| e.role == MessageRole::User)
        .map(entry_text)
        .collect();
    let mut written = vec!["hello".to_string(); 8];
    written.insert(3, picked);
    assert_eq!(typed, written, "the transcript keeps what was typed");
}

fn remind_at(core: &EngineCore, nudge_tokens: u64) {
    core.registry
        .set_compaction_settings(CompactionSettings {
            nudge_tokens,
            ..Default::default()
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_switch_hands_over_instead_of_compacting() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, requests) = engine_with_one_turn(tmp.path()).await;
    core.sessions.switch_harness(CHAT).await.expect("switch");
    let outcome = core.sessions.compact(CHAT, None).await.expect("compaction");
    assert!(!outcome.compacted);
    assert_eq!(requests.lock().unwrap().len(), 1, "no compaction run");

    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue run");
    wait_for(|| requests.lock().unwrap().len() == 2, "the message runs").await;
    let next = requests.lock().unwrap()[1].clone();
    assert_eq!(next.resume, None, "the new harness's own session");
    assert!(
        next.prompt.starts_with("<provider_switch>"),
        "{}",
        next.prompt
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_compaction_is_refused_while_one_is_pending() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, _requests) = engine_with_one_turn(tmp.path()).await;

    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    let first = {
        let sessions = core.sessions.clone();
        tokio::spawn(async move { sessions.compact(CHAT, None).await })
    };
    wait_for(|| core.sessions.turn_in_flight(CHAT), "compaction starts").await;

    let err = core
        .sessions
        .compact(CHAT, None)
        .await
        .expect_err("second compaction refused");
    assert_eq!(
        err.to_string(),
        "Context compaction is already in progress."
    );

    let _ = release.send(());
    assert!(first.await.unwrap().expect("first compaction").compacted);
    assert_eq!(entries(&core).len(), 3, "only the one boundary entry");
}

#[tokio::test(flavor = "multi_thread")]
async fn compaction_is_refused_while_a_run_is_live() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, _requests) = engine_with_one_turn(tmp.path()).await;

    let (release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    core.doc_host
        .queue_command(CHAT, run_payload("msg-2", &tmp.path().to_string_lossy()))
        .expect("queue second run");
    wait_for(|| core.sessions.turn_in_flight(CHAT), "second turn starts").await;

    let err = core
        .sessions
        .compact(CHAT, None)
        .await
        .expect_err("compaction refused on a busy chat");
    assert_eq!(err.to_string(), "Chat is busy");

    let _ = release.send(());
    wait_for(
        || !core.sessions.turn_in_flight(CHAT),
        "second turn settles",
    )
    .await;
    assert!(
        entries(&core)
            .iter()
            .all(|entry| entry.role != MessageRole::System),
        "a refused compaction writes nothing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_compaction_run_without_a_boundary_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, _requests) = engine_with_one_turn(tmp.path()).await;
    harness.compacts.store(false, Ordering::SeqCst);

    let before = entries(&core);
    let outcome = core
        .sessions
        .compact(CHAT, Some("  auth  ".into()))
        .await
        .expect("compaction run completes");
    assert!(!outcome.compacted);
    assert_eq!(
        outcome.message.as_deref(),
        Some("Not enough messages to compact.")
    );
    assert_eq!(entries(&core), before, "the doc is untouched");
    let usage = core.doc_host.open(CHAT).unwrap().doc().context_usage();
    assert_eq!(usage.and_then(|u| u.tokens), Some(22_762), "meter intact");
}

#[tokio::test(flavor = "multi_thread")]
async fn focus_rides_the_command_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, requests) = engine_with_one_turn(tmp.path()).await;
    core.sessions
        .compact(CHAT, Some(" focus on auth ".into()))
        .await
        .expect("compaction");
    assert_eq!(
        requests.lock().unwrap().last().unwrap().prompt,
        "/compact focus on auth"
    );
}

/// The production shape: a completed turn on a steerable harness parks its
/// warm child in the chat's run slot for 30 minutes. Because this harness's
/// stream only ends when its interrupt token fires, nothing but the
/// compaction's own retirement of that parked run can free the slot.
#[tokio::test(flavor = "multi_thread")]
async fn compaction_retires_a_parked_warm_child_and_resumes_its_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, _harness, requests) = engine_with_one_turn_on(tmp.path(), true).await;
    assert_eq!(
        requests.lock().unwrap().len(),
        1,
        "turn one parked, not ended"
    );

    let outcome = core.sessions.compact(CHAT, None).await.expect("compaction");
    assert!(outcome.compacted);

    let compaction_request = requests.lock().unwrap().last().cloned().expect("recorded");
    assert_eq!(compaction_request.prompt, "/compact");
    assert_eq!(compaction_request.resume.as_deref(), Some("sess-compact"));

    // Retiring the parked child is a clean end: nothing aborted, nothing errored.
    let after = entries(&core);
    assert!(
        after
            .iter()
            .all(|entry| entry.status != Some(MessageStatus::Aborted)),
        "{after:#?}"
    );
    assert!(
        after
            .iter()
            .flat_map(|entry| &entry.parts)
            .all(|part| !matches!(part, MessagePart::Error { .. })),
        "{after:#?}"
    );
    assert_eq!(
        after
            .iter()
            .filter(|entry| entry.role == MessageRole::System)
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_compaction_releases_its_run_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, harness, _requests) = engine_with_one_turn(tmp.path()).await;
    let (_release, gate) = tokio::sync::oneshot::channel();
    *harness.gate.lock().unwrap() = Some(gate);
    let sessions = core.sessions.clone();
    let compact = tokio::spawn(async move { sessions.compact(CHAT, None).await });
    wait_for(|| core.sessions.turn_in_flight(CHAT), "compaction starts").await;
    compact.abort();
    assert!(compact.await.unwrap_err().is_cancelled());
    assert!(!core.sessions.turn_in_flight(CHAT));
    assert!(core.sessions.compact(CHAT, None).await.unwrap().compacted);
}
