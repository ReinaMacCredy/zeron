//! Thread tools (peer chats, d25): a message from one chat lands on another
//! as a queued row tagged with its origin, opens a turn on an idle peer,
//! waits on a working one, and reaches the transcript with its provenance.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;

use zeron_doc::{
    CommandBasedOn, MessageRole, SessionCommandEntry, SessionCommandPayload, SessionCommandStatus,
};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, Compaction, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SandboxLevel,
    SessionStatus, SteeringMode, ToolCall,
};

/// Answers every prompt after `step_delay`, recording what it was asked and,
/// when steerable, what reached its mid-turn mailbox.
struct RecordingHarness {
    id: HarnessId,
    prompts: Arc<Mutex<Vec<String>>>,
    attachments: Arc<Mutex<Vec<(String, Vec<String>)>>>,
    steers: Arc<Mutex<Vec<String>>>,
    steerable: bool,
    step_delay: Duration,
    reply: &'static str,
}

#[async_trait]
impl Harness for RecordingHarness {
    fn id(&self) -> HarnessId {
        self.id
    }
    fn display_name(&self) -> &str {
        "Recording"
    }
    fn supports_steering(&self) -> bool {
        self.steerable
    }
    fn steering_mode(&self) -> SteeringMode {
        if self.steerable {
            SteeringMode::StepBoundary
        } else {
            SteeringMode::TurnBoundary
        }
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    fn compaction(&self) -> Compaction {
        Compaction::SlashText("/compact".into())
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        mut controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.prompts.lock().unwrap().push(request.prompt.clone());
        self.attachments
            .lock()
            .unwrap()
            .push((request.prompt.clone(), request.attachments.clone()));
        let interrupt = controls.interrupt.clone();
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<AgentEvent, HarnessError>>(8);
        let steers = self.steers.clone();
        let confirm = tx.clone();
        let ended = Arc::new(tokio::sync::Mutex::new(false));
        let steer_ended = ended.clone();
        tokio::spawn(async move {
            while let Some(message) = controls.steering.recv().await {
                steers.lock().unwrap().push(message.prompt);
                let ended = steer_ended.lock().await;
                // A real harness confirms the fold; without it the engine
                // treats the steer as lost and re-runs it at turn end.
                let _ = confirm
                    .send(Ok(AgentEvent::Steered {
                        assistant_message_id: Some("a-rec".into()),
                        next_assistant_message_id: Some("a-rec-2".into()),
                    }))
                    .await;
                // A steer that lands after Done opens a new turn, which a real harness ends with its own Done.
                if *ended {
                    let _ = confirm
                        .send(Ok(AgentEvent::Done {
                            status: DoneStatus::Completed,
                            result: None,
                            error: None,
                            session_id: Some("hs-rec".into()),
                        }))
                        .await;
                }
            }
        });
        // Both agents of a compare hold; a retry, asked third, runs.
        let holds = request.prompt.contains("HOLD UNTIL STOPPED")
            && self.prompts.lock().unwrap().iter().filter(|p| p.contains("HOLD UNTIL STOPPED")).count() <= 2;
        let delay = if holds { Duration::from_secs(600) } else { self.step_delay };
        let limited = self.id == HarnessId::Codex
            && (request.prompt.contains("LIMIT ME") || request.prompt.contains("LIMIT SOON"));
        let resets_in = if request.prompt.contains("LIMIT SOON") {
            5 * 60_000
        } else {
            3_600_000
        };
        let compacting = request.prompt.starts_with("/compact");
        let uses_tools = request.prompt.ends_with("USE TOOLS");
        let reply = if request.prompt.contains("FOLLOW-UP") {
            "Because the handle outlives the request."
        } else {
            self.reply
        };
        tokio::spawn(async move {
            let script = vec![
                AgentEvent::SessionStarted {
                    harness: HarnessId::Mock,
                    model: "rec-1".into(),
                    tools: vec![],
                    cwd: "/tmp".into(),
                    session_id: "hs-rec".into(),
                    assistant_message_id: "a-rec".into(),
                },
                AgentEvent::TextDelta { text: reply.into() },
                AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: Some("hs-rec".into()),
                },
            ];
            let script = if uses_tools {
                let tool = |id: &str, call: ToolCall, output: &str| {
                    [
                        AgentEvent::ToolCall { id: id.into(), call },
                        AgentEvent::ToolResult {
                            id: id.into(),
                            is_error: false,
                            output: Some(output.into()),
                            diff: None,
                            preview_paths: Vec::new(),
                            image_payloads: Vec::new(),
                            exit_code: None,
                        },
                    ]
                };
                let typed = ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "computer_type_text".into(),
                    input: None,
                };
                let read = ToolCall::ReadFile { path: "calc.py".into() };
                let mut with = vec![script[0].clone()];
                with.extend(tool("typed", typed, "hunter2"));
                with.extend(tool("read", read, "return a - b"));
                with.extend_from_slice(&script[1..]);
                with
            } else if compacting {
                vec![
                    script[0].clone(),
                    AgentEvent::Compacted {
                        pre_tokens: Some(20_000),
                        post_tokens: Some(2_000),
                    },
                    script[2].clone(),
                ]
            } else if limited {
                let resets_at = chrono::Utc::now().timestamp_millis() + resets_in;
                vec![
                    script[0].clone(),
                    AgentEvent::Error {
                        message: "Codex usage limit reached".into(),
                    },
                    AgentEvent::UsageLimit {
                        resets_at: Some(resets_at),
                        model: None,
                    },
                    AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: Some("Codex usage limit reached".into()),
                        session_id: Some("hs-rec".into()),
                    },
                ]
            } else {
                script
            };
            for event in script {
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    () = interrupt.cancelled() => {
                        let _ = tx
                            .send(Ok(AgentEvent::Done {
                                status: DoneStatus::Interrupted,
                                result: None,
                                error: None,
                                session_id: Some("hs-rec".into()),
                            }))
                            .await;
                        return;
                    }
                }
                let mut ended = ended.lock().await;
                let done = matches!(event, AgentEvent::Done { .. });
                if tx.send(Ok(event)).await.is_err() {
                    return;
                }
                *ended = done;
            }
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

struct Rig {
    core: EngineCore,
    prompts: Arc<Mutex<Vec<String>>>,
    attachments: Arc<Mutex<Vec<(String, Vec<String>)>>>,
    steers: Arc<Mutex<Vec<String>>>,
    _dir: tempfile::TempDir,
}

fn rig(step_delay: Duration) -> Rig {
    rig_with(step_delay, false)
}

fn rig_with(step_delay: Duration, steerable: bool) -> Rig {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let steers = Arc::new(Mutex::new(Vec::new()));
    let attachments = Arc::new(Mutex::new(Vec::new()));
    let rig = rig_on(Arc::new(RecordingHarness {
        id: HarnessId::Mock,
        prompts: prompts.clone(),
        attachments: attachments.clone(),
        steers: steers.clone(),
        steerable,
        step_delay,
        reply: "noted",
    }));
    Rig {
        prompts,
        steers,
        attachments,
        ..rig
    }
}

fn rig_on(harness: Arc<dyn Harness>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("device-id"), "dev-a").unwrap();
    let registry = HarnessRegistry::new();
    registry.register(harness);
    let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
        .expect("engine core assembles");
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    core.workspace
        .create_space("space-tt", "dev-a", &project.to_string_lossy(), None, false)
        .expect("space");
    core.workspace
        .create_chat("lead", Some("space-tt"), None, None, None)
        .expect("lead chat");
    Rig {
        core,
        prompts: Arc::default(),
        attachments: Arc::default(),
        steers: Arc::default(),
        _dir: dir,
    }
}

async fn wait_for<F>(mut predicate: F, what: &str)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn entries(core: &EngineCore, chat_id: &str) -> Vec<zeron_doc::SessionMessageEntry> {
    core.doc_host
        .open(chat_id)
        .expect("open chat")
        .doc()
        .read_entries()
        .unwrap_or_default()
}

fn queue_len(core: &EngineCore, chat_id: &str) -> usize {
    core.doc_host
        .open(chat_id)
        .expect("open chat")
        .doc()
        .read_queue()
        .map(|q| q.len())
        .unwrap_or(0)
}

fn idle(core: &EngineCore, chat_id: &str) -> bool {
    core.sessions
        .session_status(chat_id)
        .is_some_and(|s| s.status == SessionStatus::Idle)
}

fn working(core: &EngineCore, chat_id: &str) -> bool {
    core.sessions
        .session_status(chat_id)
        .is_some_and(|s| s.status == SessionStatus::Working)
}

/// A person's own run on `chat_id`, the way a viewport queues it.
fn queue_human_run(core: &EngineCore, chat_id: &str, command_id: &str, message_id: &str) {
    queue_run(core, chat_id, command_id, message_id, "human prompt");
}

fn queue_run(core: &EngineCore, chat_id: &str, command_id: &str, message_id: &str, prompt: &str) {
    let handle = core.doc_host.open(chat_id).expect("open chat");
    handle
        .doc()
        .queue_command(&SessionCommandEntry {
            id: command_id.into(),
            payload: SessionCommandPayload::Run {
                request: RunRequest {
                    code_mode: false,
                    zeron_mcp_only: false,
                    prompt: prompt.into(),
                    harness: None,
                    model: None,
                    reasoning: None,
                    model_options: Default::default(),
                    cwd: "/tmp".into(),
                    sandbox: SandboxLevel::WorkspaceWrite,
                    access: zeron_proto::AccessMode::FullAccess,
                    plan: false,
                    auto_approve: true,
                    attachments: Vec::new(),
                    worktree: None,
                    branch: None,
                    resume: None,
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
            },
            issued_by: "viewer".into(),
            issued_at: chrono::Utc::now().timestamp_millis(),
            based_on: None::<CommandBasedOn>,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        })
        .expect("queue command");
}

#[tokio::test]
async fn create_thread_opens_a_peer_whose_first_turn_is_a_message_from_its_creator() {
    let rig = rig(Duration::from_millis(10));
    let peer = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "write the login tests",
            Some("Login tests"),
            None,
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .expect("create thread");
    // Drained before the call returned: the creator's very next wait_threads
    // sees a Working (or already finished) peer, never a not-yet-started one.
    assert!(
        rig.core.sessions.session_status(&peer).is_some(),
        "the peer's first turn was dispatched synchronously"
    );

    let row = rig.core.workspace.chat(&peer).unwrap().expect("peer row");
    assert_eq!(row.created_by_chat_id.as_deref(), Some("lead"));
    assert_eq!(row.title.as_deref(), Some("Login tests"));
    assert_eq!(row.space_id.as_deref(), Some("space-tt"));
    assert_eq!(row.sidechat_source_chat_id, None);

    wait_for(
        || entries(&rig.core, &peer).len() >= 2 && idle(&rig.core, &peer),
        "the peer's first turn",
    )
    .await;
    let first = &entries(&rig.core, &peer)[0];
    assert_eq!(first.role, MessageRole::User);
    assert_eq!(first.from_chat_id.as_deref(), Some("lead"));
    assert_eq!(
        first.parts,
        vec![zeron_doc::MessagePart::Text {
            id: "t0".into(),
            text: "write the login tests".into()
        }],
        "the transcript keeps the raw text; framing is for the harness only"
    );
    let prompts = rig.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].starts_with("[Message from thread lead.")
            && prompts[0].contains("send_message_to_thread (threadId lead)"),
        "{}",
        prompts[0]
    );
    assert!(prompts[0].ends_with("write the login tests"));
    assert_eq!(queue_len(&rig.core, &peer), 0);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn create_thread_picks_the_peers_run_settings_and_copies_the_creators_otherwise() {
    let rig = rig(Duration::from_millis(1));
    let creators = zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: Some("rec-1".into()),
        reasoning: Some(ReasoningLevel::High),
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::ReadOnly,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::AutoAcceptEdits,
        plan: false,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        mission: None,
        tandem: None,
    };
    rig.core
        .workspace
        .create_chat(
            "picky",
            Some("space-tt"),
            None,
            Some(creators.clone()),
            None,
        )
        .unwrap();
    let config_of = |chat_id: &str| rig.core.workspace.chat(chat_id).unwrap().unwrap().config;

    let chosen = rig
        .core
        .doc_host
        .create_thread(
            "picky",
            "task",
            None,
            Some(HarnessId::Mock),
            Some(" rec-2 "),
            Some(ReasoningLevel::Low),
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        config_of(&chosen),
        Some(zeron_proto::ChatConfig {
            model: Some("rec-2".into()),
            reasoning: Some(ReasoningLevel::Low),
            ..creators.clone()
        }),
        "the picks land on the row; sandbox and permissions stay the creator's"
    );

    let copied = rig
        .core
        .doc_host
        .create_thread(
            "picky",
            "task",
            None,
            None,
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(config_of(&copied), Some(creators.clone()));

    // Switching harness drops the inherited model (it names a model of the
    // old harness) but keeps the reasoning level, Zeron's own ladder.
    let switched = rig
        .core
        .doc_host
        .create_thread(
            "picky",
            "task",
            None,
            Some(HarnessId::Codex),
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        config_of(&switched),
        Some(zeron_proto::ChatConfig {
            harness: HarnessId::Codex,
            model: None,
            ..creators.clone()
        })
    );
    let switched_with_model = rig
        .core
        .doc_host
        .create_thread(
            "picky",
            "task",
            None,
            Some(HarnessId::Codex),
            Some("gpt-5.6-luna"),
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        config_of(&switched_with_model).and_then(|c| c.model),
        Some("gpt-5.6-luna".into())
    );

    // A creator without a config row of its own: the pick still lands, on
    // the engine's default harness.
    let from_bare = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "task",
            None,
            None,
            Some("rec-3"),
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let config = config_of(&from_bare).expect("a config row");
    assert_eq!(config.harness, HarnessId::Mock);
    assert_eq!(config.model.as_deref(), Some("rec-3"));
    assert_eq!(config.reasoning, None);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn create_thread_never_copies_the_creators_profile_and_applies_the_one_asked_for() {
    let rig = rig(Duration::from_millis(1));
    let options = |speed: &str| {
        serde_json::json!({ "speed": speed })
            .as_object()
            .cloned()
            .unwrap()
    };
    let creators = zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: Some("rec-1".into()),
        reasoning: Some(ReasoningLevel::High),
        unrecognized_reasoning: None,
        model_options: options("fast"),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::AutoAcceptEdits,
        plan: false,
        instructions: "Coordinate only.".into(),
        profile_id: Some("orchestrator".into()),
        instance_id: None,
        disabled_tools: vec!["mcp__xcode".into()],
        mission: None,
        tandem: None,
    };
    rig.core
        .workspace
        .create_chat(
            "orchestrating",
            Some("space-tt"),
            None,
            Some(creators.clone()),
            None,
        )
        .unwrap();
    let config_of = |chat_id: &str| rig.core.workspace.chat(chat_id).unwrap().unwrap().config;
    let create = |profile: zeron_engine::doc_host::ProfileParams| {
        let core = &rig.core;
        async move {
            core.doc_host
                .create_thread(
                    "orchestrating",
                    "task",
                    None,
                    None,
                    None,
                    None,
                    &profile,
                    None,
                    None,
                    Default::default(),
                )
                .await
        }
    };

    let plain = create(Default::default()).await.unwrap();
    assert_eq!(
        config_of(&plain),
        Some(zeron_proto::ChatConfig {
            instructions: String::new(),
            profile_id: None,
            ..creators.clone()
        }),
        "run settings, mode, options and tool set carry over; the profile does not"
    );

    let reviewer = create(zeron_engine::doc_host::ProfileParams {
        access: Some(zeron_proto::AccessMode::Supervised),
        model_options: Some(options("slow")),
        context: None,
        instructions: Some("Review only.".into()),
        profile_id: Some("reviewer".into()),
        disabled_tools: vec!["WebFetch".into()],
    })
    .await
    .unwrap();
    assert_eq!(
        config_of(&reviewer),
        Some(zeron_proto::ChatConfig {
            model_options: options("slow"),
            access: zeron_proto::AccessMode::Supervised,
            instructions: "Review only.".into(),
            profile_id: Some("reviewer".into()),
            disabled_tools: vec!["mcp__xcode".into(), "WebFetch".into()],
            ..creators.clone()
        })
    );

    let wider = create(zeron_engine::doc_host::ProfileParams {
        access: Some(zeron_proto::AccessMode::FullAccess),
        profile_id: Some("builder".into()),
        ..Default::default()
    })
    .await
    .expect_err("a profile may not widen the creator's mode");
    assert!(
        wider.to_string().contains("permission_escalation_denied"),
        "{wider}"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn create_thread_can_open_in_another_project_on_the_device_or_an_existing_folder() {
    let rig = rig(Duration::from_millis(1));
    let other = tempfile::tempdir().unwrap();
    let other_path = other.path().to_str().unwrap().to_string();
    rig.core
        .workspace
        .create_space("space-other", "dev-a", &other_path, None, false)
        .unwrap();
    rig.core
        .workspace
        .create_space("space-far", "dev-b", "/tmp", None, false)
        .unwrap();
    let row = |chat_id: &str| rig.core.workspace.chat(chat_id).unwrap().unwrap();

    let moved = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "task",
            None,
            None,
            None,
            None,
            &Default::default(),
            Some("space-other"),
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let moved = row(&moved);
    assert_eq!(moved.space_id.as_deref(), Some("space-other"));
    assert_eq!(moved.cwd.as_deref(), Some(other_path.as_str()));
    assert_eq!(moved.device_id, "dev-a");

    let nested = other.path().join("wt");
    std::fs::create_dir(&nested).unwrap();
    let pinned = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "task",
            None,
            None,
            None,
            None,
            &Default::default(),
            None,
            nested.to_str(),
            Default::default(),
        )
        .await
        .unwrap();
    let pinned = row(&pinned);
    assert_eq!(pinned.space_id.as_deref(), Some("space-tt"));
    assert_eq!(pinned.cwd.as_deref(), nested.to_str());
    assert_eq!(pinned.config, None, "no pick, no config row");

    for (space, cwd, expected) in [
        (Some("space-far"), None, "same device"),
        (Some("nope"), None, "no such project: nope"),
        (None, Some("/definitely/not/here"), "is not a directory"),
    ] {
        let err = rig
            .core
            .doc_host
            .create_thread(
                "lead",
                "task",
                None,
                None,
                None,
                None,
                &Default::default(),
                space,
                cwd,
                Default::default(),
            )
            .await
            .expect_err(expected);
        assert!(err.to_string().contains(expected), "{err}");
    }
    rig.core.shutdown().await;
}

#[tokio::test]
async fn self_and_cross_device_sends_are_refused_but_a_cross_project_send_is_delivered() {
    let rig = rig(Duration::from_millis(10));
    let err = rig
        .core
        .doc_host
        .queue_thread_message("lead", Some("lead"), "hi")
        .await
        .expect_err("self-send");
    assert!(err.to_string().contains("cannot message itself"), "{err}");

    rig.core
        .workspace
        .create_chat("remote", Some("space-tt"), None, None, None)
        .unwrap();
    rig.core.workspace.set_chat_host("remote", "dev-b").unwrap();
    let err = rig
        .core
        .doc_host
        .queue_thread_message("remote", Some("lead"), "hi")
        .await
        .expect_err("cross-device send");
    assert!(err.to_string().contains("same device"), "{err}");
    let err = rig
        .core
        .doc_host
        .queue_thread_message("nope", Some("lead"), "hi")
        .await
        .expect_err("unknown target");
    assert!(err.to_string().contains("no such chat: nope"), "{err}");
    assert_eq!(rig.prompts.lock().unwrap().len(), 0);

    // Another project on the same device is in the sidebar the human sees,
    // so it is a peer: the idle target starts a turn with the message.
    rig.core
        .workspace
        .create_space("space-other", "dev-a", "/tmp/other", None, false)
        .unwrap();
    rig.core
        .workspace
        .create_chat("elsewhere", Some("space-other"), None, None, None)
        .unwrap();
    rig.core
        .doc_host
        .queue_thread_message("elsewhere", Some("lead"), "hi")
        .await
        .expect("cross-project send");
    wait_for(
        || rig.prompts.lock().unwrap().len() == 1,
        "the cross-project message to start a turn",
    )
    .await;
    let from_lead: Vec<_> = entries(&rig.core, "elsewhere")
        .into_iter()
        .filter(|e| e.from_chat_id.as_deref() == Some("lead"))
        .collect();
    assert_eq!(from_lead.len(), 1);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_message_to_a_working_peer_steers_its_turn_when_the_agent_takes_mid_turn_input() {
    let rig = rig_with(Duration::from_millis(300), true);
    let peer = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "first task",
            None,
            None,
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    wait_for(
        || rig.core.sessions.turn_in_flight(&peer),
        "the peer's turn to start",
    )
    .await;

    let queued = rig
        .core
        .doc_host
        .queue_thread_message(&peer, Some("lead"), "also cover the refresh race")
        .await
        .unwrap();
    assert!(
        rig.core.sessions.turn_in_flight(&peer),
        "the turn was not interrupted"
    );
    assert_eq!(queue_len(&rig.core, &peer), 0, "nothing left held");
    let now = entries(&rig.core, &peer);
    assert_eq!(
        now.len(),
        2,
        "the tagged entry is in the transcript at once"
    );
    assert_eq!(now[1].id, queued);
    assert_eq!(now[1].from_chat_id.as_deref(), Some("lead"));
    wait_for(
        || rig.steers.lock().unwrap().len() == 1,
        "the framed message to reach the live turn",
    )
    .await;
    let steer = rig.steers.lock().unwrap()[0].clone();
    assert!(steer.starts_with("[Message from thread"), "{steer}");
    assert!(steer.ends_with("also cover the refresh race"), "{steer}");

    wait_for(|| idle(&rig.core, &peer), "the peer's turn to end").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rig.prompts.lock().unwrap().len(),
        1,
        "a steered message never runs again at turn end"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_message_to_a_working_peer_waits_and_take_moves_it_into_the_transcript() {
    // A slow harness that takes no mid-turn input keeps the peer Working
    // long enough to observe the hold.
    let rig = rig(Duration::from_millis(300));
    let peer = rig
        .core
        .doc_host
        .create_thread(
            "lead",
            "first task",
            None,
            None,
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    wait_for(
        || rig.core.sessions.turn_in_flight(&peer),
        "the peer's turn to start",
    )
    .await;

    let queued = rig
        .core
        .doc_host
        .queue_thread_message(&peer, Some("lead"), "also cover the refresh race")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        rig.core.sessions.turn_in_flight(&peer),
        "the turn was not interrupted"
    );
    assert_eq!(queue_len(&rig.core, &peer), 1, "held for turn end");
    assert_eq!(
        entries(&rig.core, &peer).len(),
        1,
        "not in the transcript yet"
    );

    // The peer's agent asks for its inbox mid-turn (wait_threads): the row
    // moves into the transcript, tagged, without a second turn.
    let taken = rig.core.doc_host.take_thread_messages(&peer).unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].id, queued);
    assert_eq!(taken[0].from_chat_id.as_deref(), Some("lead"));
    assert_eq!(queue_len(&rig.core, &peer), 0);
    let now = entries(&rig.core, &peer);
    assert_eq!(now.len(), 2);
    assert_eq!(now[1].id, queued);
    assert_eq!(now[1].from_chat_id.as_deref(), Some("lead"));

    wait_for(|| idle(&rig.core, &peer), "the peer's turn to end").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rig.prompts.lock().unwrap().len(),
        1,
        "a taken message never runs again at turn end"
    );
    assert_eq!(entries(&rig.core, &peer).len(), 3);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_held_message_runs_at_turn_end_when_nobody_took_it() {
    let rig = rig(Duration::from_millis(150));
    queue_human_run(&rig.core, "lead", "cmd-1", "m-1");
    wait_for(
        || rig.core.sessions.turn_in_flight("lead"),
        "the lead's own turn",
    )
    .await;
    rig.core
        .workspace
        .create_chat("peer", Some("space-tt"), None, None, None)
        .unwrap();
    rig.core
        .doc_host
        .queue_thread_message("lead", Some("peer"), "done, 4 tests")
        .await
        .unwrap();
    assert_eq!(queue_len(&rig.core, "lead"), 1);

    wait_for(
        || rig.prompts.lock().unwrap().len() == 2 && idle(&rig.core, "lead"),
        "the held message to run as the next turn",
    )
    .await;
    let prompts = rig.prompts.lock().unwrap().clone();
    assert_eq!(prompts[0], "human prompt");
    assert!(
        prompts[1].starts_with("[Message from thread"),
        "{}",
        prompts[1]
    );
    assert!(
        prompts[1].contains("send_message_to_thread (threadId peer)"),
        "{}",
        prompts[1]
    );
    let all = entries(&rig.core, "lead");
    let from_peer: Vec<_> = all
        .iter()
        .filter(|e| e.from_chat_id.as_deref() == Some("peer"))
        .collect();
    assert_eq!(from_peer.len(), 1);
    assert_eq!(
        from_peer[0].parts,
        vec![zeron_doc::MessagePart::Text {
            id: "t0".into(),
            text: "done, 4 tests".into()
        }]
    );
    assert_eq!(queue_len(&rig.core, "lead"), 0);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_message_to_an_idle_peer_with_history_opens_its_next_turn() {
    let rig = rig(Duration::from_millis(10));
    rig.core
        .workspace
        .create_chat("peer", Some("space-tt"), None, None, None)
        .unwrap();
    queue_human_run(&rig.core, "peer", "cmd-1", "m-1");
    wait_for(
        || entries(&rig.core, "peer").len() >= 2 && idle(&rig.core, "peer"),
        "the peer's own turn",
    )
    .await;

    rig.core
        .doc_host
        .queue_thread_message("peer", Some("lead"), "now cover the refresh race")
        .await
        .unwrap();
    wait_for(
        || rig.prompts.lock().unwrap().len() == 2 && idle(&rig.core, "peer"),
        "the message to open the peer's next turn",
    )
    .await;
    let prompts = rig.prompts.lock().unwrap().clone();
    assert!(
        prompts[1].starts_with("[Message from thread lead."),
        "{}",
        prompts[1]
    );
    assert!(prompts[1].ends_with("now cover the refresh race"));
    let all = entries(&rig.core, "peer");
    assert_eq!(all.len(), 4, "{all:#?}");
    assert_eq!(all[2].role, MessageRole::User);
    assert_eq!(all[2].from_chat_id.as_deref(), Some("lead"));
    assert_eq!(
        all[0].from_chat_id, None,
        "the human's own prompt stays unstamped"
    );
    assert_eq!(queue_len(&rig.core, "peer"), 0);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_ninth_peer_thread_is_refused_while_eight_run_and_opens_once_one_stops() {
    let rig = rig(Duration::from_secs(60));
    let open = |prompt: String| {
        let doc_host = rig.core.doc_host.clone();
        async move {
            doc_host
                .create_thread(
                    "lead",
                    &prompt,
                    None,
                    None,
                    None,
                    None,
                    &Default::default(),
                    None,
                    None,
                    zeron_engine::registry::DelegationSettings::default(),
                )
                .await
        }
    };
    let created = || {
        rig.core
            .workspace
            .read_chats()
            .unwrap()
            .into_iter()
            .filter(|c| c.created_by_chat_id.as_deref() == Some("lead"))
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };
    let mut peers = Vec::new();
    for n in 0..8 {
        peers.push(
            open(format!("task {n}"))
                .await
                .unwrap_or_else(|e| panic!("thread {n}: {e}")),
        );
    }
    wait_for(
        || peers.iter().all(|peer| working(&rig.core, peer)),
        "eight peers running",
    )
    .await;
    let err = open("one too many".into()).await.expect_err("ninth");
    assert!(err.to_string().starts_with("child_limit"), "{err}");
    assert_eq!(created().len(), 8, "a refused start opens no thread");

    queue_interrupt(&rig.core, &peers[0]);
    wait_for(|| idle(&rig.core, &peers[0]), "the first peer to stop").await;
    let ninth = open("the ninth".into())
        .await
        .expect("a ninth peer opens while seven run");
    assert_eq!(created().len(), 9);
    assert!(created().contains(&ninth));
    rig.core.shutdown().await;
}

#[tokio::test]
async fn two_peer_starts_at_once_take_one_running_slot() {
    let rig = rig(Duration::from_secs(60));
    let open = |prompt: &'static str| {
        let doc_host = rig.core.doc_host.clone();
        async move {
            doc_host
                .create_thread(
                    "lead",
                    prompt,
                    None,
                    None,
                    None,
                    None,
                    &Default::default(),
                    None,
                    None,
                    zeron_engine::registry::DelegationSettings {
                        max_depth: 2,
                        max_running_children: 1,
                    },
                )
                .await
        }
    };
    let (first, second) = tokio::join!(open("first"), open("second"));
    let refusals: Vec<String> = [&first, &second]
        .into_iter()
        .filter_map(|started| started.as_ref().err().map(|e| e.to_string()))
        .collect();
    assert_eq!(refusals.len(), 1, "{first:?} {second:?}");
    assert!(refusals[0].starts_with("child_limit"), "{}", refusals[0]);
    rig.core.shutdown().await;
}

struct StallingStartHarness {
    inner: RecordingHarness,
    gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
    entered: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl Harness for StallingStartHarness {
    fn id(&self) -> HarnessId {
        self.inner.id()
    }
    fn display_name(&self) -> &str {
        self.inner.display_name()
    }
    fn supports_steering(&self) -> bool {
        self.inner.supports_steering()
    }
    fn steering_mode(&self) -> SteeringMode {
        self.inner.steering_mode()
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        self.inner.reasoning_levels()
    }
    fn compaction(&self) -> Compaction {
        self.inner.compaction()
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        self.inner.models().await
    }
    fn executable_path(&self) -> Option<std::path::PathBuf> {
        self.entered
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (open, opened) = &*self.gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = opened.wait(open).unwrap();
        }
        None
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.inner.run(request, controls).await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_is_starting_holds_its_slot_without_holding_other_starts() {
    let rig = rig(Duration::from_secs(60));
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    rig.core.registry.register(Arc::new(StallingStartHarness {
        inner: RecordingHarness {
            id: HarnessId::ClaudeCode,
            prompts: rig.prompts.clone(),
            attachments: rig.attachments.clone(),
            steers: rig.steers.clone(),
            steerable: false,
            step_delay: Duration::from_secs(60),
            reply: "noted",
        },
        gate: gate.clone(),
        entered: entered.clone(),
    }));
    rig.core
        .workspace
        .create_chat("other", Some("space-tt"), None, None, None)
        .unwrap();
    let limits = zeron_engine::registry::DelegationSettings {
        max_depth: 2,
        max_running_children: 1,
    };
    let open = |harness: HarnessId| {
        let doc_host = rig.core.doc_host.clone();
        async move {
            doc_host
                .create_thread(
                    "lead",
                    "go",
                    None,
                    Some(harness),
                    None,
                    None,
                    &Default::default(),
                    None,
                    None,
                    limits,
                )
                .await
        }
    };
    let starting = tokio::spawn(open(HarnessId::ClaudeCode));
    wait_for(
        || entered.load(std::sync::atomic::Ordering::SeqCst),
        "the peer's first dispatch to stall",
    )
    .await;
    let peer = rig
        .core
        .workspace
        .read_chats()
        .unwrap()
        .into_iter()
        .find(|c| c.created_by_chat_id.as_deref() == Some("lead"))
        .expect("the peer row")
        .id;
    assert!(!starting.is_finished());
    assert!(!working(&rig.core, &peer), "not live yet");

    let mut other = delegate("elsewhere");
    other.owner_chat_id = "other".into();
    let elsewhere = tokio::time::timeout(
        Duration::from_secs(5),
        rig.core.doc_host.delegate_task(other, limits),
    )
    .await;
    let held = tokio::time::timeout(Duration::from_secs(5), open(HarnessId::Mock)).await;
    {
        let (open, opened) = &*gate;
        *open.lock().unwrap() = true;
        opened.notify_all();
    }
    elsewhere
        .expect("another owner starts while the peer is starting")
        .expect("delegated");
    let err = held
        .expect("a refusal while the peer is starting")
        .expect_err("the slot is held");
    assert!(err.to_string().starts_with("child_limit"), "{err}");
    starting.await.unwrap().expect("the peer starts");
    wait_for(|| working(&rig.core, &peer), "the peer to run").await;
    let err = open(HarnessId::Mock)
        .await
        .expect_err("the slot is still held");
    assert!(err.to_string().starts_with("child_limit"), "{err}");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn summary_rpc_reads_a_bounded_preview_without_a_transcript_watch() {
    let rig = rig(Duration::from_millis(1));
    let handle = rig.core.doc_host.open("lead").unwrap();
    let say = |doc: &zeron_doc::SessionDoc, id: &str, text: String| {
        doc.push_message(&zeron_doc::SessionMessageEntry {
            id: id.into(),
            role: MessageRole::User,
            parts: vec![zeron_doc::MessagePart::Text {
                id: "body".into(),
                text,
            }],
            created_at: 0,
            device_id: "dev-a".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
    };
    say(handle.doc(), "long", "界".repeat(100_000));
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let summary = client
        .call(
            zeron_rpc::methods::GET_THREAD_SUMMARY,
            serde_json::json!({"chatId": "lead"}),
        )
        .await
        .unwrap();
    assert_eq!(summary["entryCount"], 1);
    assert_eq!(summary["lastRole"], "user");
    assert_eq!(summary["lastText"], format!("{}…", "界".repeat(120)));
    assert!(summary.to_string().len() < 500);

    // A closed chat hosted here is answered from the store and stays closed,
    // until the store holds an update its snapshot lacks.
    let store = rig.core.doc_host.store();
    rig.core
        .workspace
        .create_chat("closed", Some("space-tt"), None, None, None)
        .unwrap();
    let closed = zeron_doc::SessionDoc::init("closed").unwrap();
    say(&closed, "first", "first".into());
    store
        .save_snapshot_with_cursor("closed", &closed.export_snapshot().unwrap(), 0, 2)
        .unwrap();
    let saved = closed.doc().oplog_vv();
    let last_text = || async {
        let summary = client
            .call(
                zeron_rpc::methods::GET_THREAD_SUMMARY,
                serde_json::json!({"chatId": "closed"}),
            )
            .await
            .unwrap();
        summary["lastText"].as_str().unwrap().to_owned()
    };
    assert_eq!([last_text().await, last_text().await], ["first", "first"]);
    assert!(!rig.core.doc_host.sync_statuses().iter().any(|(id, _)| id == "closed"));
    say(&closed, "second", "second".into());
    let update = closed.doc().export(loro::ExportMode::updates(&saved)).unwrap();
    store.journal_chat_inbox("closed", &update).unwrap();
    assert_eq!(last_text().await, "second");
    rig.core.doc_host.open("closed").unwrap().doc().push_message(&{
        let mut third = closed.read_entries().unwrap().pop().unwrap();
        third.id = "third".into();
        third.parts = vec![zeron_doc::MessagePart::Text { id: "body".into(), text: "third".into() }];
        third
    })
    .unwrap();
    assert_eq!(last_text().await, "third", "an open chat answers with what it holds now");

    // Another device's chat with no copy here: an empty summary, and no
    // copy is made or synced for the list.
    rig.core
        .workspace
        .create_chat("far", None, Some("other-device"), None, None)
        .unwrap();
    let far = client
        .call(
            zeron_rpc::methods::GET_THREAD_SUMMARY,
            serde_json::json!({"chatId": "far"}),
        )
        .await
        .unwrap();
    assert_eq!(far, serde_json::json!({"entryCount": 0, "lastRole": null, "lastText": null}));
    assert!(!rig.core.doc_host.sync_statuses().iter().any(|(id, _)| id == "far"));
    // A read waits for its copy to catch up; a chat hosted here already has.
    let caught = client
        .call(
            zeron_rpc::methods::CATCH_UP_CHAT,
            serde_json::json!({"chatId": "lead", "timeoutMs": 50}),
        )
        .await
        .unwrap();
    assert_eq!(caught, serde_json::json!({"caughtUp": true}));
    assert!(client
        .call(zeron_rpc::methods::CATCH_UP_CHAT, serde_json::json!({"chatId": "nobody"}))
        .await
        .is_err());
}

#[tokio::test]
async fn search_rpc_finds_prose_by_any_term_and_ranks_by_terms_matched() {
    let rig = rig(Duration::from_millis(1));
    for chat in ["peer", "busy"] {
        rig.core
            .workspace
            .create_chat(chat, Some("space-tt"), None, None, None)
            .expect("a chat");
    }
    let say = |chat: &str, id: &str, role: MessageRole, text: &str| {
        rig.core
            .doc_host
            .open(chat)
            .unwrap()
            .doc()
            .push_message(&zeron_doc::SessionMessageEntry {
                id: id.into(),
                role,
                parts: vec![zeron_doc::MessagePart::Text {
                    id: "body".into(),
                    text: text.into(),
                }],
                created_at: 7,
                device_id: "dev-a".into(),
                status: None,
                continuation_of: None,
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
                duration_ms: None,
            })
            .unwrap();
    };
    say(
        "lead",
        "l1",
        MessageRole::User,
        "Set the RAM to 3600 and run TestMem5.",
    );
    say(
        "lead",
        "l2",
        MessageRole::Assistant,
        &format!("{} tCL 18 holds. {}", "a ".repeat(100), "b ".repeat(200)),
    );
    say("lead", "l3", MessageRole::System, "TestMem5 note");
    say("peer", "p1", MessageRole::Assistant, "TESTMEM5 passed.");
    say(
        "peer",
        "p2",
        MessageRole::User,
        &format!("{} Tìm lại thread cũ", "e\u{302}\u{301}".repeat(100)),
    );
    say("busy", "b1", MessageRole::User, "Run testmem5 again.");
    say("busy", "b2", MessageRole::Assistant, "TestMem5 is running.");
    say(
        "lead--sub--toolu_1",
        "s1",
        MessageRole::Assistant,
        "Only the subagent saw the zebra.",
    );
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let found = client
        .call(
            zeron_rpc::methods::SEARCH_THREADS,
            serde_json::json!({
                "chatIds": ["peer", "busy", "lead", "missing"],
                "terms": ["testmem5", "tCL", "absent"],
                "limit": 5,
                "hits": 3,
            }),
        )
        .await
        .unwrap();
    assert_eq!(found["matchedThreads"], 3);
    assert_eq!(found["threads"][0]["chatId"], "lead");
    assert_eq!(
        found["threads"][0]["matched"],
        serde_json::json!(["testmem5", "tCL"])
    );
    assert_eq!(found["threads"][0]["hitCount"], 2);
    assert_eq!(
        found["threads"][0]["hits"][0],
        serde_json::json!({
            "entryId": "l1", "role": "user", "createdAt": 7,
            "snippet": "Set the RAM to 3600 and run TestMem5."
        })
    );
    let snippet = found["threads"][0]["hits"][1]["snippet"].as_str().unwrap();
    assert!(
        snippet.starts_with("…a a") && snippet.contains("tCL 18 holds.") && snippet.ends_with("b…"),
        "{snippet}"
    );
    assert_eq!(found["threads"][1]["chatId"], "busy");
    assert_eq!(found["threads"][1]["hitCount"], 2);
    assert_eq!(found["threads"][2]["chatId"], "peer");
    assert_eq!(
        found["threads"][2]["matched"],
        serde_json::json!(["testmem5"])
    );
    // A phone asks as a peer that proves no device.
    let phone = zeron_rpc::with_caller(
        zeron_rpc::Caller::Peer { device: None },
        zeron_rpc::RpcService::handle(
            &*rig.core.rpc_service(),
            zeron_rpc::methods::SEARCH_THREADS,
            serde_json::json!({ "chatIds": ["peer"], "terms": ["testmem5"], "limit": 1, "hits": 1 }),
        ),
    )
    .await;
    let Ok(zeron_rpc::RpcReply::Value(phone)) = phone else { panic!("a phone is answered") };
    assert_eq!(phone["threads"][0]["hits"][0]["entryId"], "p1");

    let search = |terms: &'static str, subagents: bool| {
        client.call(
            zeron_rpc::methods::SEARCH_THREADS,
            serde_json::json!({
                "chatIds": ["peer", "lead"], "terms": [terms], "limit": 5, "hits": 3,
                "subagents": subagents,
            }),
        )
    };
    let folded = search("tim lai", false).await.unwrap();
    assert_eq!(folded["threads"][0]["chatId"], "peer");
    let snippet = folded["threads"][0]["hits"][0]["snippet"].as_str().unwrap();
    assert!(snippet.ends_with("Tìm lại thread cũ"), "{snippet}");

    assert_eq!(search("zebra", false).await.unwrap()["matchedThreads"], 0);
    let nested = search("ZEBRA", true).await.unwrap();
    assert_eq!(
        nested["threads"][0]["hits"],
        serde_json::json!([{
            "entryId": "s1", "subagent": "toolu_1", "role": "assistant", "createdAt": 7,
            "snippet": "Only the subagent saw the zebra."
        }])
    );
    let read = |chat: &'static str, subagent: &'static str| {
        client.call(
            zeron_rpc::methods::READ_SUBAGENT_TRANSCRIPT,
            serde_json::json!({ "chatId": chat, "subagent": subagent }),
        )
    };
    let transcript = read("lead", "toolu_1").await.unwrap();
    assert_eq!(transcript["entries"][0]["id"], "s1");
    assert_eq!(transcript["entries"][0]["parts"][0]["kind"], "text");
    for (chat, subagent) in [("lead", "nope"), ("missing", "toolu_1"), ("lead", "a/b")] {
        assert!(read(chat, subagent).await.is_err(), "{chat} {subagent}");
    }
}

fn delegate(task: &str) -> zeron_engine::doc_host::DelegateTaskParams {
    serde_json::from_value(serde_json::json!({ "ownerChatId": "lead", "task": task }))
        .expect("delegate params")
}

fn delegation(core: &EngineCore, chat_id: &str) -> zeron_proto::Delegation {
    core.workspace
        .chat(chat_id)
        .unwrap()
        .and_then(|chat| chat.delegation)
        .expect("a delegated chat")
}

async fn stop_subagents(core: &EngineCore, chat_id: &str) {
    zeron_rpc::memory_client(core.rpc_service())
        .call(
            zeron_rpc::methods::STOP_WAITING,
            serde_json::json!({ "chatId": chat_id, "delegated": true }),
        )
        .await
        .unwrap();
}

fn queue_interrupt(core: &EngineCore, chat_id: &str) {
    core.doc_host
        .open(chat_id)
        .expect("open chat")
        .doc()
        .queue_command(&SessionCommandEntry {
            id: "stop-1".into(),
            payload: SessionCommandPayload::Interrupt { teardown: false },
            issued_by: "viewer".into(),
            issued_at: chrono::Utc::now().timestamp_millis(),
            based_on: None::<CommandBasedOn>,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        })
        .expect("queue interrupt");
}

fn routed_rig() -> Rig {
    let rig = rig(Duration::from_millis(5));
    rig.core.registry.register(Arc::new(RecordingHarness {
        id: HarnessId::ClaudeCode,
        prompts: rig.prompts.clone(),
        attachments: rig.attachments.clone(),
        steers: rig.steers.clone(),
        steerable: false,
        step_delay: Duration::from_millis(5),
        reply: "noted",
    }));
    let mut routing = zeron_engine::routing::RoutingSettings::default();
    routing.roles.insert(
        zeron_engine::routing::Role::Worker,
        zeron_engine::routing::RoleRoute::Target(haiku_route()),
    );
    routing.roles.insert(
        zeron_engine::routing::Role::Validator,
        zeron_engine::routing::RoleRoute::Target(haiku_route()),
    );
    rig.core.registry.set_routing_settings(routing).unwrap();
    rig
}

fn haiku_route() -> zeron_proto::RouteTarget {
    zeron_proto::RouteTarget {
        harness: HarnessId::ClaudeCode,
        model: Some("claude-haiku-5-5".into()),
        reasoning: Some(ReasoningLevel::Low),
    }
}

async fn delegate_rpc(rig: &Rig, params: serde_json::Value) -> zeron_proto::Chat {
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let view = client
        .call(zeron_rpc::methods::DELEGATE_TASK, params)
        .await
        .expect("delegate");
    let child = view["taskId"].as_str().expect("task id").to_string();
    rig.core.workspace.chat(&child).unwrap().expect("child row")
}

#[tokio::test]
async fn a_routed_role_runs_its_child_on_the_route_and_an_agent_choice_wins() {
    let rig = routed_rig();
    let routed = delegate_rpc(
        &rig,
        serde_json::json!({ "ownerChatId": "lead", "task": "write the parser", "role": "implementation" }),
    )
    .await;
    let config = routed.config.clone().expect("routed config");
    assert_eq!(config.harness, HarnessId::ClaudeCode);
    assert_eq!(config.model.as_deref(), Some("claude-haiku-5-5"));
    assert_eq!(config.reasoning, Some(ReasoningLevel::Low));
    let route = routed.delegation.clone().unwrap().route.expect("route");
    assert_eq!(route.source, "routed");
    assert_eq!(route.role.as_deref(), Some("worker"));
    assert_eq!(route.table, Some(haiku_route()));

    let chosen = delegate_rpc(
        &rig,
        serde_json::json!({
            "ownerChatId": "lead", "task": "write the lexer", "role": "worker",
            "harness": "claude-code", "model": "claude-sonnet-5-5", "chosen": ["harness", "model"],
        }),
    )
    .await;
    assert_eq!(
        chosen.config.as_ref().unwrap().model.as_deref(),
        Some("claude-sonnet-5-5")
    );
    let route = chosen.delegation.unwrap().route.expect("route");
    assert_eq!(route.source, "chosen_by_agent");
    assert_eq!(route.table, Some(haiku_route()));
    assert_eq!(
        route.reason.as_deref(),
        Some("The lead passed harness and model")
    );

    let profiled = delegate_rpc(
        &rig,
        serde_json::json!({
            "ownerChatId": "lead", "task": "check the lexer", "role": "validator",
            "harness": "mock", "profileId": "careful", "chosen": ["profile"],
        }),
    )
    .await;
    assert_eq!(profiled.config.as_ref().unwrap().harness, HarnessId::Mock);
    assert_eq!(
        profiled.config.as_ref().unwrap().profile_id.as_deref(),
        Some("careful")
    );
    let route = profiled.delegation.unwrap().route.expect("route");
    assert_eq!(route.source, "chosen_by_agent");
    assert_eq!(route.table, Some(haiku_route()));

    let mut changed = rig.core.registry.routing_settings();
    changed.roles.insert(
        zeron_engine::routing::Role::Worker,
        zeron_engine::routing::RoleRoute::SameAsParent,
    );
    rig.core.registry.set_routing_settings(changed).unwrap();
    let after = rig.core.workspace.chat(&routed.id).unwrap().unwrap();
    assert_eq!(
        after.config, routed.config,
        "routing never rewrites a live chat"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_exhausted_route_follows_the_out_of_quota_policy() {
    use zeron_engine::routing::{OutOfQuota, Role, RoleRoute};
    let rig = routed_rig();
    rig.core.registry.register(Arc::new(RecordingHarness {
        id: HarnessId::Codex,
        prompts: rig.prompts.clone(),
        attachments: rig.attachments.clone(),
        steers: rig.steers.clone(),
        steerable: false,
        step_delay: Duration::from_millis(5),
        reply: "noted",
    }));
    let config = zeron_proto::ChatConfig {
        harness: HarnessId::ClaudeCode,
        model: Some("claude-opus-5-5".into()),
        reasoning: None,
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::Supervised,
        plan: false,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        mission: None,
        tandem: None,
    };
    rig.core.workspace.set_chat_config("lead", &config).unwrap();
    let set = |policy| {
        let mut routing = rig.core.registry.routing_settings();
        routing.roles.insert(
            Role::Worker,
            RoleRoute::Target(zeron_proto::RouteTarget {
                harness: HarnessId::Codex,
                model: Some("gpt-6-luna".into()),
                reasoning: None,
            }),
        );
        routing.out_of_quota = policy;
        rig.core.registry.set_routing_settings(routing).unwrap();
    };
    let now = chrono::Utc::now().timestamp_millis();
    let reset = now + 3_600_000;
    rig.core
        .sessions
        .quota()
        .note_limit(HarnessId::Codex, None, Some(reset), now);
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let call = |task: &str, extra: serde_json::Value| {
        let mut params =
            serde_json::json!({ "ownerChatId": "lead", "task": task, "role": "worker" });
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        client.call(zeron_rpc::methods::DELEGATE_TASK, params)
    };

    set(OutOfQuota::Native);
    let native = call("native job", serde_json::json!({})).await.unwrap();
    assert_eq!(native["status"], "use_native");
    assert_eq!(native["route"]["source"], "fell_back");
    assert_eq!(native["route"]["resetsAt"], reset);
    assert!(native.get("taskId").is_none(), "no child is created");

    set(OutOfQuota::Ask);
    let asked = call("ask job", serde_json::json!({})).await.unwrap_err();
    assert!(asked.to_string().contains("quota_exhausted"), "{asked}");

    let waited = call("wait job", serde_json::json!({ "quotaChoice": "wait" }))
        .await
        .unwrap();
    assert_eq!(waited["status"], "queued");
    let child = rig
        .core
        .workspace
        .chat(waited["taskId"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(child.config.unwrap().harness, HarnessId::Codex);
    let route = child.delegation.unwrap().route.unwrap();
    assert_eq!(route.wait_until, Some(reset + 15_000));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        prompts_with(&rig, "wait job").is_empty(),
        "a waiting child does not start before the reset"
    );
    assert!(
        rig.core
            .resume_schedule
            .snapshot()
            .chats
            .iter()
            .all(|chat| chat.chat_id != child.id)
    );

    set(OutOfQuota::NextInList);
    let mut routing = rig.core.registry.routing_settings();
    routing.native = zeron_engine::routing::NativePolicy::Off;
    routing.fallback = vec![zeron_proto::RouteTarget {
        harness: HarnessId::ClaudeCode,
        model: Some("claude-sonnet-5-5".into()),
        reasoning: None,
    }];
    rig.core.registry.set_routing_settings(routing).unwrap();
    let next = call("next job", serde_json::json!({})).await.unwrap();
    let child = rig
        .core
        .workspace
        .chat(next["taskId"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        child.config.unwrap().model.as_deref(),
        Some("claude-sonnet-5-5")
    );
    assert_eq!(child.delegation.unwrap().route.unwrap().source, "fell_back");
    rig.core.shutdown().await;
}

fn codex_rig_that_limits() -> Rig {
    use zeron_engine::routing::{Role, RoleRoute};
    let rig = routed_rig();
    rig.core.registry.register(Arc::new(RecordingHarness {
        id: HarnessId::Codex,
        prompts: rig.prompts.clone(),
        attachments: rig.attachments.clone(),
        steers: rig.steers.clone(),
        steerable: false,
        step_delay: Duration::from_millis(5),
        reply: "noted",
    }));
    rig.core
        .workspace
        .set_chat_config(
            "lead",
            &zeron_proto::ChatConfig {
                harness: HarnessId::ClaudeCode,
                model: Some("claude-opus-5-5".into()),
                reasoning: None,
                unrecognized_reasoning: None,
                model_options: Default::default(),
                sandbox: SandboxLevel::WorkspaceWrite,
                unrecognized_sandbox: None,
                access: zeron_proto::AccessMode::Supervised,
                plan: false,
                instructions: String::new(),
                profile_id: None,
                instance_id: None,
                disabled_tools: Vec::new(),
                mission: None,
                tandem: None,
            },
        )
        .unwrap();
    let mut routing = rig.core.registry.routing_settings();
    routing.roles.insert(
        Role::Worker,
        RoleRoute::Target(zeron_proto::RouteTarget {
            harness: HarnessId::Codex,
            model: Some("gpt-6-luna".into()),
            reasoning: None,
        }),
    );
    rig.core.registry.set_routing_settings(routing).unwrap();
    rig
}

fn limit_offer(rig: &Rig, chat_id: &str) -> Option<zeron_proto::LimitOffer> {
    rig.core
        .resume_schedule
        .snapshot()
        .chats
        .into_iter()
        .find(|chat| chat.chat_id == chat_id)
        .and_then(|chat| chat.offer)
}

async fn limited_child(rig: &Rig) -> String {
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let view = client
        .call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({ "ownerChatId": "lead", "task": "LIMIT ME please", "role": "worker" }),
        )
        .await
        .unwrap();
    let child = view["taskId"].as_str().unwrap().to_string();
    wait_for(|| limit_offer(rig, &child).is_some(), "the mid-run offer").await;
    child
}

#[tokio::test]
async fn a_child_that_hits_its_limit_mid_run_switches_to_its_owner() {
    let rig = codex_rig_that_limits();
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let child = limited_child(&rig).await;
    let offer = limit_offer(&rig, &child).unwrap();
    assert_eq!(offer.preselect, zeron_proto::OfferChoice::Switch);
    assert_eq!(
        offer.to.as_ref().map(|to| to.harness),
        Some(HarnessId::ClaudeCode)
    );
    assert!(offer.act_at.is_some());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        delegation(&rig.core, &child).is_running(),
        "the owner is not woken while the offer is pending"
    );

    client
        .call(
            zeron_rpc::methods::RESOLVE_LIMIT_OFFER,
            serde_json::json!({ "chatId": child, "choice": "switch" }),
        )
        .await
        .unwrap();
    let row = rig.core.workspace.chat(&child).unwrap().unwrap();
    let config = row.config.unwrap();
    assert_eq!(config.harness, HarnessId::ClaudeCode);
    assert_eq!(config.model.as_deref(), Some("claude-opus-5-5"));
    let route = row.delegation.unwrap().route.unwrap();
    assert_eq!(route.source, "fell_back");
    assert_eq!(
        route.reason.as_deref(),
        Some("Codex hit its usage limit mid-run")
    );
    let entries = rig
        .core
        .doc_host
        .open(&child)
        .unwrap()
        .doc()
        .read_entries()
        .unwrap();
    assert!(entries.iter().any(|entry| {
        entry
            .parts
            .iter()
            .any(|part| matches!(part, zeron_doc::MessagePart::Handoff { .. }))
    }));
    wait_for(
        || !prompts_with(&rig, zeron_proto::RESUME_PROMPT).is_empty(),
        "the resumed turn",
    )
    .await;
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_child_whose_limit_resets_in_minutes_waits_on_its_own_model() {
    let rig = codex_rig_that_limits();
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let view = client
        .call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({ "ownerChatId": "lead", "task": "LIMIT SOON please", "role": "worker" }),
        )
        .await
        .unwrap();
    let child = view["taskId"].as_str().unwrap().to_string();
    wait_for(|| limit_offer(&rig, &child).is_some(), "the mid-run offer").await;
    let offer = limit_offer(&rig, &child).unwrap();
    assert_eq!(offer.preselect, zeron_proto::OfferChoice::Wait);
    let limited = rig
        .core
        .resume_schedule
        .snapshot()
        .chats
        .into_iter()
        .find(|chat| chat.chat_id == child)
        .unwrap();
    assert!(limited.auto, "auto-resume is armed for the reset");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_cancelled_child_drops_its_pending_limit() {
    let rig = codex_rig_that_limits();
    let child = limited_child(&rig).await;
    rig.core
        .doc_host
        .task_cancel("lead", &child)
        .await
        .expect("cancel");
    assert_eq!(
        delegation(&rig.core, &child).status,
        zeron_proto::DelegationStatus::Cancelled
    );
    assert!(
        rig.core
            .resume_schedule
            .snapshot()
            .chats
            .iter()
            .all(|chat| chat.chat_id != child),
        "no switch or resume is left for a cancelled child"
    );
    rig.core.shutdown().await;

    let rig = codex_rig_that_limits();
    let stopped = limited_child(&rig).await;
    stop_subagents(&rig.core, "lead").await;
    wait_for(
        || {
            delegation(&rig.core, &stopped).status == zeron_proto::DelegationStatus::Cancelled
                && limit_offer(&rig, &stopped).is_none()
        },
        "Stop subagents ends a child resting on a limit",
    )
    .await;
    assert!(prompts_with(&rig, zeron_proto::RESUME_PROMPT).is_empty());
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_step_thread_is_not_settled_while_its_limit_offer_waits() {
    let rig = codex_rig_that_limits();
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move {
            match zeron_rpc::RpcService::handle(&*rpc, method, params).await {
                Ok(zeron_rpc::RpcReply::Value(value)) => value,
                Ok(_) => panic!("a value"),
                Err(err) => panic!("{method}: {err}"),
            }
        }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t1", "title": "Ship it" })).await;
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "lead-1", "spaceId": "space-tt",
        "orchestrate": true,
    }))
    .await;
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "lead-1", "fromChatId": "lead-1",
        "steps": [{ "title": "Build it", "role": "worker" }],
    }))
    .await;
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "lead-1" })).await;
    let step = rig.core.workspace.steps_of("lead-1").remove(0);
    let thread = call(
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead-1", "task": "LIMIT ME: build it", "stepId": step.id }),
    )
    .await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(
        || limit_offer(&rig, &thread).is_some(),
        "the step thread's offer",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        delegation(&rig.core, &thread).is_running(),
        "the lead is not told the step failed while its offer waits"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_unrouted_role_inherits_the_owner_as_today() {
    let rig = routed_rig();
    let lead = rig.core.workspace.chat("lead").unwrap().unwrap();
    for role in [serde_json::Value::Null, serde_json::json!("research")] {
        let child = delegate_rpc(
            &rig,
            serde_json::json!({ "ownerChatId": "lead", "task": format!("look around {role}"), "role": role }),
        )
        .await;
        assert_eq!(child.config, lead.config);
        assert_eq!(child.delegation.unwrap().route, None);
    }
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_review_child_skips_routing() {
    let rig = routed_rig();
    let mut params = delegate("review the diff");
    params.role = Some("validator".into());
    params.harness = Some(HarnessId::Mock);
    params.client_request_id = Some("zeron-review:branch:x".into());
    let view = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .expect("delegate");
    let row = rig.core.workspace.chat(&view.task_id).unwrap().unwrap();
    assert_eq!(row.config.unwrap().harness, HarnessId::Mock);
    assert_eq!(row.delegation.unwrap().route, None);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_planned_step_role_routes_its_thread_and_survives_a_replan() {
    let rig = routed_rig();
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move {
            match zeron_rpc::RpcService::handle(&*rpc, method, params).await {
                Ok(zeron_rpc::RpcReply::Value(value)) => value,
                Ok(_) => panic!("a value"),
                Err(err) => panic!("{method}: {err}"),
            }
        }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let step_titled = |lead: &str, title: &str| {
        rig.core
            .workspace
            .steps_of(lead)
            .into_iter()
            .find(|step| step.title == title)
            .unwrap_or_else(|| panic!("step {title}"))
    };
    for (task, lead, same_agents) in [("t1", "lead-1", false), ("t2", "lead-2", true)] {
        mutate(serde_json::json!({ "op": "createTask", "taskId": task, "title": "Ship it" })).await;
        mutate(serde_json::json!({
            "op": "startTask", "taskId": task, "chatId": lead, "spaceId": "space-tt",
            "orchestrate": true, "sameAgents": same_agents,
        }))
        .await;
        mutate(serde_json::json!({
            "op": "planSteps", "chatId": lead, "fromChatId": lead,
            "steps": [
                { "title": "Check the API", "role": "test" },
                { "title": "Write the docs", "role": "worker" },
            ],
        }))
        .await;
    }
    let bad = zeron_rpc::RpcService::handle(
        &*rpc,
        zeron_rpc::methods::MUTATE,
        serde_json::json!({
            "op": "planSteps", "chatId": "lead-1", "fromChatId": "lead-1",
            "steps": [{ "title": "Plan", "role": "planner" }],
        }),
    )
    .await;
    assert!(bad.is_err(), "an unknown step role is refused");
    let check = step_titled("lead-1", "Check the API");
    assert_eq!(check.role.as_deref(), Some("validator"));
    let docs = step_titled("lead-1", "Write the docs");
    mutate(serde_json::json!({
        "op": "editPlan", "chatId": "lead-1",
        "steps": [
            { "stepId": check.id, "title": "Check the whole API" },
            { "title": "Write the docs", "notes": "README" },
        ],
        "removeStepIds": [docs.id],
    }))
    .await;
    let check = step_titled("lead-1", "Check the whole API");
    assert_eq!(
        check.role.as_deref(),
        Some("validator"),
        "an edit keeps the role"
    );
    let docs = step_titled("lead-1", "Write the docs");
    assert_eq!(
        docs.role.as_deref(),
        Some("worker"),
        "a re-added namesake keeps the role"
    );

    for lead in ["lead-1", "lead-2"] {
        mutate(serde_json::json!({ "op": "approvePlan", "chatId": lead })).await;
    }
    let run = |lead: &str, step: &zeron_proto::TaskStep| {
        call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({ "ownerChatId": lead, "task": format!("do: {}", step.title), "stepId": step.id }),
        )
    };
    let thread = run("lead-1", &check).await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    let config = rig
        .core
        .workspace
        .chat(&thread)
        .unwrap()
        .unwrap()
        .config
        .unwrap();
    assert_eq!(config.harness, HarnessId::ClaudeCode);
    assert_eq!(config.model.as_deref(), Some("claude-haiku-5-5"));
    let route = delegation(&rig.core, &thread).route.expect("step route");
    assert_eq!(route.source, "routed");
    assert_eq!(route.role.as_deref(), Some("validator"));

    let same = step_titled("lead-2", "Check the API");
    let thread = run("lead-2", &same).await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    let lead = rig.core.workspace.chat("lead-2").unwrap().unwrap();
    let child = rig.core.workspace.chat(&thread).unwrap().unwrap();
    assert_eq!(
        child.config.map(|c| (c.harness, c.model)),
        lead.config.map(|c| (c.harness, c.model)),
        "a same-agents mission skips routing"
    );
    assert_eq!(delegation(&rig.core, &thread).route, None);

    let chosen = serde_json::json!({ "harness": "claude-code", "model": "claude-opus-5-5", "reasoning": "high" });
    let lead2_docs = step_titled("lead-2", "Write the docs");
    for (lead, step) in [("lead-1", &docs), ("lead-2", &lead2_docs)] {
        mutate(serde_json::json!({
            "op": "editPlan", "chatId": lead,
            "steps": [{ "stepId": step.id, "title": step.title, "target": chosen }],
        }))
        .await;
    }
    let docs = step_titled("lead-1", "Write the docs");
    assert_eq!(
        docs.target.as_ref().and_then(|t| t.model.as_deref()),
        Some("claude-opus-5-5")
    );
    let thread = run("lead-1", &docs).await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    let config = rig
        .core
        .workspace
        .chat(&thread)
        .unwrap()
        .unwrap()
        .config
        .unwrap();
    assert_eq!(
        (config.harness, config.model.as_deref(), config.reasoning),
        (
            HarnessId::ClaudeCode,
            Some("claude-opus-5-5"),
            Some(ReasoningLevel::High)
        ),
        "the step's own agent beats its worker route"
    );
    assert_eq!(delegation(&rig.core, &thread).route, None);
    let thread = call(
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead-2", "task": "do the docs", "stepId": lead2_docs.id, "harness": "mock" }),
    )
    .await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    let child = rig.core.workspace.chat(&thread).unwrap().unwrap();
    assert_eq!(
        child.config.map(|c| c.harness),
        Some(HarnessId::Mock),
        "a target on the call beats the step's own agent"
    );

    mutate(serde_json::json!({
        "op": "editPlan", "chatId": "lead-1",
        "steps": [{ "title": "Write the changelog", "target": chosen }],
    }))
    .await;
    let changelog = step_titled("lead-1", "Write the changelog");
    let mut routing = rig.core.registry.routing_settings();
    routing.out_of_quota = zeron_engine::routing::OutOfQuota::Ask;
    rig.core.registry.set_routing_settings(routing).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    rig.core
        .sessions
        .quota()
        .note_limit(HarnessId::ClaudeCode, None, Some(now + 3_600_000), now);
    let Err(asked) = zeron_rpc::RpcService::handle(
        &*rpc,
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead-1", "task": "do the changelog", "stepId": changelog.id }),
    )
    .await
    else {
        panic!("a step on an exhausted harness started");
    };
    assert!(
        asked.to_string().contains("quota_exhausted"),
        "a step's own agent out of quota takes the routed path: {asked}"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_delegated_child_is_owned_hidden_and_starts_from_the_task_alone() {
    let rig = rig(Duration::from_millis(5));
    let mut params = delegate("audit the login flow");
    params.role = Some("review".into());
    let view = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .expect("delegate");
    let row = rig.core.workspace.chat(&view.task_id).unwrap().unwrap();
    let d = row.delegation.expect("delegation");
    assert_eq!(d.delegated_by_chat_id, "lead");
    assert_eq!(d.depth, 1);
    assert_eq!(row.created_by_chat_id.as_deref(), Some("lead"));
    assert_eq!(row.child_kind, Some(zeron_proto::ChildKind::Subagent));
    assert_eq!(row.title.as_deref(), Some("audit the login flow"));
    wait_for(
        || !rig.prompts.lock().unwrap().is_empty(),
        "the child's first turn",
    )
    .await;
    assert_eq!(
        rig.prompts.lock().unwrap()[0],
        "Act as the validator sub-agent for this task.\n\naudit the login flow",
        "no owner history and no peer framing"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_forwarded_task_is_the_persons_last_message_under_the_owners_note() {
    let rig = rig(Duration::from_millis(5));
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let forward = serde_json::json!({
        "ownerChatId": "lead", "task": "Use the checklist.", "forward": true, "role": "review"
    });
    let refused = client
        .call(zeron_rpc::methods::DELEGATE_TASK, forward.clone())
        .await
        .expect_err("nothing to forward yet");
    assert!(refused.to_string().contains("no message from the person"), "{refused}");
    client
        .call(
            zeron_rpc::methods::QUEUE_MESSAGE,
            serde_json::json!({ "chatId": "lead", "text": "Audit the login flow", "attachments": ["/tmp/spec.txt"] }),
        )
        .await
        .expect("the person's message");
    wait_for(
        || !rig.prompts.lock().unwrap().is_empty(),
        "the lead's turn",
    )
    .await;
    let row = delegate_rpc(&rig, forward).await;
    assert_eq!(row.title.as_deref(), Some("Audit the login flow"));
    wait_for(
        || rig.prompts.lock().unwrap().len() > 1,
        "the child's first turn",
    )
    .await;
    let entries = rig.core.doc_host.open(&row.id).unwrap().doc().read_entries().unwrap();
    let zeron_doc::MessagePart::Text { text, .. } = &entries[0].parts[0] else {
        panic!("the child's task is text")
    };
    let split = zeron_proto::agent_messages::forwarded(text).expect("a forwarded message");
    assert_eq!(split.by.chat_id, "lead");
    assert_eq!(
        split.note,
        Some("Act as the validator sub-agent for this task.\n\nUse the checklist.")
    );
    assert!(split.message.starts_with("Audit the login flow\n\n"), "{}", split.message);
    assert!(split.message.ends_with("- /tmp/spec.txt"), "{}", split.message);
    assert!(rig.prompts.lock().unwrap()[1].contains(text.as_str()));
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_delegated_child_takes_the_model_options_it_was_given() {
    let rig = rig(Duration::from_millis(5));
    let mut params = delegate("try the fast tier");
    params.profile.model_options = Some(
        serde_json::json!({ "speed": "fast" })
            .as_object()
            .cloned()
            .unwrap(),
    );
    params.profile.instructions = Some("Review only.".into());
    let view = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .expect("delegate");
    let row = rig.core.workspace.chat(&view.task_id).unwrap().unwrap();
    let config = row.config.expect("child config");
    assert_eq!(config.model_options["speed"], "fast");
    assert_eq!(config.instructions, "Review only.");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_delegated_child_names_its_own_profile_never_the_owners() {
    let rig = rig(Duration::from_millis(5));
    rig.core
        .workspace
        .set_chat_config(
            "lead",
            &zeron_proto::ChatConfig {
                harness: HarnessId::Mock,
                model: None,
                reasoning: None,
                unrecognized_reasoning: None,
                model_options: Default::default(),
                sandbox: SandboxLevel::WorkspaceWrite,
                unrecognized_sandbox: None,
                access: Default::default(),
                plan: false,
                instructions: "Plan only.".into(),
                profile_id: Some("planner".into()),
                instance_id: None,
                disabled_tools: Vec::new(),
                mission: None,
                tandem: None,
            },
        )
        .unwrap();
    let child_profile = |task: &str, profile: Option<&str>| {
        let mut params = delegate(task);
        params.profile.profile_id = profile.map(str::to_string);
        params.profile.instructions = profile.map(|_| "Review only.".to_string());
        let core = &rig.core;
        async move {
            let view = core
                .doc_host
                .delegate_task(params, Default::default())
                .await
                .expect("delegate");
            let row = core.workspace.chat(&view.task_id).unwrap().unwrap();
            row.config.expect("child config").profile_id
        }
    };
    assert_eq!(
        child_profile("review it", Some("reviewer"))
            .await
            .as_deref(),
        Some("reviewer")
    );
    assert_eq!(child_profile("just do it", None).await, None);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_finished_child_wakes_its_idle_owner_once_and_only_its_owner_reads_it() {
    let rig = rig(Duration::from_millis(5));
    let view = rig
        .core
        .doc_host
        .delegate_task(delegate("count the tests"), Default::default())
        .await
        .expect("delegate");
    let child = view.task_id.clone();
    assert!(
        view.delegated_task_id.is_some(),
        "a supervised task of its own"
    );
    wait_for(|| wakes(&rig.core, "lead").len() == 1, "the owner's wake").await;
    wait_for(|| idle(&rig.core, "lead"), "the owner's wake turn").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let told = wakes(&rig.core, "lead");
    assert_eq!(told.len(), 1, "one wake, carrying the child's reply");
    assert!(told[0].contains("noted"), "{}", told[0]);
    assert!(
        told[0].contains(&format!("{child}: Turn: "))
            && told[0].contains(", 0 tool calls, 0 failed."),
        "the facts line rides the wake: {}",
        told[0]
    );
    assert!(
        !entries(&rig.core, "lead")
            .iter()
            .any(|e| e.from_chat_id.as_deref() == Some(child.as_str())),
        "no second, queued wake"
    );
    let d = delegation(&rig.core, &child);
    assert_eq!(d.status, zeron_proto::DelegationStatus::Completed);
    let told = order(&rig.core, &child).expect("the work it was given");
    assert_eq!(told.delivery, zeron_proto::DeliveryState::Acknowledged);

    let read = rig
        .core
        .doc_host
        .task_status("lead", &child)
        .unwrap();
    assert_eq!(read.work_state, "result_available");
    assert_eq!(read.status, "completed");
    assert_eq!(read.summary.as_deref(), Some("noted"));
    assert!(
        rig.core
            .doc_host
            .task_status("someone-else", &child)
            .is_err(),
        "only the owner reads its task"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn stop_subagents_stops_an_owners_child_and_disposes_its_result() {
    let rig = rig(Duration::from_millis(150));
    queue_human_run(&rig.core, "lead", "cmd-1", "msg-1");
    wait_for(
        || {
            rig.core
                .sessions
                .session_status("lead")
                .is_some_and(|s| s.status == SessionStatus::Working)
        },
        "the owner's turn",
    )
    .await;
    let child = rig
        .core
        .doc_host
        .delegate_task(delegate("long job"), Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(|| working(&rig.core, &child), "the child's turn").await;
    queue_interrupt(&rig.core, "lead");
    wait_for(|| !working(&rig.core, "lead"), "the owner's turn to stop").await;
    assert!(working(&rig.core, &child), "the owner's own Stop leaves it running");
    stop_subagents(&rig.core, "lead").await;
    wait_for(
        || !delegation(&rig.core, &child).is_running(),
        "the stop to reach the child",
    )
    .await;
    assert_eq!(
        delegation(&rig.core, &child).status,
        zeron_proto::DelegationStatus::Cancelled
    );
    let task = rig.core.sessions.delegations().of_parent("lead");
    assert_eq!(task[0].delivery_state, zeron_proto::DeliveryState::Disposed);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(wakes(&rig.core, "lead").is_empty(), "no wake after a stop");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_read_child_is_archived_after_its_owners_turn_and_a_kept_one_stays() {
    let rig = rig(Duration::from_millis(100));
    let archived = |id: &str| rig.core.workspace.chat(id).unwrap().unwrap().archived;
    let mut quiet = delegate("quiet job");
    quiet.wake = Some(zeron_proto::DelegationWake::Never);
    let host = &rig.core.doc_host;
    let quiet = host
        .delegate_task(quiet, Default::default())
        .await
        .unwrap()
        .task_id;
    let read = host
        .delegate_task(delegate("read job"), Default::default())
        .await
        .unwrap()
        .task_id;
    let kept = host
        .delegate_task(delegate("kept job"), Default::default())
        .await
        .unwrap()
        .task_id;
    rig.core
        .workspace
        .keep_chat(&kept, "Pick one of its two layouts")
        .unwrap();
    for child in [&quiet, &read, &kept] {
        wait_for(
            || !delegation(&rig.core, child).is_running(),
            "a child to finish",
        )
        .await;
    }
    assert!(!archived(&read), "its owner has not read it yet");
    wait_for(|| archived(&read), "the read child to be archived").await;
    assert!(idle(&rig.core, "lead"));
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!archived(&kept));
    assert!(!archived(&quiet), "nobody was told of it");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_archived_owner_gets_no_wake_and_stays_archived() {
    let rig = rig(Duration::from_millis(30));
    let child = rig
        .core
        .doc_host
        .delegate_task(delegate("quiet job"), Default::default())
        .await
        .unwrap()
        .task_id;
    rig.core.workspace.set_chat_archived("lead", true).unwrap();
    wait_for(
        || !delegation(&rig.core, &child).is_running(),
        "the child to finish",
    )
    .await;
    wait_for(
        || {
            order(&rig.core, &child)
                .is_some_and(|order| order.delivery == zeron_proto::DeliveryState::Disposed)
        },
        "its result to be let go",
    )
    .await;
    assert!(wakes(&rig.core, "lead").is_empty());
    assert!(rig.core.workspace.chat("lead").unwrap().unwrap().archived);
    assert_eq!(queue_len(&rig.core, "lead"), 0);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_never_wake_child_finishes_without_waking_its_idle_owner() {
    let rig = rig(Duration::from_millis(5));
    let mut params = delegate("review the diff");
    params.wake = Some(zeron_proto::DelegationWake::Never);
    let child = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(
        || !delegation(&rig.core, &child).is_running(),
        "the child to finish",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(order(&rig.core, &child), None, "its owner waits for nothing");
    assert_eq!(queue_len(&rig.core, "lead"), 0);
    assert!(entries(&rig.core, "lead").is_empty(), "no wake for a never-wake child");
    let read = rig
        .core
        .doc_host
        .task_status("lead", &child)
        .unwrap();
    assert_eq!(read.summary.as_deref(), Some("noted"));
    rig.core.shutdown().await;
}

fn compare_agents() -> serde_json::Value {
    let mock = serde_json::to_value(HarnessId::Mock).unwrap();
    serde_json::json!([{ "harness": mock, "model": "m1" }, { "harness": mock, "model": "m2" }])
}

fn compare_children(started: &serde_json::Value) -> Vec<String> {
    started["children"]
        .as_array()
        .expect("children")
        .iter()
        .map(|child| child["chatId"].as_str().expect("a child chat").to_string())
        .collect()
}

fn compare_prompts(rig: &Rig, tag: &str) -> Vec<String> {
    rig.prompts
        .lock()
        .unwrap()
        .iter()
        .filter(|prompt| prompt.contains(tag))
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_compare_runs_never_waking_children_and_the_next_turn_learns_the_kept_answer() {
    use zeron_proto::compare::methods::{KEEP_COMPARE, START_COMPARE, UNDO_KEEP};
    let rig = rig(Duration::from_millis(5));
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let start = serde_json::json!({
        "ownerChatId": "lead", "text": "Draft the hero", "agents": compare_agents(),
        "clientRequestId": "r1",
    });
    let started = client
        .call(START_COMPARE, start.clone())
        .await
        .expect("start");
    assert_eq!(
        client.call(START_COMPARE, start).await.expect("again"),
        started
    );
    let compare = started["compareId"]
        .as_str()
        .expect("compare id")
        .to_string();
    let kids = compare_children(&started);
    assert_eq!(kids.len(), 2);
    for (order, kid) in kids.iter().enumerate() {
        let d = delegation(&rig.core, kid);
        assert_eq!(d.wake, zeron_proto::DelegationWake::Never);
        let at = d.compare.expect("a compare child");
        assert_eq!((at.id.as_str(), at.order), (compare.as_str(), order as u32));
        let model = rig
            .core
            .workspace
            .chat(kid)
            .unwrap()
            .unwrap()
            .config
            .unwrap()
            .model;
        assert_eq!(model.as_deref(), Some(["m1", "m2"][order]));
    }
    assert!(rig.core.sessions.delegations().waiting_on("lead", None).is_none());
    let asked = entries(&rig.core, "lead");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].id, zeron_proto::compare::prompt_entry_id(&compare));
    let section = rig
        .core
        .workspace
        .sidebar_preferences_snapshot()
        .sections
        .into_iter()
        .find(|section| section.id == format!("compare-{compare}"))
        .expect("a sidebar group");
    assert_eq!(section.name, "Compare: Draft the hero");
    assert_eq!(section.session_ids.len(), 2);
    wait_for(
        || {
            kids.iter()
                .all(|kid| !delegation(&rig.core, kid).is_running())
        },
        "both answers",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        entries(&rig.core, "lead").len(),
        1,
        "the source chat ran no turn"
    );
    assert_eq!(queue_len(&rig.core, "lead"), 0);
    assert!(!working(&rig.core, "lead"));
    assert!(rig.core.sessions.delegations().waiting_on("lead", None).is_none());
    assert_eq!(compare_prompts(&rig, "<compare_boundary>").len(), 2);

    let kept = client
        .call(KEEP_COMPARE, serde_json::json!({ "chatId": kids[1] }))
        .await
        .expect("keep");
    assert_eq!(
        kept,
        serde_json::json!({ "status": "kept", "merged": false })
    );
    assert!(
        client
            .call(KEEP_COMPARE, serde_json::json!({ "chatId": kids[0] }))
            .await
            .is_err(),
        "one answer kept at a time"
    );
    queue_human_run(&rig.core, "lead", "run-1", "msg-1");
    wait_for(
        || !compare_prompts(&rig, "<compare_results>").is_empty(),
        "the next turn",
    )
    .await;
    let told = compare_prompts(&rig, "<compare_results>").remove(0);
    assert!(told.contains("Draft the hero"), "{told}");
    assert!(
        told.contains(&format!(
            "kept the answer of {} · m2",
            HarnessId::Mock.display_name()
        )),
        "{told}"
    );
    assert!(told.contains("noted"), "{told}");
    let at = delegation(&rig.core, &kids[1]).compare.unwrap();
    assert!(at.kept.expect("kept").carried);
    wait_for(|| idle(&rig.core, "lead"), "the turn to end").await;
    queue_run(&rig.core, "lead", "run-2", "msg-2", "and then");
    wait_for(
        || {
            rig.prompts
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("and then"))
        },
        "a later turn",
    )
    .await;
    assert_eq!(
        compare_prompts(&rig, "<compare_results>").len(),
        1,
        "told once"
    );

    let undone = client
        .call(UNDO_KEEP, serde_json::json!({ "chatId": kids[1] }))
        .await
        .expect("undo");
    assert_eq!(
        undone,
        serde_json::json!({ "reset": false, "mergeStays": false })
    );
    assert!(
        delegation(&rig.core, &kids[1])
            .compare
            .unwrap()
            .kept
            .is_none()
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_failed_compare_child_runs_its_request_again_on_retry() {
    use zeron_proto::compare::methods::{RETRY_COMPARE, START_COMPARE};
    let rig = rig(Duration::from_millis(5));
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    queue_run(&rig.core, "lead", "run-0", "msg-0", "Fix calc.py and USE TOOLS");
    wait_for(
        || entries(&rig.core, "lead").len() == 2 && idle(&rig.core, "lead"),
        "the source chat's turn",
    )
    .await;
    let started = client
        .call(
            START_COMPARE,
            serde_json::json!({ "ownerChatId": "lead", "text": "Draft the hero. HOLD UNTIL STOPPED", "agents": compare_agents() }),
        )
        .await
        .expect("start");
    let kid = compare_children(&started).remove(0);
    wait_for(|| working(&rig.core, &kid), "the child to start").await;
    wait_for(
        || compare_prompts(&rig, "HOLD UNTIL STOPPED").len() == 2,
        "both agents to be asked",
    )
    .await;
    queue_interrupt(&rig.core, &kid);
    wait_for(
        || !delegation(&rig.core, &kid).is_running(),
        "the child to stop",
    )
    .await;
    assert_ne!(
        delegation(&rig.core, &kid).status,
        zeron_proto::DelegationStatus::Completed
    );
    client
        .call(RETRY_COMPARE, serde_json::json!({ "chatId": kid }))
        .await
        .expect("retry");
    assert!(delegation(&rig.core, &kid).is_running());
    wait_for(
        || delegation(&rig.core, &kid).status == zeron_proto::DelegationStatus::Completed,
        "the retried answer",
    )
    .await;
    let asked = entries(&rig.core, &kid)
        .iter()
        .filter(|entry| entry.role == MessageRole::User)
        .count();
    assert_eq!(asked, 2, "the request ran again in the same chat");
    assert_eq!(entries(&rig.core, "lead").len(), 3);
    let told = compare_prompts(&rig, "<compare_context>");
    assert_eq!(told.len(), 3, "both agents, and the retry");
    for prompt in &told {
        assert!(prompt.contains("User: Fix calc.py"), "{prompt}");
        assert!(prompt.contains("return a - b"), "a tool's result: {prompt}");
        assert!(prompt.contains("Assistant: noted"), "{prompt}");
        assert!(!prompt.contains("hunter2"), "what was typed stays out");
    }
    rig.core.shutdown().await;
}

fn scratch_git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn a_kept_compare_answer_merges_its_worktree_into_a_clean_checkout_and_undo_resets_it() {
    use zeron_proto::compare::methods::{KEEP_COMPARE, START_COMPARE, UNDO_KEEP};
    let rig = rig(Duration::from_millis(5));
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Test"],
        &["config", "user.email", "test@example.com"],
    ] {
        scratch_git(&repo, args);
    }
    std::fs::write(repo.join("a.md"), "one\n").unwrap();
    scratch_git(&repo, &["add", "-A"]);
    scratch_git(&repo, &["commit", "-q", "-m", "base"]);
    let base = scratch_git(&repo, &["rev-parse", "HEAD"]);
    rig.core
        .repos
        .set_worktree_settings(zeron_proto::WorktreeSettings {
            use_custom_directory: true,
            custom_directory: Some(dir.path().join("worktrees").to_string_lossy().into()),
        })
        .await
        .unwrap();
    rig.core
        .workspace
        .create_chat(
            "src",
            Some("space-tt"),
            None,
            None,
            Some(repo.to_string_lossy().into()),
        )
        .unwrap();
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let started = client
        .call(
            START_COMPARE,
            serde_json::json!({ "ownerChatId": "src", "text": "Draft the hero", "agents": compare_agents() }),
        )
        .await
        .expect("start");
    let kids = compare_children(&started);
    wait_for(
        || {
            kids.iter()
                .all(|kid| delegation(&rig.core, kid).compare.unwrap().files.is_some())
        },
        "both answers counted",
    )
    .await;
    let kid = rig.core.workspace.chat(&kids[0]).unwrap().unwrap();
    let worktree = std::path::PathBuf::from(kid.cwd.clone().expect("a worktree"));
    assert_ne!(worktree, repo);
    let at = delegation(&rig.core, &kid.id).compare.unwrap();
    assert_eq!(
        (at.base.as_deref(), at.files),
        (Some(base.as_str()), Some(0))
    );

    std::fs::write(worktree.join("hero.md"), "kept\n").unwrap();
    std::fs::write(repo.join("a.md"), "unsaved\n").unwrap();
    let dirty = client
        .call(KEEP_COMPARE, serde_json::json!({ "chatId": kid.id }))
        .await
        .expect("keep");
    assert_eq!(dirty, serde_json::json!({ "status": "dirty" }));
    assert!(
        delegation(&rig.core, &kid.id)
            .compare
            .unwrap()
            .kept
            .is_none()
    );
    scratch_git(&repo, &["checkout", "--", "a.md"]);
    let kept = client
        .call(KEEP_COMPARE, serde_json::json!({ "chatId": kid.id }))
        .await
        .expect("keep");
    assert_eq!(kept["status"], "kept");
    assert_eq!(kept["merged"], true);
    assert_eq!(kept["merge"]["files"], serde_json::json!(["hero.md"]));
    assert_eq!(kept["merge"]["preHead"], base.as_str());
    assert!(repo.join("hero.md").exists());
    let undone = client
        .call(UNDO_KEEP, serde_json::json!({ "chatId": kid.id }))
        .await
        .expect("undo");
    assert_eq!(
        undone,
        serde_json::json!({ "reset": true, "mergeStays": false })
    );
    assert_eq!(scratch_git(&repo, &["rev-parse", "HEAD"]), base);
    assert!(!repo.join("hero.md").exists());
    rig.core.shutdown().await;
}

const LEAVE_RUNNING: &str = "LEAVE IT RUNNING: ";

/// A prompt starting with [`LEAVE_RUNNING`] ends its turn with one background
/// process named by the rest; the test ends it through the captured turn.
struct BackgroundHarness {
    prompts: Arc<Mutex<Vec<String>>>,
    turns: Arc<Mutex<Vec<zeron_harness::TurnControl>>>,
}

#[async_trait]
impl Harness for BackgroundHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Background"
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
    fn compaction(&self) -> Compaction {
        Compaction::SlashText("/compact".into())
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.prompts.lock().unwrap().push(request.prompt.clone());
        let left = request
            .prompt
            .strip_prefix(LEAVE_RUNNING)
            .map(str::to_owned);
        if left.is_some() {
            self.turns.lock().unwrap().push(controls.turn.clone());
        }
        let RunControls {
            mut steering,
            interrupt,
            turn,
            ..
        } = controls;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<AgentEvent>();
        let done = || AgentEvent::Done {
            status: DoneStatus::Completed,
            result: None,
            error: None,
            session_id: Some("hs-bg".into()),
        };
        let prompts = self.prompts.clone();
        tokio::spawn(async move {
            let _ = tx.send(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "bg-1".into(),
                tools: vec![],
                cwd: "/tmp".into(),
                session_id: "hs-bg".into(),
                assistant_message_id: "a-bg".into(),
            });
            let _ = tx.send(AgentEvent::TextDelta {
                text: "ending the turn; it keeps running".into(),
            });
            if let Some(label) = &left {
                turn.set_background_processes(vec![zeron_proto::BackgroundTask {
                    id: "bg-1".into(),
                    command: "node job.js".into(),
                    description: Some(label.clone()),
                    ..Default::default()
                }]);
                turn.set_background(1);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let _ = tx.send(done());
            loop {
                tokio::select! {
                    () = interrupt.cancelled() => break,
                    message = steering.recv() => {
                        let Some(message) = message else { break };
                        prompts.lock().unwrap().push(message.prompt);
                        let _ = tx.send(AgentEvent::Steered {
                            assistant_message_id: None,
                            next_assistant_message_id: None,
                        });
                        let _ = tx.send(AgentEvent::TextDelta { text: "noted".into() });
                        let _ = tx.send(done());
                    }
                }
            }
            turn.set_background_processes(Vec::new());
            turn.set_background(0);
            if interrupt.is_cancelled() {
                let _ = tx.send(AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: None,
                    session_id: Some("hs-bg".into()),
                });
            }
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (Ok(event), rx))
        })
        .boxed())
    }
}

#[tokio::test]
async fn a_child_idle_with_a_live_background_command_hands_back_only_when_it_ends_or_at_the_cap() {
    // SAFETY: only the background children of this test hold on either knob.
    unsafe {
        std::env::set_var("ZERON_BACKGROUND_HOLD_MS", "1500");
        std::env::set_var("ZERON_WAKE_GRACE_MS", "200");
    }
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let turns = Arc::new(Mutex::new(Vec::new()));
    let rig = rig_on(Arc::new(BackgroundHarness {
        prompts: prompts.clone(),
        turns: turns.clone(),
    }));
    let woke = |child: &str| {
        wakes(&rig.core, "lead")
            .iter()
            .filter(|w| w.contains(child))
            .count()
    };
    let battery = rig
        .core
        .doc_host
        .delegate_task(
            delegate(&format!("{LEAVE_RUNNING}Run the stuck-enemy battery")),
            Default::default(),
        )
        .await
        .unwrap()
        .task_id;
    wait_for(
        || turns.lock().unwrap().len() == 1 && idle(&rig.core, &battery),
        "the battery's turn to end",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        delegation(&rig.core, &battery).is_running(),
        "a turn that left its battery running is not the task's end"
    );
    assert_eq!(woke(&battery), 0, "no handback while the battery runs");

    let ended = turns.lock().unwrap()[0].clone();
    ended.set_background_processes(Vec::new());
    ended.set_background(0);
    wait_for(
        || woke(&battery) == 1,
        "the handback once the battery ended",
    )
    .await;
    assert_eq!(
        delegation(&rig.core, &battery).status,
        zeron_proto::DelegationStatus::Completed
    );
    assert!(
        wakes(&rig.core, "lead")
            .iter()
            .filter(|w| w.contains(&battery))
            .all(|w| !w.contains("background command still running")),
        "an ordinary finish"
    );

    let server = rig
        .core
        .doc_host
        .delegate_task(
            delegate(&format!("{LEAVE_RUNNING}Start the dev server")),
            Default::default(),
        )
        .await
        .unwrap()
        .task_id;
    wait_for(
        || turns.lock().unwrap().len() == 2 && idle(&rig.core, &server),
        "the server's turn to end",
    )
    .await;
    assert!(delegation(&rig.core, &server).is_running());
    wait_for(|| woke(&server) == 1, "the handback at the cap").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(woke(&server), 1, "the capped handback goes out once");
    let told: Vec<String> = wakes(&rig.core, "lead")
        .into_iter()
        .filter(|w| w.contains(&server))
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("ago; background command still running: Start the dev server."),
        "{}",
        told[0]
    );
    rig.core.shutdown().await;
}

const FOLLOW_UP_REPLY: &str = "Because the handle outlives the request.";

fn wakes(core: &EngineCore, chat_id: &str) -> Vec<String> {
    entries(core, chat_id)
        .into_iter()
        .filter(|entry| entry.role == MessageRole::User)
        .filter_map(|entry| match entry.parts.first() {
            Some(zeron_doc::MessagePart::Text { text, .. }) => Some(text.clone()),
            _ => None,
        })
        .filter(|text| zeron_proto::delegation::wake_notice(text).is_some())
        .collect()
}

fn order(core: &EngineCore, chat_id: &str) -> Option<zeron_proto::Order> {
    core.workspace.chat(chat_id).unwrap().unwrap().order
}

fn prompts_equal(rig: &Rig, text: &str) -> usize {
    rig.prompts
        .lock()
        .unwrap()
        .iter()
        .filter(|p| facts_free(p) == text)
        .count()
}

fn settled(core: &EngineCore, chat_id: &str) -> bool {
    core.workspace
        .chat(chat_id)
        .unwrap()
        .unwrap()
        .settled_at(zeron_proto::SETTLE_AFTER_DAYS_DEFAULT, chrono::Utc::now())
        .is_some()
}

#[tokio::test]
async fn a_finished_child_sent_more_work_runs_again_and_wakes_its_owner_with_only_the_new_reply() {
    let rig = rig(Duration::from_millis(100));
    let child = rig
        .core
        .doc_host
        .delegate_task(delegate("count the tests"), Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(|| wakes(&rig.core, "lead").len() == 1, "the first wake").await;
    wait_for(|| idle(&rig.core, "lead"), "the owner's first wake turn").await;
    assert!(wakes(&rig.core, "lead")[0].contains("noted"));
    let first = delegation(&rig.core, &child);
    assert_eq!(first.status, zeron_proto::DelegationStatus::Completed);
    rig.core.workspace.set_chat_settled(&child, true).unwrap();
    assert!(settled(&rig.core, &child));

    let sent = rig
        .core
        .doc_host
        .queue_thread_message(&child, Some("lead"), "FOLLOW-UP: which ones are slow?")
        .await
        .unwrap();
    wait_for(
        || working(&rig.core, &child) && delegation(&rig.core, &child).is_running(),
        "the second run to re-open the task",
    )
    .await;
    let reopened = delegation(&rig.core, &child);
    assert_eq!(
        reopened.anchor, sent,
        "the new run is anchored on its message"
    );
    assert!(
        rig.prompts
            .lock()
            .unwrap()
            .iter()
            .any(|prompt| prompt == "FOLLOW-UP: which ones are slow?"),
        "the owner's follow-up reaches the child as its user's words, unframed"
    );
    assert_eq!(reopened.completed_at, None);
    let tasks = rig.core.sessions.delegations().of_parent("lead");
    assert_eq!(tasks.len(), 2, "the follow-up is a task of its own");
    assert_eq!(tasks[1].message_id, sent);
    let read = rig
        .core
        .doc_host
        .task_status("lead", &child)
        .unwrap();
    assert_eq!(
        (read.status, read.work_state, read.summary),
        ("running", "working", None)
    );
    assert!(
        !settled(&rig.core, &child),
        "the new message unsettles it as any message does"
    );

    wait_for(|| wakes(&rig.core, "lead").len() == 2, "the second wake").await;
    wait_for(|| idle(&rig.core, "lead"), "the owner's second wake turn").await;
    let second = wakes(&rig.core, "lead").remove(1);
    assert!(
        second.contains(FOLLOW_UP_REPLY) && !second.contains("noted"),
        "{second}"
    );
    let done = delegation(&rig.core, &child);
    assert_eq!(done.status, zeron_proto::DelegationStatus::Completed);
    assert_eq!(done.anchor, sent);

    let compacted = rig.core.sessions.compact(&child, None).await.unwrap();
    assert!(compacted.compacted, "{compacted:?}");
    wait_for(|| idle(&rig.core, &child), "the compaction to end").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        delegation(&rig.core, &child),
        done,
        "a compaction is not a new run"
    );
    assert_eq!(wakes(&rig.core, "lead").len(), 2);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_never_wake_child_runs_again_unannounced_and_a_cancelled_one_stays_cancelled() {
    let rig = rig(Duration::from_millis(100));
    let mut params = delegate("review the diff");
    params.wake = Some(zeron_proto::DelegationWake::Never);
    let quiet = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .unwrap()
        .task_id;
    let stopped = rig
        .core
        .doc_host
        .delegate_task(delegate("long job"), Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(|| working(&rig.core, &stopped), "the second child's turn").await;
    rig.core
        .doc_host
        .task_cancel("lead", &stopped)
        .await
        .unwrap();
    wait_for(
        || {
            !delegation(&rig.core, &quiet).is_running()
                && delegation(&rig.core, &stopped).status
                    == zeron_proto::DelegationStatus::Cancelled
        },
        "both children to settle",
    )
    .await;
    let cancelled = delegation(&rig.core, &stopped);

    let sent = rig
        .core
        .doc_host
        .queue_thread_message(&quiet, Some("lead"), "FOLLOW-UP: and the tests?")
        .await
        .unwrap();
    queue_human_run(&rig.core, &stopped, "cmd-again", "msg-again");
    wait_for(
        || delegation(&rig.core, &quiet).anchor == sent && working(&rig.core, &stopped),
        "the never-wake child to re-open and the cancelled one to run",
    )
    .await;
    assert_eq!(delegation(&rig.core, &stopped), cancelled);
    wait_for(
        || {
            !delegation(&rig.core, &quiet).is_running()
                && idle(&rig.core, &quiet)
                && idle(&rig.core, &stopped)
        },
        "both runs to end",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let quiet_done = delegation(&rig.core, &quiet);
    assert_eq!(quiet_done.status, zeron_proto::DelegationStatus::Completed);
    assert_eq!(order(&rig.core, &quiet), None);
    assert_eq!(
        delegation(&rig.core, &stopped),
        cancelled,
        "a cancelled task never re-opens"
    );
    assert!(
        !wakes(&rig.core, "lead").iter().any(|wake| wake.contains(quiet.as_str())),
        "a never-wake child re-opens without a wake"
    );
    assert_eq!(queue_len(&rig.core, "lead"), 0);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_cancelled_child_resumed_by_its_owner_runs_again_and_wakes_it() {
    let rig = rig(Duration::from_millis(150));
    let child = rig
        .core
        .doc_host
        .delegate_task(delegate("long job"), Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(|| working(&rig.core, &child), "the child's turn").await;
    rig.core.doc_host.task_cancel("lead", &child).await.unwrap();
    wait_for(
        || {
            delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Cancelled
                && idle(&rig.core, &child)
        },
        "the cancel to settle",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        wakes(&rig.core, "lead").is_empty(),
        "no wake after a cancel"
    );

    rig.core
        .doc_host
        .queue_thread_message(&child, Some("lead"), zeron_proto::RESUME_PROMPT)
        .await
        .unwrap();
    wait_for(
        || wakes(&rig.core, "lead").len() == 1,
        "the owner's wake after the resume",
    )
    .await;
    assert_eq!(
        prompts_with(&rig, zeron_proto::RESUME_PROMPT).len(),
        1,
        "the same chat ran the resume"
    );
    assert!(
        !wakes(&rig.core, "lead")[0].contains("cancelled"),
        "the wake tells the resumed run's result"
    );
    let read = rig
        .core
        .doc_host
        .task_status("lead", &child)
        .unwrap();
    assert_eq!(
        (delegation(&rig.core, &child).status, read.status),
        (zeron_proto::DelegationStatus::Completed, "completed"),
        "the owner's resume re-opens the task"
    );
    rig.core.shutdown().await;
}

fn queue_steer(core: &EngineCore, chat_id: &str, command_id: &str, prompt: &str) {
    core.doc_host
        .open(chat_id)
        .expect("open chat")
        .doc()
        .queue_command(&SessionCommandEntry {
            id: command_id.into(),
            payload: SessionCommandPayload::Steer {
                prompt: prompt.into(),
                message_id: Some(format!("msg-{command_id}")),
            },
            issued_by: "viewer".into(),
            issued_at: chrono::Utc::now().timestamp_millis(),
            based_on: None::<CommandBasedOn>,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        })
        .expect("queue command");
}

#[tokio::test]
async fn the_persons_message_in_a_running_child_tells_its_owner_once_and_a_creator_never() {
    let rig = rig_with(Duration::from_millis(300), true);
    let view = rig
        .core
        .doc_host
        .delegate_task(delegate("map the auth flow"), Default::default())
        .await
        .expect("delegate");
    let child = view.task_id.clone();
    wait_for(|| working(&rig.core, &child), "the child's turn").await;
    rig.core
        .doc_host
        .queue_thread_message(&child, None, "The Supervisor decided the open item")
        .await
        .unwrap();
    queue_steer(&rig.core, &child, "cmd-p", "also check the refresh token");
    let note = "The person wrote directly in";
    wait_for(|| !prompts_with(&rig, note).is_empty(), "the owner's note").await;
    let sent = prompts_with(&rig, note).remove(0);
    assert!(
        sent.contains(&format!("your delegated task {child} (")),
        "{sent}"
    );
    assert!(
        sent.contains("<agent-response>\nalso check the refresh token\n</agent-response>"),
        "{sent}"
    );

    rig.core
        .workspace
        .create_chat_from("opened", Some("space-tt"), None, None, None, Some("lead"))
        .unwrap();
    queue_human_run(&rig.core, "opened", "cmd-o", "msg-o");
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Completed,
        "the child to finish",
    )
    .await;
    wait_for(
        || {
            entries(&rig.core, "opened")
                .iter()
                .any(|entry| entry.role == MessageRole::Assistant)
                && idle(&rig.core, "opened")
                && idle(&rig.core, "lead")
        },
        "the opened thread's turn and the owner's",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        prompts_with(&rig, note).len(),
        1,
        "one note for the steer, none for an engine message, the child's own task or an opened thread"
    );
    rig.core.shutdown().await;
}

const REVIEW_REPLY: &str = "Looked it over.\n\n```zeron-review\n[{\"path\":\"src/a.rs\",\"line\":3,\"severity\":\"bug\",\"title\":\"Unwrap panics\"},{\"path\":\"src/b.rs\",\"line\":9,\"severity\":\"risk\",\"title\":\"Leaks a handle\"},{\"path\":\"src/c.rs\",\"line\":1,\"severity\":\"nit\",\"title\":\"Typo\"}]\n```\n";

fn review_rig() -> Rig {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let rig = rig_on(Arc::new(RecordingHarness {
        id: HarnessId::Mock,
        prompts: prompts.clone(),
        attachments: Arc::default(),
        steers: Arc::default(),
        steerable: false,
        step_delay: Duration::from_millis(5),
        reply: REVIEW_REPLY,
    }));
    Rig { prompts, ..rig }
}

async fn finished_child(rig: &Rig, request: &str, wake: zeron_proto::DelegationWake) -> String {
    let mut params = delegate("review the diff");
    params.client_request_id = Some(request.into());
    params.wake = Some(wake);
    let child = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(
        || !delegation(&rig.core, &child).is_running(),
        "the child to finish",
    )
    .await;
    child
}

#[tokio::test]
async fn resolving_findings_checks_the_owner_the_review_the_ids_and_the_notes() {
    let rig = review_rig();
    let review = finished_child(
        &rig,
        "zeron-review:uncommitted:n1",
        zeron_proto::DelegationWake::Never,
    )
    .await;
    let plain = finished_child(&rig, "plain-1", zeron_proto::DelegationWake::Never).await;
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    let resolve = |owner: &str, task: &str, findings: serde_json::Value| {
        let client = &client;
        let params =
            serde_json::json!({ "ownerChatId": owner, "taskId": task, "findings": findings });
        async move {
            client
                .call(zeron_rpc::methods::RESOLVE_REVIEW_FINDINGS, params)
                .await
        }
    };
    let fixed = serde_json::json!([{ "id": "F1", "outcome": "fixed", "commit": "abc1234" }]);
    let refused = |result: Result<serde_json::Value, _>| match result {
        Ok(value) => panic!("accepted: {value}"),
        Err(err) => format!("{err:?}"),
    };
    assert!(refused(resolve("stranger", &review, fixed.clone()).await).contains("task_not_found"));
    assert!(refused(resolve("lead", &plain, fixed.clone()).await).contains("not_a_review"));
    assert!(
        refused(
            resolve(
                "lead",
                &review,
                serde_json::json!([{ "id": "F9", "outcome": "fixed" }])
            )
            .await
        )
        .contains("unknown_finding")
    );
    for outcome in ["skipped", "no_change"] {
        assert!(
            refused(
                resolve(
                    "lead",
                    &review,
                    serde_json::json!([
                        { "id": "F1", "outcome": "fixed" },
                        { "id": "F2", "outcome": outcome, "note": "  " }
                    ])
                )
                .await
            )
            .contains("note_required")
        );
    }
    for commit in ["abc123é", "not-hex", "abc"] {
        assert!(
            refused(
                resolve(
                    "lead",
                    &review,
                    serde_json::json!([{ "id": "F1", "outcome": "fixed", "commit": commit }])
                )
                .await
            )
            .contains("invalid_commit")
        );
    }
    assert!(
        delegation(&rig.core, &review).finding_outcomes.is_empty(),
        "a refused call writes nothing"
    );

    let reply = resolve(
        "lead",
        &review,
        serde_json::json!([
            { "id": "F1", "outcome": "fixed", "commit": "abc1234" },
            { "id": "F2", "outcome": "skipped", "note": "Owned by the caller" }
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        reply,
        serde_json::json!({ "resolved": ["F1", "F2"], "open": ["F3"] })
    );
    let reply = resolve(
        "lead",
        &review,
        serde_json::json!([{ "id": "F2", "outcome": "no_change", "note": "Already closed" }]),
    )
    .await
    .unwrap();
    assert_eq!(reply["open"], serde_json::json!(["F3"]));
    let outcomes = delegation(&rig.core, &review).finding_outcomes;
    assert_eq!(
        outcomes["F2"].outcome,
        zeron_proto::FindingOutcomeKind::NoChange,
        "a later call replaces the outcome"
    );
    assert_eq!(outcomes["F1"].commit.as_deref(), Some("abc1234"));

    let reviewed = delegation(&rig.core, &review);
    rig.core
        .doc_host
        .queue_thread_message(&review, Some("lead"), "FOLLOW-UP: why F2?")
        .await
        .unwrap();
    wait_for(
        || prompts_with(&rig, "FOLLOW-UP").len() == 1,
        "the reviewer's follow-up turn",
    )
    .await;
    wait_for(|| idle(&rig.core, &review), "the follow-up to end").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        delegation(&rig.core, &review),
        reviewed,
        "a review never re-opens"
    );
    let view = serde_json::to_value(
        rig.core
            .doc_host
            .task_status("lead", &review)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        view["findings"],
        serde_json::json!([
            { "id": "F1", "severity": "bug", "title": "Unwrap panics", "location": "src/a.rs:3", "outcome": "fixed", "commit": "abc1234" },
            { "id": "F2", "severity": "risk", "title": "Leaks a handle", "location": "src/b.rs:9", "outcome": "no_change", "note": "Already closed" },
            { "id": "F3", "severity": "nit", "title": "Typo", "location": "src/c.rs:1" }
        ])
    );
    assert!(view["next"].as_str().unwrap().contains("resolve_findings"));
    resolve(
        "lead",
        &review,
        serde_json::json!([{ "id": "F3", "outcome": "skipped", "note": "x".repeat(2_500) }]),
    )
    .await
    .unwrap();
    let note = delegation(&rig.core, &review).finding_outcomes["F3"]
        .note
        .clone()
        .unwrap();
    assert_eq!(note.chars().count(), 2_000);
    let plain_view = serde_json::to_value(
        rig.core
            .doc_host
            .task_status("lead", &plain)
            .unwrap(),
    )
    .unwrap();
    assert!(plain_view.get("findings").is_none() && plain_view.get("next").is_none());
    rig.core.shutdown().await;
}

fn reminders(rig: &Rig) -> Vec<String> {
    prompts_with(rig, "call resolve_findings")
}

#[tokio::test]
async fn a_handed_finding_is_named_to_the_owner_in_one_reminder() {
    let rig = review_rig();
    let review = finished_child(
        &rig,
        "zeron-review:uncommitted:n1",
        zeron_proto::DelegationWake::Never,
    )
    .await;
    let client = zeron_rpc::memory_client(rig.core.rpc_service());
    client
        .call(
            zeron_rpc::methods::RESOLVE_REVIEW_FINDINGS,
            serde_json::json!({ "ownerChatId": "lead", "taskId": review, "findings": [{ "id": "F1", "outcome": "fixed" }] }),
        )
        .await
        .unwrap();
    assert!(
        client
            .call(
                zeron_rpc::methods::HAND_REVIEW_FINDINGS,
                serde_json::json!({ "ownerChatId": "lead", "taskId": review, "ids": ["F9"] }),
            )
            .await
            .is_err()
    );
    let handed = client
        .call(
            zeron_rpc::methods::HAND_REVIEW_FINDINGS,
            serde_json::json!({ "ownerChatId": "lead", "taskId": review, "ids": ["F1", "F3"] }),
        )
        .await
        .unwrap();
    assert_eq!(handed["handed"], serde_json::json!(["F1", "F3"]));
    client
        .call(
            zeron_rpc::methods::HAND_REVIEW_FINDINGS,
            serde_json::json!({ "ownerChatId": "lead", "taskId": review, "ids": ["F2"] }),
        )
        .await
        .unwrap();
    let handed = client
        .call(
            zeron_rpc::methods::HAND_REVIEW_FINDINGS,
            serde_json::json!({ "ownerChatId": "lead", "taskId": review, "ids": ["F2"], "withdraw": true }),
        )
        .await
        .unwrap();
    assert_eq!(handed["handed"], serde_json::json!(["F1", "F3"]));
    assert!(
        reminders(&rig).is_empty(),
        "nothing reminds before a prompt"
    );

    queue_human_run(&rig.core, "lead", "c1", "m1");
    wait_for(
        || prompts_with(&rig, "human prompt").len() == 1,
        "the first run",
    )
    .await;
    wait_for(|| idle(&rig.core, "lead"), "the first run to end").await;
    queue_human_run(&rig.core, "lead", "c2", "m2");
    wait_for(
        || prompts_with(&rig, "human prompt").len() == 2,
        "the second run",
    )
    .await;
    let named = reminders(&rig);
    assert_eq!(named.len(), 1, "one reminder: {named:?}");
    assert!(named[0].contains(&format!(
        "Review task {review} has findings for you to resolve: F3."
    )));
    assert_eq!(
        delegation(&rig.core, &review).findings_announced,
        std::collections::BTreeSet::from(["F3".to_string()])
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_agent_started_review_names_its_findings_on_the_wake() {
    let rig = review_rig();
    let review = finished_child(
        &rig,
        "zeron-review:uncommitted:n2",
        zeron_proto::DelegationWake::Always,
    )
    .await;
    wait_for(|| !reminders(&rig).is_empty(), "the wake with its reminder").await;
    wait_for(|| idle(&rig.core, "lead"), "the wake turn").await;
    let named = reminders(&rig);
    let task = order(&rig.core, &review).expect("the lead waits for it").id;
    let told = wakes(&rig.core, "lead");
    let (notice, body) = zeron_proto::delegation::wake_notice(&told[0]).unwrap();
    assert_eq!((&notice.tasks[0].task_id, &notice.tasks[0].chat_id), (&task, &review));
    assert!(body.contains("Unwrap panics"), "{body}");
    assert!(named[0].contains("to resolve: F1, F2, F3."), "{}", named[0]);
    rig.core
        .doc_host
        .resolve_review_findings(
            serde_json::from_value(serde_json::json!({
                "ownerChatId": "lead", "taskId": task, "findings": [{ "id": "F1", "outcome": "fixed" }],
            }))
            .unwrap(),
        )
        .expect("the id its wake names is the review's too");
    assert!(delegation(&rig.core, &review).finding_outcomes.contains_key("F1"));
    queue_human_run(&rig.core, "lead", "c1", "m1");
    wait_for(
        || prompts_with(&rig, "human prompt").len() == 1,
        "the next run",
    )
    .await;
    assert_eq!(reminders(&rig).len(), 1, "named once");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn delegation_limits_and_retries_follow_the_settings() {
    let rig = rig(Duration::from_millis(200));
    let limits = zeron_engine::registry::DelegationSettings {
        max_depth: 1,
        max_running_children: 1,
    };
    let mut first = delegate("one");
    first.client_request_id = Some("k1".into());
    let child = rig
        .core
        .doc_host
        .delegate_task(first.clone(), limits)
        .await
        .unwrap()
        .task_id;
    let again = rig
        .core
        .doc_host
        .delegate_task(first, limits)
        .await
        .unwrap()
        .task_id;
    assert_eq!(
        again, child,
        "a retried clientRequestId returns the same task"
    );
    let err = rig
        .core
        .doc_host
        .delegate_task(delegate("two"), limits)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("child_limit"), "{err}");
    let mut nested = delegate("grandchild");
    nested.owner_chat_id = child.clone();
    let err = rig
        .core
        .doc_host
        .delegate_task(nested, limits)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("depth_limit"), "{err}");
    rig.core.registry.set_delegation_settings(limits).unwrap();
    let step: zeron_proto::TaskStep = serde_json::from_value(serde_json::json!({
        "id": "nested-step", "ownerChatId": child, "title": "Go deeper",
    }))
    .unwrap();
    rig.core.workspace.create_task_step(&step).unwrap();
    let err = zeron_rpc::RpcService::handle(
        &*rig.core.rpc_service(),
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": child, "task": "go", "stepId": "nested-step" }),
    )
    .await
    .map(|_| ())
    .unwrap_err()
    .to_string();
    assert!(err.contains("depth_limit"), "{err}");
    assert_eq!(
        rig.core.workspace.task_step("nested-step").unwrap().chat_id,
        None
    );
    let cancelled = rig.core.doc_host.task_cancel("lead", &child).await.unwrap();
    assert_eq!(cancelled, "cancel_requested");
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Cancelled,
        "the cancelled child to settle",
    )
    .await;
    rig.core.shutdown().await;
}

struct DelegatingHarness {
    release: Arc<tokio::sync::Notify>,
    steerable: bool,
    steers: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Harness for DelegatingHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Delegating"
    }
    fn supports_steering(&self) -> bool {
        self.steerable
    }
    fn steering_mode(&self) -> SteeringMode {
        if self.steerable {
            SteeringMode::StepBoundary
        } else {
            SteeringMode::TurnBoundary
        }
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        mut controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<AgentEvent, HarnessError>>(8);
        let steers = self.steers.clone();
        let confirm = tx.clone();
        tokio::spawn(async move {
            while let Some(message) = controls.steering.recv().await {
                steers.lock().unwrap().push(message.prompt);
                let _ = confirm
                    .send(Ok(AgentEvent::Steered {
                        assistant_message_id: Some("a-del".into()),
                        next_assistant_message_id: Some("a-del-2".into()),
                    }))
                    .await;
            }
        });
        let owner = request.prompt == "human prompt";
        let release = self.release.clone();
        tokio::spawn(async move {
            let started = AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "rec-1".into(),
                tools: vec![],
                cwd: "/tmp".into(),
                session_id: "hs-del".into(),
                assistant_message_id: "a-del".into(),
            };
            let _ = tx.send(Ok(started)).await;
            if owner {
                let calls = [
                    (
                        "tc-1",
                        "delegate_task",
                        serde_json::json!({ "task": "probe the cache" }),
                    ),
                    (
                        "tc-2",
                        "create_thread",
                        serde_json::json!({ "prompt": "draft the notes" }),
                    ),
                ];
                for (id, tool, input) in calls.clone() {
                    let call = zeron_proto::ToolCall::Mcp {
                        server: "zeron".into(),
                        tool: tool.into(),
                        input: Some(input),
                    };
                    let _ = tx
                        .send(Ok(AgentEvent::ToolCall {
                            id: id.into(),
                            call,
                        }))
                        .await;
                }
                release.notified().await;
                for (id, _, _) in calls {
                    let _ = tx
                        .send(Ok(AgentEvent::ToolResult {
                            id: id.into(),
                            is_error: false,
                            output: None,
                            diff: None,
                            exit_code: None,
                            image_payloads: Vec::new(),
                            preview_paths: Vec::new(),
                        }))
                        .await;
                }
            }
            let _ = tx
                .send(Ok(AgentEvent::TextDelta { text: "ok".into() }))
                .await;
            let _ = tx
                .send(Ok(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: Some("hs-del".into()),
                }))
                .await;
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

#[tokio::test]
async fn the_create_thread_chip_links_to_the_thread_it_opened() {
    let release = Arc::new(tokio::sync::Notify::new());
    let rig = rig_on(Arc::new(DelegatingHarness {
        release: release.clone(),
        steerable: false,
        steers: Arc::default(),
    }));
    let core = &rig.core;
    queue_human_run(core, "lead", "cmd-1", "msg-1");
    wait_for(|| working(core, "lead"), "the owner's turn").await;
    let peer = core
        .doc_host
        .create_thread(
            "lead",
            " draft the notes ",
            None,
            None,
            None,
            None,
            &Default::default(),
            None,
            None,
            Default::default(),
        )
        .await
        .unwrap();
    release.notify_one();
    let chip_ref = |tool: &str| {
        entries(&core, "lead").iter().find_map(|entry| {
            entry.parts.iter().find_map(|part| match part {
                zeron_doc::MessagePart::Tool {
                    id, subagent_ref, ..
                } if id == tool => Some(subagent_ref.clone()),
                _ => None,
            })
        })
    };
    wait_for(|| chip_ref("tc-2").flatten().is_some(), "the chip binding").await;
    assert_eq!(chip_ref("tc-2").flatten().as_deref(), Some(peer.as_str()));
    core.shutdown().await;
}

#[tokio::test]
async fn a_child_that_finishes_mid_turn_wakes_its_owner_once_that_turn_ends() {
    let release = Arc::new(tokio::sync::Notify::new());
    let steers: Arc<Mutex<Vec<String>>> = Arc::default();
    let rig = rig_on(Arc::new(DelegatingHarness {
        release: release.clone(),
        steerable: true,
        steers: steers.clone(),
    }));
    let core = &rig.core;
    queue_human_run(core, "lead", "cmd-1", "msg-1");
    wait_for(|| working(core, "lead"), "the owner's turn").await;
    let child = core
        .doc_host
        .delegate_task(delegate("probe the cache"), Default::default())
        .await
        .unwrap()
        .task_id;
    wait_for(
        || !delegation(core, &child).is_running(),
        "the child to finish",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        steers.lock().unwrap().is_empty(),
        "nothing steered into the live turn"
    );
    assert!(
        wakes(core, "lead").is_empty(),
        "no wake while the owner works"
    );
    release.notify_one();
    wait_for(
        || wakes(core, "lead").len() == 1,
        "the wake after the owner's turn",
    )
    .await;
    assert!(wakes(core, "lead")[0].contains(&child));
    core.shutdown().await;
}

#[tokio::test]
async fn children_finishing_while_the_wake_waits_share_one_wake() {
    let release = Arc::new(tokio::sync::Notify::new());
    let rig = rig_on(Arc::new(DelegatingHarness {
        release: release.clone(),
        steerable: false,
        steers: Arc::default(),
    }));
    let core = &rig.core;
    queue_human_run(core, "lead", "cmd-1", "msg-1");
    wait_for(|| working(core, "lead"), "the owner's turn").await;
    let mut children = Vec::new();
    for task in ["first", "second"] {
        children.push(
            core.doc_host
                .delegate_task(delegate(task), Default::default())
                .await
                .unwrap()
                .task_id,
        );
    }
    wait_for(
        || {
            children
                .iter()
                .all(|child| !delegation(core, child).is_running())
        },
        "both children to finish",
    )
    .await;
    release.notify_one();
    wait_for(
        || wakes(core, "lead").len() == 1,
        "one wake naming both children",
    )
    .await;
    wait_for(|| idle(core, "lead"), "the owner's wake turn").await;
    let told = wakes(core, "lead");
    let (notice, _) = zeron_proto::delegation::wake_notice(&told[0]).unwrap();
    let named: Vec<&str> = notice.tasks.iter().map(|t| t.chat_id.as_str()).collect();
    assert_eq!(named.len(), 2);
    assert!(children.iter().all(|child| named.contains(&child.as_str())));

    let mut pair = Vec::new();
    for task in ["third", "fourth"] {
        pair.push(
            core.doc_host
                .delegate_task(delegate(task), Default::default())
                .await
                .unwrap()
                .task_id,
        );
    }
    wait_for(|| wakes(core, "lead").len() == 2, "the idle owner's wake").await;
    wait_for(|| idle(core, "lead"), "the idle owner's wake turn").await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let told = wakes(core, "lead");
    assert_eq!(
        told.len(),
        2,
        "children finishing close together wake an idle owner once"
    );
    assert!(
        pair.iter().all(|child| told[1].contains(child.as_str())),
        "{}",
        told[1]
    );
    core.shutdown().await;
}

#[tokio::test]
async fn a_child_that_cannot_start_fails_the_delegation() {
    let rig = rig(Duration::from_millis(5));
    let mut params = delegate("needs codex");
    params.harness = Some(HarnessId::Codex);
    let err = rig
        .core
        .doc_host
        .delegate_task(params, Default::default())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.starts_with("orchestration_error"), "{err}");
    let failed: Vec<_> = rig
        .core
        .workspace
        .read_chats()
        .unwrap()
        .into_iter()
        .filter(|chat| chat.delegation.is_some())
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].delegation.as_ref().unwrap().status,
        zeron_proto::DelegationStatus::Failed
    );
    assert_eq!(failed[0].order, None, "nobody waits for work that never started");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_cancelled_child_takes_its_own_child_down_with_it() {
    let rig = rig(Duration::from_millis(150));
    let child = rig
        .core
        .doc_host
        .delegate_task(delegate("parent job"), Default::default())
        .await
        .unwrap()
        .task_id;
    let mut nested = delegate("grandchild job");
    nested.owner_chat_id = child.clone();
    let grandchild = rig
        .core
        .doc_host
        .delegate_task(nested, Default::default())
        .await
        .unwrap()
        .task_id;
    rig.core.doc_host.task_cancel("lead", &child).await.unwrap();
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Cancelled,
        "the cancelled child to settle",
    )
    .await;
    wait_for(
        || !delegation(&rig.core, &grandchild).is_running(),
        "the grandchild to stop with it",
    )
    .await;
    let below = rig.core.sessions.delegations().of_parent(&child);
    assert_eq!(
        below[0].delivery_state,
        zeron_proto::DeliveryState::Disposed,
        "no wake into a cancelled child"
    );
    rig.core.shutdown().await;
}

struct StallingHarness;

#[async_trait]
impl Harness for StallingHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Stalling"
    }
    fn supports_steering(&self) -> bool {
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        _request: RunRequest,
        _controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        Ok(futures::stream::iter([
            Ok(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "stall-1".into(),
                tools: vec![],
                cwd: "/tmp".into(),
                session_id: "hs-stall".into(),
                assistant_message_id: "a-stall".into(),
            }),
            Ok(AgentEvent::TextDelta {
                text: "working".into(),
            }),
        ])
        .chain(futures::stream::pending())
        .boxed())
    }
}

#[test]
fn a_child_revived_after_a_crash_settles_from_its_revived_run() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("device-id"), "dev-a").unwrap();

    let crashed = tokio::runtime::Runtime::new().unwrap();
    let (core, child) = crashed.block_on(async {
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(StallingHarness));
        let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
            .expect("engine core assembles");
        core.workspace
            .create_space("space-tt", "dev-a", "/tmp", None, false)
            .expect("space");
        core.workspace
            .create_chat("lead", Some("space-tt"), None, None, None)
            .expect("lead chat");
        let child = core
            .doc_host
            .delegate_task(delegate("survive the crash"), Default::default())
            .await
            .expect("delegate")
            .task_id;
        wait_for(
            || {
                entries(&core, &child).iter().any(|e| {
                    e.role == zeron_doc::MessageRole::Assistant
                        && e.status == Some(zeron_doc::MessageStatus::Streaming)
                })
            },
            "the child mid-run",
        )
        .await;
        core.doc_host.flush_all();
        core.workspace.flush();
        (core, child)
    });
    crashed.shutdown_background();
    drop(core);

    let rebooted = tokio::runtime::Runtime::new().unwrap();
    rebooted.block_on(async {
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(RecordingHarness {
            id: HarnessId::Mock,
            prompts: prompts.clone(),
            attachments: Arc::default(),
            steers: Arc::new(Mutex::new(Vec::new())),
            steerable: false,
            step_delay: Duration::from_millis(50),
            reply: "noted",
        }));
        let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
            .expect("engine core reassembles");
        wait_for(
            || !delegation(&core, &child).is_running(),
            "the revived child to settle",
        )
        .await;
        assert!(
            prompts.lock().unwrap().iter().any(|p| {
                p.contains("Continue where you left off")
                    && p.contains("survive the crash\n</request>")
            }),
            "the crashed child run was revived"
        );
        let d = delegation(&core, &child);
        assert_eq!(d.status, zeron_proto::DelegationStatus::Completed);
        assert_eq!(d.summary.as_deref(), Some("noted"));
        core.shutdown().await;
    });
}

/// Opens an `html_render` call, hands the test its run secret, and settles
/// the call once the test has published through the engine.
struct PublishingHarness {
    prompts: Arc<Mutex<Vec<String>>>,
    secret: Arc<Mutex<Option<String>>>,
    release: Arc<tokio::sync::Notify>,
    input: serde_json::Value,
}

#[async_trait]
impl Harness for PublishingHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Publishing"
    }
    fn supports_steering(&self) -> bool {
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        _controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let run = {
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(request.prompt.clone());
            prompts.len()
        };
        let part = if run == 1 { "tc-html".to_owned() } else { format!("tc-html-{run}") };
        *self.secret.lock().unwrap() = request.mcp.as_ref().and_then(|server| {
            server.env.get(zeron_rpc::COMPUTER_RUN_SECRET_ENV).cloned()
        });
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<AgentEvent, HarnessError>>(8);
        let release = self.release.clone();
        let input = self.input.clone();
        tokio::spawn(async move {
            let events = [
                AgentEvent::SessionStarted {
                    harness: HarnessId::Mock,
                    model: "rec-1".into(),
                    tools: vec![],
                    cwd: "/tmp".into(),
                    session_id: "hs-html".into(),
                    assistant_message_id: "a-html".into(),
                },
                AgentEvent::ToolCall {
                    id: part.clone(),
                    call: zeron_proto::ToolCall::Mcp {
                        server: "zeron".into(),
                        tool: "html_render".into(),
                        input: Some(input),
                    },
                },
            ];
            for event in events {
                let _ = tx.send(Ok(event)).await;
            }
            release.notified().await;
            for event in [
                AgentEvent::ToolResult {
                    id: part,
                    is_error: false,
                    output: None,
                    diff: None,
                    exit_code: None,
                    image_payloads: Vec::new(),
                    preview_paths: Vec::new(),
                },
                AgentEvent::TextDelta {
                    text: "Bars are tokens per turn.".into(),
                },
                AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: Some("hs-html".into()),
                },
            ] {
                let _ = tx.send(Ok(event)).await;
            }
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

#[tokio::test]
async fn a_published_page_lands_on_its_tool_part_and_leaves_with_the_chat() {
    use zeron_rpc::RpcService;
    let secret = Arc::new(Mutex::new(None));
    let release = Arc::new(tokio::sync::Notify::new());
    let rig = rig_on(Arc::new(PublishingHarness {
        prompts: Arc::default(),
        secret: secret.clone(),
        release: release.clone(),
        input: serde_json::json!({ "html": "<p>chart</p>", "title": "Chart", "height": 420 }),
    }));
    let core = &rig.core;
    core.sessions.set_ipc_port(1);
    queue_human_run(core, "lead", "cmd-1", "msg-1");
    wait_for(|| secret.lock().unwrap().is_some(), "the run secret").await;
    let secret = secret.lock().unwrap().clone().unwrap();
    let rpc = core.rpc_service();
    let publish = |html: &str, secret: &str| serde_json::json!({ "chatId": "lead", "runSecret": secret, "html": html, "title": "Chart", "height": 420 });
    let forged = rpc
        .handle(
            zeron_rpc::methods::PUBLISH_HTML_RENDER,
            publish("<p>chart</p>", "forged"),
        )
        .await;
    assert!(forged.is_err(), "a forged secret publishes nothing");
    let missing = rpc
        .handle(
            zeron_rpc::methods::PUBLISH_HTML_RENDER,
            publish(r#"<img src="/nope/shot.png">"#, &secret),
        )
        .await;
    assert!(
        matches!(&missing, Err(zeron_rpc::RpcError::Failed(m)) if m.contains("/nope/shot.png")),
        "an unreadable image names itself: {:?}",
        missing.err()
    );
    let reply = match rpc
        .handle(
            zeron_rpc::methods::PUBLISH_HTML_RENDER,
            publish("<p>chart</p>", &secret),
        )
        .await
        .expect("publish")
    {
        zeron_rpc::RpcReply::Value(value) => value,
        _ => panic!("publish answers once"),
    };
    let path = reply["htmlRender"]["path"].as_str().unwrap().to_owned();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "<p>chart</p>");
    assert_eq!(reply["message"], zeron_proto::html_render::RENDERED_MESSAGE);
    assert_eq!(reply["openPages"], serde_json::json!([]));
    let unknown = rpc
        .handle(
            zeron_rpc::methods::PUBLISH_HTML_RENDER,
            serde_json::json!({ "chatId": "lead", "runSecret": secret, "close": ["Nope"] }),
        )
        .await;
    assert!(
        matches!(&unknown, Err(zeron_rpc::RpcError::BadParams(m)) if m.contains("\"Nope\"") && m.contains("No pages are open.")),
        "an unknown title names what is open: {:?}",
        unknown.err()
    );
    release.notify_one();
    let stamped = || {
        entries(core, "lead").iter().find_map(|entry| {
            entry.parts.iter().find_map(|part| match part {
                zeron_doc::MessagePart::Tool {
                    id, html_render, ..
                } if id == "tc-html" => html_render.clone(),
                _ => None,
            })
        })
    };
    wait_for(
        || stamped().is_some(),
        "the page reference on the tool part",
    )
    .await;
    let page = stamped().unwrap();
    assert_eq!(page.path, path);
    assert_eq!(page.title, "Chart");
    assert_eq!(page.height, 420);
    assert!(!page.closed);
    let close = serde_json::json!({ "chatId": "lead", "title": "Chart" });
    for want in [1, 0] {
        match rpc
            .handle(zeron_rpc::methods::CLOSE_PICK_PAGE, close.clone())
            .await
            .expect("close")
        {
            zeron_rpc::RpcReply::Value(value) => assert_eq!(value["closed"], want),
            _ => panic!("close answers once"),
        }
    }
    assert!(
        stamped().unwrap().closed,
        "the person's close is on the part"
    );
    core.rpc_service()
        .handle(
            zeron_rpc::methods::MUTATE,
            serde_json::json!({ "op": "deleteChat", "chatId": "lead" }),
        )
        .await
        .expect("delete chat");
    assert!(
        !std::path::Path::new(&path).exists(),
        "deleting the chat deletes its pages"
    );
    core.shutdown().await;
}

#[tokio::test]
async fn a_page_shown_in_the_chat_that_asked_stays_one_page_in_both() {
    use zeron_doc::MessagePart;
    use zeron_rpc::{RpcReply, RpcService, methods};
    let prompts: Arc<Mutex<Vec<String>>> = Arc::default();
    let secret = Arc::new(Mutex::new(None));
    let release = Arc::new(tokio::sync::Notify::new());
    let html = "<div data-zeron-group-label=\"Place\"><button data-zeron-pick=\"A1\" data-zeron-group=\"A\">Top</button></div>";
    let rig = rig_on(Arc::new(PublishingHarness {
        prompts: prompts.clone(),
        secret: secret.clone(),
        release: release.clone(),
        input: serde_json::json!({ "html": html, "title": "Round 1", "height": 420 }),
    }));
    let core = &rig.core;
    core.sessions.set_ipc_port(1);
    core.workspace
        .create_chat_from("quota", Some("space-tt"), None, None, None, Some("lead"))
        .expect("the thread lead opened");
    queue_human_run(core, "quota", "cmd-1", "msg-1");
    wait_for(|| secret.lock().unwrap().is_some(), "the run secret").await;
    let run = secret.lock().unwrap().take().unwrap();
    let rpc = core.rpc_service();
    let call = async |method: &str, params: serde_json::Value| match rpc.handle(method, params).await {
        Ok(RpcReply::Value(value)) => value,
        Ok(_) => panic!("{method} answers once"),
        Err(error) => panic!("{method}: {error}"),
    };
    let shown = call(
        methods::PUBLISH_HTML_RENDER,
        serde_json::json!({ "chatId": "quota", "runSecret": run, "html": html, "title": "Round 1", "height": 420, "inOpener": true }),
    )
    .await;
    assert!(shown["message"].as_str().unwrap().contains("It also shows in"));
    release.notify_one();
    let card = |title: &str| {
        entries(core, "lead").iter().flat_map(|e| e.parts.clone()).find_map(|part| match part {
            MessagePart::Page { html_render, .. } if html_render.title == title => Some(html_render),
            _ => None,
        })
    };
    wait_for(|| card("Round 1").is_some(), "the page in the chat that asked").await;
    let page = card("Round 1").unwrap();
    let from = page.from.clone().unwrap();
    assert_eq!((from.chat.as_str(), from.part.as_str(), page.groups.as_slice()), ("quota", "tc-html", ["A".to_owned()].as_slice()));
    assert_ne!(page.path, shown["htmlRender"]["path"], "the chat keeps its own copy");
    assert!(std::path::Path::new(&page.path).exists());
    assert_eq!(prompts.lock().unwrap().len(), 1, "showing it starts no turn");

    // The answer waits behind a running turn, and the chat's agent hears of it before it is delivered.
    queue_human_run(core, "quota", "cmd-busy", "msg-busy");
    wait_for(|| prompts.lock().unwrap().len() == 2, "a turn of the thread").await;
    call(
        methods::QUEUE_MESSAGE,
        serde_json::json!({ "chatId": "quota", "text": "smaller\n\nĐã chọn trong \"Round 1\":\nA = A1 (Top)" }),
    )
    .await;
    wait_for(|| card("Round 1").is_some_and(|p| p.from.unwrap().sent.len() == 1), "the answer on the card").await;
    let answered = || {
        entries(core, "lead").iter().flat_map(|e| e.parts.clone()).any(|part| {
            matches!(part, MessagePart::PageAnswer { page_from, .. } if page_from.sent[0].code == "A1")
        })
    };
    assert!(!answered());
    secret.lock().unwrap().take();
    queue_human_run(core, "lead", "cmd-2", "msg-2");
    wait_for(|| prompts.lock().unwrap().len() == 3, "the chat's next turn").await;
    let told = prompts.lock().unwrap()[2].clone();
    assert!(told.contains("The person answered the page \"Round 1\"") && told.contains("A = A1 (Top)"), "{told}");
    wait_for(|| secret.lock().unwrap().is_some(), "the chat's run secret").await;
    let run = secret.lock().unwrap().clone().unwrap();
    let copy = serde_json::json!({ "chatId": "lead", "runSecret": run, "html": format!("{html}\n"), "title": "Prices", "height": 420 });
    let Err(copied) = rpc.handle(methods::PUBLISH_HTML_RENDER, copy).await else {
        panic!("a copy of the thread's open page is refused");
    };
    assert!(copied.to_string().contains(r#"{"thread":"quota","title":"Round 1"}"#), "{copied}");
    release.notify_one();
    wait_for(|| prompts.lock().unwrap().len() == 4, "the thread's turn on the answer").await;
    wait_for(answered, "the line that says she answered").await;
    release.notify_one();
    release.notify_one();

    // The chat has heard all there is of round 1, so closing it ends the link as round 2 arrives.
    secret.lock().unwrap().take();
    queue_human_run(core, "quota", "cmd-3", "msg-3");
    wait_for(|| secret.lock().unwrap().is_some(), "the next run's secret").await;
    let run = secret.lock().unwrap().take().unwrap();
    call(
        methods::PUBLISH_HTML_RENDER,
        serde_json::json!({ "chatId": "quota", "runSecret": run, "html": html, "title": "Round 2", "height": 420, "close": ["Round 1"], "inOpener": true }),
    )
    .await;
    release.notify_one();
    wait_for(|| card("Round 2").is_some(), "the page that takes the first one's place").await;
    assert!(card("Round 1").unwrap().closed);

    let turns = prompts.lock().unwrap().len();
    let closed = call(methods::CLOSE_PICK_PAGE, serde_json::json!({ "chatId": "lead", "title": "Round 2" })).await;
    assert_eq!(closed["closed"], 1);
    let closed_there = || {
        entries(core, "quota").iter().flat_map(|e| e.parts.clone()).filter(|p| p.html_page().is_some_and(|p| p.closed)).count() == 2
    };
    wait_for(closed_there, "the close in the page's own thread").await;
    assert_eq!(prompts.lock().unwrap().len(), turns, "closing it wakes no chat");
    core.shutdown().await;
}

#[tokio::test]
async fn a_page_file_shown_by_path_is_read_in_the_chats_folder_and_lands_on_its_part() {
    use zeron_rpc::RpcService;
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("out")).unwrap();
    std::fs::write(folder.path().join("out/tray.html"), "<p>tray</p>").unwrap();
    let secret = Arc::new(Mutex::new(None));
    let release = Arc::new(tokio::sync::Notify::new());
    let rig = rig_on(Arc::new(PublishingHarness {
        prompts: Arc::default(),
        secret: secret.clone(),
        release: release.clone(),
        input: serde_json::json!({ "path": "out/tray.html", "title": "Tray", "height": 420 }),
    }));
    let core = &rig.core;
    core.workspace
        .create_chat(
            "paged",
            Some("space-tt"),
            None,
            None,
            Some(folder.path().to_string_lossy().into_owned()),
        )
        .expect("paged chat");
    core.sessions.set_ipc_port(1);
    queue_human_run(core, "paged", "cmd-1", "msg-1");
    wait_for(|| secret.lock().unwrap().is_some(), "the run secret").await;
    let secret = secret.lock().unwrap().clone().unwrap();
    let rpc = core.rpc_service();
    let publish = |path: &str| serde_json::json!({ "chatId": "paged", "runSecret": secret, "path": path, "title": "Tray", "height": 420 });
    for outside in ["../x.html", "out/missing.html"] {
        assert!(
            matches!(
                rpc.handle(zeron_rpc::methods::PUBLISH_HTML_RENDER, publish(outside))
                    .await,
                Err(zeron_rpc::RpcError::BadParams(_))
            ),
            "{outside} is refused"
        );
    }
    let reply = match rpc
        .handle(
            zeron_rpc::methods::PUBLISH_HTML_RENDER,
            publish("out/tray.html"),
        )
        .await
        .expect("publish by path")
    {
        zeron_rpc::RpcReply::Value(value) => value,
        _ => panic!("publish answers once"),
    };
    let path = reply["htmlRender"]["path"].as_str().unwrap().to_owned();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "<p>tray</p>");
    release.notify_one();
    let stamped = || {
        entries(core, "paged").iter().find_map(|entry| {
            entry.parts.iter().find_map(|part| match part {
                zeron_doc::MessagePart::Tool {
                    id, html_render, ..
                } if id == "tc-html" => html_render.clone(),
                _ => None,
            })
        })
    };
    wait_for(
        || stamped().is_some(),
        "the page reference on the path call's tool part",
    )
    .await;
    assert_eq!(stamped().unwrap().path, path);
    core.shutdown().await;
}

struct GuidanceHarness {
    guidance: Arc<Mutex<Option<Option<String>>>>,
}

#[async_trait]
impl Harness for GuidanceHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Guidance"
    }
    fn supports_steering(&self) -> bool {
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        _controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        *self.guidance.lock().unwrap() = Some(request.system_instructions.clone());
        Ok(futures::stream::iter(vec![Ok(AgentEvent::Done {
            status: DoneStatus::Completed,
            result: None,
            error: None,
            session_id: None,
        })])
        .boxed())
    }
}

#[tokio::test]
async fn a_run_carries_the_host_prompt_then_the_chat_instructions() {
    let guidance = Arc::new(Mutex::new(None));
    let rig = rig_on(Arc::new(GuidanceHarness {
        guidance: guidance.clone(),
    }));
    let core = &rig.core;
    core.sessions.set_ipc_port(1);
    core.registry
        .set_system_prompt("Reply in Vietnamese.")
        .unwrap();
    core.workspace
        .set_chat_config(
            "lead",
            &zeron_proto::ChatConfig {
                harness: HarnessId::Mock,
                model: None,
                reasoning: None,
                unrecognized_reasoning: None,
                model_options: Default::default(),
                sandbox: SandboxLevel::WorkspaceWrite,
                unrecognized_sandbox: None,
                access: Default::default(),
                plan: false,
                instructions: "Review only.".into(),
                profile_id: None,
                instance_id: None,
                disabled_tools: Vec::new(),
                mission: None,
                tandem: None,
            },
        )
        .unwrap();
    queue_human_run(core, "lead", "cmd-1", "msg-1");
    wait_for(|| guidance.lock().unwrap().is_some(), "the run").await;
    let text = guidance.lock().unwrap().clone().unwrap().unwrap();
    assert!(
        text.starts_with("Reply in Vietnamese.\n\nReview only."),
        "{text}"
    );
    core.shutdown().await;
}

struct AskingHarness {
    prompts: Arc<Mutex<Vec<String>>>,
    approval: bool,
    steerable: bool,
}

#[async_trait]
impl Harness for AskingHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Asking"
    }
    fn supports_steering(&self) -> bool {
        self.steerable
    }
    fn steering_mode(&self) -> SteeringMode {
        if self.steerable {
            SteeringMode::StepBoundary
        } else {
            SteeringMode::TurnBoundary
        }
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.prompts.lock().unwrap().push(request.prompt.clone());
        let asks = request.prompt.starts_with("please ask");
        let holds = request.prompt.contains("please hold");
        let approval = self.approval;
        let prompts = self.prompts.clone();
        let RunControls {
            request_input,
            mut steering,
            ..
        } = controls;
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<AgentEvent, HarnessError>>(8);
        tokio::spawn(async move {
            let _ = tx
                .send(Ok(AgentEvent::SessionStarted {
                    harness: HarnessId::Mock,
                    model: "ask-1".into(),
                    tools: vec![],
                    cwd: "/tmp".into(),
                    session_id: "hs-ask".into(),
                    assistant_message_id: "a-ask".into(),
                }))
                .await;
            let mut text = "noted".to_string();
            if asks {
                let command = "Execute `curl -o main.jpg https://example.com/a.jpg`";
                let question = if approval {
                    zeron_proto::UserInputQuestion {
                        id: "q-curl".into(),
                        ..zeron_harness::approval::question("Approve command", command)
                    }
                } else {
                    zeron_proto::UserInputQuestion {
                        note: None,
                        id: "q-curl".into(),
                        header: "Agent question".into(),
                        question: command.into(),
                        options: vec!["Yes, proceed".into(), "No".into()],
                        multi_select: false,
                        kind: None,
                        prefill: None,
                        multiline: false,
                        approval,
                        action: None,
                        details: Vec::new(),
                        allow_note: false,
                        quick: false,
                    }
                };
                let answers = (request_input)(vec![question]).await.unwrap_or_default();
                text = answers
                    .first()
                    .and_then(|a| a.labels.first().cloned())
                    .unwrap_or_else(|| "no answer".into());
            }
            if holds {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
            while let Ok(message) = steering.try_recv() {
                prompts.lock().unwrap().push(message.prompt);
                let _ = tx
                    .send(Ok(AgentEvent::Steered {
                        assistant_message_id: None,
                        next_assistant_message_id: None,
                    }))
                    .await;
            }
            let _ = tx.send(Ok(AgentEvent::TextDelta { text })).await;
            let _ = tx
                .send(Ok(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: Some("hs-ask".into()),
                }))
                .await;
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

fn asking_rig(approval: bool) -> Rig {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let rig = rig_on(Arc::new(AskingHarness {
        prompts: prompts.clone(),
        approval,
        steerable: false,
    }));
    Rig { prompts, ..rig }
}

/// Watched threads that end wake their watchers after 2 s here, not the 30 s they gather for in the app.
fn short_fold(rig: &Rig) {
    let watches = rig.core.doc_host.thread_watches().expect("thread watches");
    watches.set_fold(chrono::Duration::seconds(2));
}

fn pending_request(core: &EngineCore, chat_id: &str) -> Option<String> {
    entries(core, chat_id).iter().rev().find_map(|entry| {
        entry.parts.iter().find_map(|part| match part {
            zeron_doc::MessagePart::Input {
                request_id,
                resolved: false,
                ..
            } => Some(request_id.clone()),
            _ => None,
        })
    })
}

/// A handback's `Turn:` line carries wall-clock time, so exact matches skip it.
fn facts_free(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with("Turn: "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn prompts_with(rig: &Rig, needle: &str) -> Vec<String> {
    rig.prompts
        .lock()
        .unwrap()
        .iter()
        .map(|prompt| facts_free(prompt))
        .filter(|prompt| prompt.contains(needle))
        .collect()
}

#[tokio::test]
async fn a_child_blocked_on_a_tool_approval_wakes_its_owner_with_the_request() {
    let rig = asking_rig(true);
    let view = rig
        .core
        .doc_host
        .delegate_task(
            delegate("please ask before downloading"),
            Default::default(),
        )
        .await
        .expect("delegate");
    let child = view.task_id.clone();
    wait_for(
        || pending_request(&rig.core, &child).is_some(),
        "the child's approval card",
    )
    .await;
    let request = pending_request(&rig.core, &child).unwrap();
    let asked = |rig: &Rig| prompts_with(rig, "is waiting for input");
    wait_for(|| !asked(&rig).is_empty(), "the owner's input wake").await;
    let wake = asked(&rig).remove(0);
    assert!(
        wake.starts_with(&format!("Delegated task {child} (")),
        "{wake}"
    );
    assert!(wake.contains(&format!("requestId {request}")), "{wake}");
    assert!(wake.contains("Execute `curl -o main.jpg"), "{wake}");
    assert!(wake.contains("Options: \"Yes\" | \"No\""), "{wake}");

    assert!(
        rig.core
            .sessions
            .respond_input(
                &child,
                &request,
                vec![zeron_proto::UserInputAnswer {
                    question_id: "q-curl".into(),
                    labels: vec![zeron_proto::APPROVAL_ALLOW.into()],
                    note: None,
                }],
            )
            .unwrap()
    );
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Completed,
        "the child to finish",
    )
    .await;
    wait_for(|| wakes(&rig.core, "lead").len() == 1, "the result's wake").await;
    wait_for(|| idle(&rig.core, "lead"), "the owner's turns").await;
    assert_eq!(asked(&rig).len(), 1, "one wake per request");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_watched_peer_that_asks_wakes_its_watcher_and_an_unwatched_one_does_not() {
    let rig = asking_rig(false);
    short_fold(&rig);
    for peer in ["watched", "unwatched"] {
        rig.core
            .workspace
            .create_chat(peer, Some("space-tt"), None, None, None)
            .expect("peer chat");
    }
    assert!(
        rig.core
            .doc_host
            .set_thread_watches_for("lead", &["lead".into()], &[])
            .is_err(),
        "a chat cannot watch itself"
    );
    assert!(
        rig.core
            .doc_host
            .set_thread_watches_for("lead", &["nobody".into()], &[])
            .is_err(),
        "only live threads can be watched"
    );
    let watching = rig
        .core
        .doc_host
        .set_thread_watches_for("lead", &["watched".into()], &[])
        .expect("watch");
    assert_eq!(watching, vec!["watched".to_string()]);
    let on_the_row = || rig.core.workspace.chat("lead").unwrap().unwrap().watching;
    assert_eq!(on_the_row(), ["watched"], "every device reads it from the row");

    rig.core
        .doc_host
        .queue_thread_message("watched", Some("lead"), "carry on")
        .await
        .unwrap();
    let ended = || prompts_with(&rig, "Watched threads ended");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    while ended().is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for the finish wake"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let ended = ended();
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(
        ended[0].starts_with("Watched threads ended: 1 of the 1 you watch.\n- watched (\""),
        "{}",
        ended[0]
    );
    assert!(
        ended[0].contains("): finished; idle now. Last reply: \"noted"),
        "{}",
        ended[0]
    );
    wait_for(|| idle(&rig.core, "lead"), "the watcher's turn").await;

    queue_run(
        &rig.core,
        "unwatched",
        "cmd-u",
        "msg-u",
        "please ask about the plan",
    );
    wait_for(
        || pending_request(&rig.core, "unwatched").is_some(),
        "the unwatched question",
    )
    .await;
    queue_run(
        &rig.core,
        "watched",
        "cmd-w",
        "msg-w",
        "please ask about the plan",
    );
    wait_for(
        || !prompts_with(&rig, "is waiting for input").is_empty(),
        "the watcher's wake",
    )
    .await;
    let wakes = prompts_with(&rig, "is waiting for input");
    assert_eq!(wakes.len(), 1, "{wakes:?}");
    assert!(
        wakes[0].starts_with("Watched thread watched ("),
        "{}",
        wakes[0]
    );
    assert!(wakes[0].contains("- question q-curl:"), "{}", wakes[0]);

    let watching = rig
        .core
        .doc_host
        .set_thread_watches_for("lead", &[], &["watched".into()])
        .expect("unwatch");
    assert!(watching.is_empty());
    assert!(on_the_row().is_empty());
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_wake_turn_never_wakes_the_thread_whose_end_started_it_but_passes_on() {
    let rig = asking_rig(false);
    short_fold(&rig);
    for peer in ["left", "right", "outer"] {
        rig.core
            .workspace
            .create_chat(peer, Some("space-tt"), None, None, None)
            .expect("peer chat");
    }
    let host = &rig.core.doc_host;
    host.set_thread_watches_for("left", &["right".into()], &[]).expect("watch");
    host.set_thread_watches_for("right", &["left".into()], &[]).expect("watch");
    host.set_thread_watches_for("outer", &["left".into()], &[]).expect("watch");
    let woken = |chat: &str| {
        entries(&rig.core, chat)
            .iter()
            .filter(|entry| entry.role == zeron_doc::MessageRole::User)
            .filter(|entry| {
                entry.parts.iter().any(|part| {
                    matches!(part, zeron_doc::MessagePart::Text { text, .. } if text.starts_with("Watched threads ended"))
                })
            })
            .count()
    };

    host.queue_thread_message("right", Some("lead"), "carry on")
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while woken("outer") == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "left's wake turn never reached outer (left woken {})",
            woken("left")
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A wake back into right would fold for 2 s after left's turn ended.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(woken("left"), 1);
    assert_eq!(woken("outer"), 1);
    assert_eq!(woken("right"), 0, "left's wake turn woke right back");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_takeover_wakes_its_holder_for_its_threads_and_leaves_the_persons_alone() {
    let rig = asking_rig(false);
    for peer in ["managed", "kept"] {
        rig.core
            .workspace
            .create_chat(peer, Some("space-tt"), None, None, None)
            .expect("peer chat");
    }
    let host = &rig.core.doc_host;
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    let view = host.start_takeover("lead").expect("takeover");
    assert_eq!(view.holder.as_deref(), Some("lead"));
    assert_eq!(sorted(view.managed), ["kept", "managed"]);
    let err = host
        .start_takeover("managed")
        .expect_err("one holder a device");
    assert!(err.to_string().contains("thread lead"), "{err}");

    queue_run(
        &rig.core,
        "kept",
        "cmd-k",
        "msg-k",
        "please ask about the plan",
    );
    wait_for(
        || pending_request(&rig.core, "kept").is_some(),
        "the person's own question",
    )
    .await;
    let view = host.takeover_view();
    assert_eq!(view.person, ["kept"]);
    assert_eq!(view.managed, ["managed"]);

    host.queue_thread_message("managed", Some("lead"), "carry on")
        .await
        .unwrap();
    wait_for(
        || !prompts_with(&rig, "carry on").is_empty() && idle(&rig.core, "managed"),
        "the nudged turn",
    )
    .await;
    assert_eq!(host.takeover_view().managed, ["managed"]);

    host.queue_thread_message("managed", None, "please ask about the plan")
        .await
        .unwrap();
    wait_for(
        || !prompts_with(&rig, "is waiting for input").is_empty(),
        "the holder's wake",
    )
    .await;
    let wakes = prompts_with(&rig, "is waiting for input");
    assert_eq!(wakes.len(), 1, "{wakes:?}");
    assert!(
        wakes[0].starts_with("Managed thread managed ("),
        "{}",
        wakes[0]
    );
    assert!(wakes[0].contains("forThread"), "{}", wakes[0]);

    let client = Arc::new(zeron_rpc::memory_client(rig.core.rpc_service()));
    let tabs = |open: &[&str]| serde_json::json!({ "open": open, "pinned": ["kept"], "viewing": [] });
    client
        .call(zeron_rpc::methods::REPORT_TABS, tabs(&["managed", "kept"]))
        .await
        .unwrap();
    let mut views = client
        .subscribe(zeron_rpc::methods::WATCH_TAKEOVER, serde_json::json!({}))
        .await
        .unwrap();
    let app = tokio::spawn({
        let client = client.clone();
        async move {
            while let Some(view) = views.recv().await {
                if view["closeTabs"] == serde_json::json!(["managed"]) {
                    client
                        .call(zeron_rpc::methods::REPORT_TABS, tabs(&["kept"]))
                        .await
                        .unwrap();
                    return;
                }
            }
        }
    });
    let ids = ["managed", "kept", "ghost"].map(String::from);
    let (closed, kept) = host.close_takeover_tabs("lead", &ids).await.unwrap();
    app.await.unwrap();
    assert_eq!(closed, ["managed"]);
    assert_eq!(
        kept,
        [
            ("kept".to_string(), "the person is working in it"),
            ("ghost".to_string(), "it is not a thread you look after"),
        ]
    );

    assert!(host.release_takeover(Some("managed")).is_err());
    assert_eq!(host.release_takeover(None).unwrap().holder, None);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_input_wake_answered_before_the_owner_reads_it_is_dropped() {
    let rig = asking_rig(true);
    queue_run(
        &rig.core,
        "lead",
        "cmd-l",
        "msg-l",
        "please hold for a second",
    );
    wait_for(|| working(&rig.core, "lead"), "the owner's own turn").await;
    let view = rig
        .core
        .doc_host
        .delegate_task(
            delegate("please ask before downloading"),
            Default::default(),
        )
        .await
        .expect("delegate");
    let child = view.task_id.clone();
    wait_for(
        || pending_request(&rig.core, &child).is_some(),
        "the child's question",
    )
    .await;
    let request = pending_request(&rig.core, &child).unwrap();
    assert!(
        rig.core
            .sessions
            .respond_input(
                &child,
                &request,
                vec![zeron_proto::UserInputAnswer {
                    question_id: "q-curl".into(),
                    labels: vec![zeron_proto::APPROVAL_ALLOW.into()],
                    note: None,
                }],
            )
            .unwrap()
    );
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Completed,
        "the child to finish",
    )
    .await;
    wait_for(
        || wakes(&rig.core, "lead").len() == 1,
        "the completion wake",
    )
    .await;
    wait_for(|| idle(&rig.core, "lead"), "the owner's turns").await;
    let (notice, body) = zeron_proto::delegation::wake_notice(&wakes(&rig.core, "lead")[0])
        .map(|(n, b)| (n, b.to_owned()))
        .unwrap();
    assert_eq!(
        notice.kind,
        zeron_proto::WakeKind::Results,
        "the answered question never reached the owner"
    );
    assert!(body.contains(zeron_proto::APPROVAL_ALLOW), "{body}");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_input_wake_into_an_owner_parked_on_its_own_question_leaves_that_question_open() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let rig = rig_on(Arc::new(AskingHarness {
        prompts: prompts.clone(),
        approval: false,
        steerable: true,
    }));
    let rig = Rig { prompts, ..rig };
    queue_run(
        &rig.core,
        "lead",
        "cmd-l",
        "msg-l",
        "please ask about the scope, then please hold",
    );
    wait_for(
        || pending_request(&rig.core, "lead").is_some(),
        "the owner's own question",
    )
    .await;
    let own = pending_request(&rig.core, "lead").unwrap();
    let child = rig
        .core
        .doc_host
        .delegate_task(
            delegate("please ask before downloading"),
            Default::default(),
        )
        .await
        .expect("delegate")
        .task_id;
    wait_for(
        || pending_request(&rig.core, &child).is_some(),
        "the child's question",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(6000)).await;
    assert_eq!(pending_request(&rig.core, "lead"), Some(own.clone()));
    assert!(rig.core.sessions.awaits_input("lead", &own));
    assert!(
        wakes(&rig.core, "lead").is_empty(),
        "no wake into a turn still asking the person"
    );
    assert_eq!(prompts_with(&rig, "please ask about the scope").len(), 1);

    assert!(
        rig.core
            .sessions
            .respond_input(
                "lead",
                &own,
                vec![zeron_proto::UserInputAnswer {
                    question_id: "q-curl".into(),
                    labels: vec!["Yes, proceed".into()],
                    note: None,
                }],
            )
            .unwrap()
    );
    wait_for(
        || {
            entries(&rig.core, "lead").iter().any(|entry| {
                entry.role == MessageRole::Assistant
                    && entry.parts.iter().any(|part| {
                        matches!(part, zeron_doc::MessagePart::Text { text, .. } if text == "Yes, proceed")
                    })
            })
        },
        "the owner's turn to carry the person's answer",
    )
    .await;
    wait_for(
        || wakes(&rig.core, "lead").len() == 1,
        "the child's question once the owner is free",
    )
    .await;
    assert!(wakes(&rig.core, "lead")[0].contains(&child));
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_plan_edit_moves_unstarted_steps_and_names_the_new_order() {
    let rig = rig(Duration::from_millis(400));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t1", "title": "Shop" }))
        .await
        .unwrap();
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "task-lead",
        "spaceId": "space-tt", "orchestrate": true,
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead",
        "steps": [{ "title": "Scaffold" }, { "title": "Layout" }, { "title": "Grid" }, { "title": "Cart" }],
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "task-lead" }))
        .await
        .unwrap();
    let steps = rig.core.workspace.steps_of("task-lead");
    call(
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "task-lead", "task": "do it", "stepId": steps[0].id }),
    )
    .await
    .unwrap();
    let ids = |order: [usize; 4]| order.map(|ix| steps[ix].id.clone());
    let Err(err) = mutate(serde_json::json!({
        "op": "editPlan", "chatId": "task-lead", "order": ids([1, 0, 2, 3]),
    }))
    .await
    else {
        panic!("a started step keeps its place");
    };
    assert!(err.to_string().contains("have not started"), "{err}");

    mutate(serde_json::json!({
        "op": "editPlan", "chatId": "task-lead", "order": ids([0, 3, 1, 2]),
    }))
    .await
    .unwrap();
    let after = rig.core.workspace.steps_of("task-lead");
    assert_eq!(
        after.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
        ["Scaffold", "Cart", "Layout", "Grid"]
    );
    let key = |id: &str, rows: &[zeron_proto::TaskStep]| {
        rows.iter().find(|s| s.id == id).unwrap().order_key.clone()
    };
    for ix in [0, 1, 2] {
        assert_eq!(
            key(&steps[ix].id, &after),
            steps[ix].order_key,
            "only the moved step is written"
        );
    }
    let edited = "The person edited your plan:";
    wait_for(
        || !prompts_with(&rig, edited).is_empty(),
        "the lead's edit message",
    )
    .await;
    let message = prompts_with(&rig, edited).remove(0);
    let line = format!(
        "- The steps are in a new order: 1. \"Scaffold\", 2. \"Cart\" (moved, stepId {}), 3. \"Layout\", 4. \"Grid\".",
        steps[3].id
    );
    assert!(message.contains(&line), "{line} in {message}");
}

fn attached_to(rig: &Rig, needle: &str) -> Vec<String> {
    rig.attachments
        .lock()
        .unwrap()
        .iter()
        .find(|(prompt, _)| prompt.contains(needle))
        .map(|(_, attachments)| attachments.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn task_and_step_images_ride_the_first_message_of_the_thread_that_runs_them() {
    let rig = rig(Duration::from_millis(50));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let trailer = "Attached images (local files — open them to view):";
    let uploads = rig._dir.path().join("uploads");
    std::fs::create_dir_all(&uploads).unwrap();
    let img = |name: &str| {
        let path = uploads.join(name);
        std::fs::write(&path, b"png").unwrap();
        path.display().to_string()
    };
    mutate(serde_json::json!({
        "op": "createTask", "taskId": "t1", "title": "Shop",
        "images": [img("aa-overview.png"), "/elsewhere/uploads/zz-other-device.png"],
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "task-lead",
        "spaceId": "space-tt", "orchestrate": true,
    }))
    .await
    .unwrap();
    wait_for(
        || !prompts_with(&rig, "You lead this task").is_empty(),
        "the lead's first turn",
    )
    .await;
    let first = prompts_with(&rig, "You lead this task").remove(0);
    assert!(
        first.contains(
            "1 image on this task is stored on another device and could not be attached."
        ) && first.ends_with(&format!("{trailer}\n- {}", img("aa-overview.png"))),
        "{first}"
    );
    assert_eq!(
        attached_to(&rig, "You lead this task"),
        [img("aa-overview.png")]
    );

    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead",
        "steps": [{ "title": "Grid" }, { "title": "Cart" }],
    }))
    .await
    .unwrap();
    let steps = rig.core.workspace.steps_of("task-lead");
    let shots = [img("bb-grid.png"), img("cc-grid-2.png")];
    mutate(serde_json::json!({
        "op": "editPlan", "chatId": "task-lead",
        "overviewImages": [img("aa-overview.png"), img("dd-flow.png")],
        "steps": [
            { "stepId": steps[0].id, "title": "Grid", "notes": "", "images": shots },
            { "stepId": steps[1].id, "title": "Cart", "notes": "", "images": [img("ee-cart.png")] },
        ],
    }))
    .await
    .unwrap();
    let edited = "The person edited your plan:";
    wait_for(
        || !prompts_with(&rig, edited).is_empty(),
        "the lead's edit message",
    )
    .await;
    let message = prompts_with(&rig, edited).remove(0);
    assert!(
        message.contains(&format!(
            "- Step \"Grid\" (stepId {}) has 2 new images.",
            steps[0].id
        )),
        "{message}"
    );
    assert_eq!(attached_to(&rig, edited), [img("dd-flow.png")]);
    let overview_images = |rig: &Rig| {
        rig.core
            .workspace
            .chat("task-lead")
            .unwrap()
            .unwrap()
            .plan
            .unwrap()
            .images
    };
    assert_eq!(overview_images(&rig).len(), 2);
    assert_eq!(
        rig.core.workspace.task("t1").unwrap().images.len(),
        2,
        "the to-do keeps its own images"
    );

    let Ok(zeron_rpc::RpcReply::Value(replanned)) = mutate(serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead",
        "steps": [{ "title": " Grid " }, { "title": "Checkout" }],
    }))
    .await
    else {
        panic!("the lead re-plans");
    };
    let old = steps;
    let steps = rig.core.workspace.steps_of("task-lead");
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].images, shots, "a step keeps its images by title");
    assert!(steps[1].images.is_empty());
    assert_eq!(
        overview_images(&rig),
        [
            img("aa-overview.png"),
            img("dd-flow.png"),
            img("ee-cart.png")
        ],
        "a step no new step names hands its images to the overview"
    );
    assert_eq!(
        replanned["imagesMoved"],
        serde_json::json!([
            format!(
                "Step \"Grid\" (stepId {}) had 2 images, now on the new step with its title (stepId {}).",
                old[0].id, steps[0].id
            ),
            format!(
                "Step \"Cart\" (stepId {}) had 1 image, now on the overview: no single new step has its title.",
                old[1].id
            ),
        ])
    );

    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "task-lead" }))
        .await
        .unwrap();
    let Ok(zeron_rpc::RpcReply::Value(reply)) = call(
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "task-lead", "task": "build the grid", "stepId": steps[0].id }),
    )
    .await
    else {
        panic!("the step thread starts");
    };
    let thread = reply["taskId"].as_str().unwrap().to_string();
    wait_for(
        || !prompts_with(&rig, "build the grid").is_empty(),
        "the step's first turn",
    )
    .await;
    assert_eq!(attached_to(&rig, "build the grid"), shots);
    let entry = entries(&rig.core, &thread).remove(0);
    let text = match &entry.parts[0] {
        zeron_doc::MessagePart::Text { text, .. } => text.clone(),
        other => panic!("a text part, not {other:?}"),
    };
    assert_eq!(
        text,
        format!(
            "build the grid\n\n{trailer}\n- {}\n- {}",
            shots[0], shots[1]
        ),
        "the step's transcript shows the images the way a composer message does"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn an_orchestrated_task_runs_its_approved_steps_on_bound_threads() {
    let rig = rig(Duration::from_millis(400));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t1", "title": "Shop backend" }))
        .await
        .unwrap();
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "task-lead",
        "spaceId": "space-tt", "orchestrate": true,
    }))
    .await
    .unwrap();
    wait_for(
        || !prompts_with(&rig, "You lead this task (task id t1)").is_empty(),
        "the lead's brief",
    )
    .await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = format!("port:{}", listener.local_addr().unwrap().port());
    let plan = serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead",
        "steps": [{ "title": "Build the API" }, { "title": "Write the docs", "notes": "README" }],
        "overview": "Ship the API", "resources": [port, port],
    });
    let mut stranger = plan.clone();
    stranger["fromChatId"] = "lead".into();
    assert!(mutate(stranger).await.is_err(), "only the lead plans");
    for takeover in [
        serde_json::json!({ "op": "assignTask", "taskId": "t1", "chatId": "lead", "send": false, "fromChatId": "lead" }),
        serde_json::json!({ "op": "updateTask", "taskId": "t1", "patch": { "chatId": null }, "fromChatId": "lead" }),
        serde_json::json!({ "op": "updateTask", "taskId": "t1", "patch": { "completed": true }, "fromChatId": "lead" }),
        serde_json::json!({ "op": "deleteTask", "taskId": "t1", "fromChatId": "lead" }),
    ] {
        assert!(mutate(takeover.clone()).await.is_err(), "{takeover}");
    }
    let mission = rig.core.workspace.task("t1").unwrap();
    assert_eq!(mission.chat_id.as_deref(), Some("task-lead"));
    assert!(mission.completed_at.is_none() && !mission.deleted);
    let mut bad = plan.clone();
    bad["resources"] = serde_json::json!(["port:0"]);
    let Err(err) = mutate(bad).await else {
        panic!("a bad resource key is refused");
    };
    assert!(err.to_string().contains("is not a resource"), "{err}");
    mutate(plan).await.unwrap();
    let plan_of = |rig: &Rig| {
        rig.core
            .workspace
            .chat("task-lead")
            .unwrap()
            .unwrap()
            .plan
            .unwrap()
    };
    assert_eq!(plan_of(&rig).resources, [port.clone()]);
    let steps = rig.core.workspace.steps_of("task-lead");
    assert_eq!(
        steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
        ["Build the API", "Write the docs"]
    );
    let run = |step: &zeron_proto::TaskStep, owner: &str| {
        call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({
                "ownerChatId": owner, "task": format!("do: {}", step.title), "stepId": step.id,
            }),
        )
    };
    let started = |reply: Result<zeron_rpc::RpcReply, zeron_rpc::RpcError>| match reply {
        Ok(zeron_rpc::RpcReply::Value(value)) => value["taskId"].as_str().unwrap().to_string(),
        Ok(_) => panic!("a chat id"),
        Err(err) => panic!("{err}"),
    };
    let refused = |reply: Result<zeron_rpc::RpcReply, zeron_rpc::RpcError>| match reply {
        Err(err) => err.to_string(),
        Ok(_) => panic!("a refusal"),
    };
    let err = refused(run(&steps[0], "task-lead").await);
    assert!(err.contains("plan_pending"), "{err}");
    let err = refused(run(&steps[0], "lead").await);
    assert!(
        err.contains("Only the chat whose plan holds this step runs it"),
        "{err}"
    );

    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "task-lead" }))
        .await
        .unwrap();
    assert!(
        !rig.core
            .workspace
            .chat("task-lead")
            .unwrap()
            .unwrap()
            .plan_pending
    );
    wait_for(
        || !prompts_with(&rig, "The plan is approved. Run it.").is_empty(),
        "the lead's approval message",
    )
    .await;

    let first = started(run(&steps[0], "task-lead").await);
    wait_for(
        || delegation(&rig.core, &first).status == zeron_proto::DelegationStatus::Completed,
        "the first step's thread to finish its turn",
    )
    .await;
    let handback = format!(
        "Step \"Build the API\" (stepId {}) finished a turn on its thread {first}.\nRead it with read_thread, then mark the step done or skipped with the plan tool, action \"step\", or tell the thread what is still missing with send_message_to_thread.",
        steps[0].id
    );
    wait_for(
        || !prompts_with(&rig, &handback).is_empty(),
        "the lead's step message",
    )
    .await;
    let told = prompts_with(&rig, &handback);
    assert_eq!(told.len(), 1, "one handback carrying the step's reply");
    assert!(
        zeron_proto::delegation::wake_notice(&told[0]).is_some(),
        "{}",
        told[0]
    );
    assert!(told[0].contains("noted"), "{}", told[0]);
    assert!(
        told[0].contains(&format!("{first}: Turn: ")),
        "the facts line rides the handback: {}",
        told[0]
    );
    let turn = rig
        .core
        .workspace
        .task_step(&steps[0].id)
        .unwrap()
        .turn
        .expect("the step records its thread's finished turn");
    assert_eq!(turn.ended, zeron_proto::StepTurnEnd::Completed);
    let facts = turn.facts.expect("with its facts");
    assert_eq!((facts.tools, facts.failed, facts.no_text), (0, 0, false));
    let second = started(run(&steps[1], "task-lead").await);
    let err = refused(run(&steps[1], "task-lead").await);
    assert!(err.contains("still running"), "{err}");
    let status = |step_id: &str| {
        let step = rig.core.workspace.task_step(step_id).unwrap();
        let chat = step
            .chat_id
            .as_deref()
            .and_then(|id| rig.core.workspace.chat(id).unwrap());
        let indicator = chat.as_ref().map(|chat| {
            let session = rig.core.sessions.session_status(&chat.id);
            zeron_proto::view::display_status(chat, session.as_ref(), chrono::Utc::now())
        });
        (
            step.chat_id.clone(),
            zeron_proto::step_state(&step, chat.as_ref(), indicator),
        )
    };
    assert_eq!(
        status(&steps[0].id),
        (
            Some(first.clone()),
            zeron_proto::ThreadState::ReadyForReview
        ),
        "a finished turn waits for the lead to mark the step"
    );
    assert_eq!(
        status(&steps[1].id),
        (Some(second.clone()), zeron_proto::ThreadState::Working)
    );
    let thread = rig.core.workspace.chat(&second).unwrap().unwrap();
    assert_eq!(
        thread.title.as_deref(),
        Some("Write the docs"),
        "an untitled step thread takes the step's title"
    );
    assert_eq!(
        thread.delegated_by(),
        Some("task-lead"),
        "a step runs on a thread its lead owns"
    );

    assert_eq!(plan_of(&rig).overview, "Ship the API");
    let edit = |remove: Vec<&str>| {
        serde_json::json!({
            "op": "editPlan", "chatId": "task-lead", "overview": "Ship the API, then its docs",
            "steps": [
                { "stepId": steps[1].id, "title": "Write the docs", "notes": "README and a guide" },
                { "title": "Tag the release", "notes": "After both steps" },
            ],
            "removeStepIds": remove,
        })
    };
    let err = refused(mutate(edit(vec![steps[0].id.as_str()])).await);
    assert!(err.contains("has started"), "{err}");
    assert_eq!(
        plan_of(&rig).overview,
        "Ship the API",
        "a refused edit applies nothing"
    );
    let titles = |rig: &Rig| {
        rig.core
            .workspace
            .steps_of("task-lead")
            .iter()
            .map(|s| (s.title.clone(), s.notes.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&rig).len(), 2);
    assert_eq!(titles(&rig)[1].1, "README");

    mutate(edit(Vec::new())).await.unwrap();
    let edited = "The person edited your plan:";
    wait_for(
        || !prompts_with(&rig, edited).is_empty(),
        "the lead's edit message",
    )
    .await;
    assert_eq!(plan_of(&rig).overview, "Ship the API, then its docs");
    assert_eq!(
        plan_of(&rig).resources,
        [port.clone()],
        "an edit keeps what it does not change"
    );
    let after = titles(&rig);
    assert_eq!(after[1].1, "README and a guide");
    assert_eq!(after[2].0, "Tag the release");
    let added = rig
        .core
        .workspace
        .steps_of("task-lead")
        .into_iter()
        .find(|s| s.title == "Tag the release")
        .unwrap();
    let message = prompts_with(&rig, edited).remove(0);
    for change in [
        "- The overview changed.".to_string(),
        format!(
            "- Step \"Write the docs\" (stepId {}) has a new spec.",
            steps[1].id
        ),
        format!("- New step \"Tag the release\" (stepId {}).", added.id),
    ] {
        assert!(message.contains(&change), "{change} in {message}");
    }

    mutate(serde_json::json!({
        "op": "editPlan", "chatId": "task-lead", "removeStepIds": [added.id],
    }))
    .await
    .unwrap();
    wait_for(
        || prompts_with(&rig, edited).len() == 2,
        "the removal message",
    )
    .await;
    assert!(prompts_with(&rig, edited)[1].contains("is removed"));
    assert_eq!(titles(&rig).len(), 2, "a planned step can be removed");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        prompts_with(&rig, edited).len(),
        2,
        "each edit reaches the lead as one message"
    );

    let side = rig
        .core
        .workspace
        .open_thread("lead", "lead-side")
        .unwrap()
        .id;
    let peer = match call(
        zeron_rpc::methods::CREATE_THREAD,
        serde_json::json!({ "fromChatId": "lead", "prompt": "read the logs" }),
    )
    .await
    {
        Ok(zeron_rpc::RpcReply::Value(value)) => value["chatId"].as_str().unwrap().to_string(),
        _ => panic!("a peer thread"),
    };
    let child = started(
        call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({ "ownerChatId": "lead", "task": "read the logs" }),
        )
        .await,
    );
    for thread in [&peer, &child] {
        wait_for(
            || {
                rig.core
                    .sessions
                    .session_status(thread)
                    .is_some_and(|s| s.last_completed_turn.is_some())
            },
            "the thread's own turn",
        )
        .await;
    }
    wait_for(
        || delegation(&rig.core, &child).status == zeron_proto::DelegationStatus::Completed,
        "the owned child to settle",
    )
    .await;
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t3", "title": "Ship the shop" }))
        .await
        .unwrap();
    mutate(serde_json::json!({
        "op": "assignTask", "taskId": "t3", "chatId": "lead", "orchestrate": true, "attachPlan": true,
    }))
    .await
    .unwrap();
    let attached = "You lead this task (task id t3). This task is a plan for the work this chat is already doing.";
    wait_for(
        || !prompts_with(&rig, attached).is_empty(),
        "the attach brief",
    )
    .await;
    let brief = prompts_with(&rig, attached).remove(0);
    for line in [
        "set that step's threadId to the thread's id",
        "Do a step yourself, or with your own sub-agents, then mark it done",
        "Then stop. The person reviews the plan",
    ] {
        assert!(brief.contains(line), "{line} in {brief}");
    }
    let attach = |thread: &str| {
        serde_json::json!({
            "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
            "steps": [{ "title": "Read the logs", "threadId": thread }, { "title": "Fix the bug" }],
        })
    };
    let err = refused(mutate(attach(&side)).await);
    assert!(err.contains("is not a thread this chat owns"), "{err}");
    let err = refused(mutate(attach("task-lead")).await);
    assert!(err.contains("is not a thread this chat owns"), "{err}");
    let err = refused(mutate(attach(&peer)).await);
    assert!(
        err.contains("is a peer thread") && err.contains("create_chat and its stepId"),
        "{err}"
    );
    assert!(
        rig.core.workspace.steps_of("lead").is_empty(),
        "a refused plan writes no steps"
    );
    mutate(attach(&child)).await.unwrap();
    let planned = rig.core.workspace.steps_of("lead");
    assert_eq!(planned[0].chat_id.as_deref(), Some(child.as_str()));
    assert_eq!(planned[1].chat_id, None);
    let row = rig.core.workspace.chat(&child).unwrap().unwrap();
    let link =
        zeron_proto::thread_link(&row, &rig.core.workspace.read_task_steps().unwrap()).unwrap();
    assert_eq!(
        (link.parent.as_str(), link.kind, link.step_id),
        (
            "lead",
            zeron_proto::LinkKind::Delegated,
            Some(planned[0].id.clone())
        ),
        "the bound child now runs its step"
    );
    assert_eq!(
        status(&planned[0].id),
        (
            Some(child.clone()),
            zeron_proto::ThreadState::ReadyForReview
        ),
        "a child bound after its turn ended reads that turn"
    );
    let err = refused(mutate(attach(&child)).await);
    assert!(err.contains("already runs step \"Read the logs\""), "{err}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        prompts_with(&rig, &format!("finished a turn on its thread {child}")).is_empty(),
        "a turn that ended before the bind wakes nobody"
    );
    rig.core.shutdown().await;
}

async fn rpc_value(
    core: &EngineCore,
    method: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    match zeron_rpc::RpcService::handle(&*core.rpc_service(), method, params).await {
        Ok(zeron_rpc::RpcReply::Value(value)) => value,
        Ok(_) => panic!("a value"),
        Err(err) => panic!("{method}: {err}"),
    }
}

async fn approved_plan(core: &EngineCore, titles: &[&str]) -> Vec<zeron_proto::TaskStep> {
    let mutate = |params| rpc_value(core, zeron_rpc::methods::MUTATE, params);
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t1", "title": "Ship it" })).await;
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "task-lead", "spaceId": "space-tt",
        "orchestrate": true,
    }))
    .await;
    let steps: Vec<_> = titles
        .iter()
        .map(|title| serde_json::json!({ "title": title }))
        .collect();
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead", "steps": steps,
    }))
    .await;
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "task-lead" })).await;
    core.workspace.steps_of("task-lead")
}

async fn run_step(core: &EngineCore, step: &zeron_proto::TaskStep) -> String {
    rpc_value(
        core,
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({
            "ownerChatId": "task-lead", "task": format!("do: {}", step.title), "stepId": step.id,
        }),
    )
    .await["taskId"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_step_thread_stopped_across_a_restart_reads_interrupted_and_its_lead_is_told() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("device-id"), "dev-a").unwrap();

    let crashed = tokio::runtime::Runtime::new().unwrap();
    let (_gate, gate_rx) = tokio::sync::watch::channel(false);
    let (core, step, thread) = crashed.block_on(async {
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(GatedHarness {
            prompts: prompts.clone(),
            gates: [("Build it", gate_rx)].into_iter().collect(),
        }));
        let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
            .expect("engine core assembles");
        core.workspace
            .create_space("space-tt", "dev-a", "/tmp", None, false)
            .expect("space");
        let step = approved_plan(&core, &["Build it"]).await.remove(0);
        wait_for(
            || {
                prompts
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.contains("The plan is approved. Run it."))
                    && idle(&core, "task-lead")
                    && queue_len(&core, "task-lead") == 0
            },
            "the lead's approval turn",
        )
        .await;
        let thread = run_step(&core, &step).await;
        wait_for(|| working(&core, &thread), "the step thread mid-run").await;
        core.doc_host.shutdown_workers().await;
        core.sessions.interrupt(&thread).await.unwrap();
        core.workspace.flush();
        assert!(
            delegation(&core, &thread).is_running(),
            "the engine dies before it settles the stopped run"
        );
        (core, step, thread)
    });
    crashed.shutdown_background();
    drop(core);

    let rebooted = tokio::runtime::Runtime::new().unwrap();
    rebooted.block_on(async {
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(RecordingHarness {
            id: HarnessId::Mock,
            prompts: prompts.clone(),
            attachments: Arc::default(),
            steers: Arc::default(),
            steerable: false,
            step_delay: Duration::from_millis(20),
            reply: "noted",
        }));
        let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
            .expect("engine core reassembles");
        wait_for(
            || delegation(&core, &thread).status == zeron_proto::DelegationStatus::Interrupted,
            "the stopped step thread to settle",
        )
        .await;
        let told = format!(
            "Step \"Build it\" (stepId {}) was interrupted on its thread {thread}.",
            step.id
        );
        wait_for(
            || prompts.lock().unwrap().iter().any(|p| p.contains(&told)),
            "the lead's wake for the stopped step",
        )
        .await;
        assert!(
            !prompts
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.contains("do: Build it")),
            "nothing revived the stopped step"
        );
        let step = core.workspace.task_step(&step.id).unwrap();
        let chat = core.workspace.chat(&thread).unwrap();
        assert_eq!(
            zeron_proto::step_state(&step, chat.as_ref(), Some(zeron_proto::ChatIndicator::Idle)),
            zeron_proto::ThreadState::WaitingOnYou
        );
        core.shutdown().await;
    });
}

#[tokio::test]
async fn a_step_thread_stopped_before_its_first_reply_settles_and_the_step_runs_again() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (_gate, gate_rx) = tokio::sync::watch::channel(false);
    let rig = rig_on(Arc::new(GatedHarness {
        prompts: prompts.clone(),
        gates: [("Build it", gate_rx)].into_iter().collect(),
    }));
    let rig = Rig { prompts, ..rig };
    let core = &rig.core;
    let step = approved_plan(core, &["Build it"]).await.remove(0);
    wait_for(
        || {
            !prompts_with(&rig, "The plan is approved. Run it.").is_empty()
                && idle(core, "task-lead")
        },
        "the lead's approval turn",
    )
    .await;
    let thread = run_step(core, &step).await;
    wait_for(|| working(core, &thread), "the step thread mid-run").await;
    core.sessions.interrupt(&thread).await.unwrap();
    wait_for(
        || delegation(core, &thread).status == zeron_proto::DelegationStatus::Interrupted,
        "the stopped step thread to settle",
    )
    .await;
    let again = run_step(core, &step).await;
    assert_ne!(again, thread, "the lead starts the step again");
    let rerun = core.workspace.task_step(&step.id).unwrap();
    assert_eq!(rerun.chat_id.as_deref(), Some(again.as_str()));
    assert_eq!(
        rerun.earlier,
        [thread.clone()],
        "attempt 1 stays on its step"
    );
    assert_eq!(
        rerun.turn, None,
        "attempt 1's stopped turn is not the new attempt's"
    );
    let first = core.workspace.chat(&thread).unwrap().unwrap();
    assert!(!first.archived, "an earlier attempt is not archived");
    assert_eq!(
        zeron_proto::thread_link(&first, &core.workspace.steps_of("task-lead"))
            .and_then(|link| link.step_id),
        Some(step.id.clone()),
        "attempt 1 still links to its step"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_step_thread_runs_again_for_its_step_only_while_the_step_is_open() {
    let rig = rig(Duration::from_millis(50));
    let core = &rig.core;
    let steps = approved_plan(core, &["Build it", "Write docs", "Tag it"]).await;
    wait_for(
        || !prompts_with(&rig, "The plan is approved. Run it.").is_empty(),
        "the lead's approval message",
    )
    .await;
    wait_for(|| idle(core, "task-lead"), "the lead's approval turn").await;
    let mark_done = |step: &zeron_proto::TaskStep| {
        rpc_value(
            core,
            zeron_rpc::methods::MUTATE,
            serde_json::json!({
                "op": "updateTaskStep", "stepId": step.id, "patch": { "outcome": "done" },
                "fromChatId": "task-lead",
            }),
        )
    };
    let early = run_step(core, &steps[2]).await;
    mark_done(&steps[2]).await;
    assert!(
        delegation(core, &early).is_running(),
        "marked while its thread runs"
    );
    wait_for(
        || !delegation(core, &early).is_running(),
        "the early-marked thread to finish",
    )
    .await;
    wait_for(
        || {
            order(core, &early)
                .is_some_and(|order| order.delivery == zeron_proto::DeliveryState::Disposed)
        },
        "the result of a step marked while its thread runs to be let go",
    )
    .await;
    let marked = run_step(core, &steps[0]).await;
    let open = run_step(core, &steps[1]).await;
    for thread in [&marked, &open] {
        wait_for(
            || !prompts_with(&rig, &format!("on its thread {thread}.")).is_empty(),
            "each step's first handback",
        )
        .await;
    }
    wait_for(|| idle(core, "task-lead"), "the lead's handback turn").await;
    mark_done(&steps[0]).await;
    let before = delegation(core, &marked);

    core.doc_host
        .queue_thread_message(&marked, Some("task-lead"), "FOLLOW-UP: one more check")
        .await
        .unwrap();
    let sent = core
        .doc_host
        .queue_thread_message(&open, Some("task-lead"), "FOLLOW-UP: the guide too")
        .await
        .unwrap();
    wait_for(
        || delegation(core, &open).anchor == sent,
        "the open step's thread to re-open",
    )
    .await;
    let again = format!(
        "Step \"Write docs\" (stepId {}) finished a turn on its thread {open}.",
        steps[1].id
    );
    wait_for(
        || {
            prompts_with(&rig, &again)
                .iter()
                .any(|prompt| prompt.contains(FOLLOW_UP_REPLY))
        },
        "the open step's second handback",
    )
    .await;
    wait_for(
        || {
            idle(core, &marked)
                && entries(core, &marked).iter().any(|e| {
                    e.parts.iter().any(|part| {
                        matches!(part, zeron_doc::MessagePart::Text { text, .. } if text == FOLLOW_UP_REPLY)
                    })
                })
        },
        "the marked step's thread to answer",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        delegation(core, &marked),
        before,
        "a thread whose step is marked done is not re-opened"
    );
    assert!(
        prompts_with(&rig, FOLLOW_UP_REPLY)
            .iter()
            .all(|prompt| !prompt.contains(&format!("on its thread {marked}."))),
        "nor is its lead told"
    );
    assert!(prompts_with(&rig, &format!("on its thread {early}.")).is_empty());
    rig.core.shutdown().await;
}

struct GatedHarness {
    prompts: Arc<Mutex<Vec<String>>>,
    gates: std::collections::HashMap<&'static str, tokio::sync::watch::Receiver<bool>>,
}

#[async_trait]
impl Harness for GatedHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Gated"
    }
    fn supports_steering(&self) -> bool {
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let prompt = request.prompt.clone();
        self.prompts.lock().unwrap().push(prompt.clone());
        let step = prompt
            .lines()
            .last()
            .and_then(|line| line.strip_prefix("do: "))
            .map(str::to_string);
        let (gate, reply) = match step.as_deref() {
            Some("late") => (self.gates.get("late").cloned(), "z".repeat(4_010)),
            Some(title) => (self.gates.get(title).cloned(), format!("{title} is done")),
            None if prompt == "human prompt" => {
                (self.gates.get("lead").cloned(), "lead done".into())
            }
            None => (None, "noted".into()),
        };
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<AgentEvent, HarnessError>>(8);
        tokio::spawn(async move {
            let _controls = controls;
            let _ = tx
                .send(Ok(AgentEvent::SessionStarted {
                    harness: HarnessId::Mock,
                    model: "gated-1".into(),
                    tools: vec![],
                    cwd: "/tmp".into(),
                    session_id: "hs-gated".into(),
                    assistant_message_id: "a-gated".into(),
                }))
                .await;
            if let Some(mut gate) = gate {
                let _ = gate.wait_for(|open| *open).await;
            }
            let _ = tx.send(Ok(AgentEvent::TextDelta { text: reply })).await;
            let _ = tx
                .send(Ok(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: Some("hs-gated".into()),
                }))
                .await;
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

#[tokio::test]
async fn step_handbacks_fold_into_one_lead_message() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (lead, lead_rx) = tokio::sync::watch::channel(false);
    let (second, second_rx) = tokio::sync::watch::channel(false);
    let (steps_gate, steps_rx) = tokio::sync::watch::channel(false);
    let (late, late_rx) = tokio::sync::watch::channel(false);
    let rig = rig_on(Arc::new(GatedHarness {
        prompts: prompts.clone(),
        gates: [
            ("lead", lead_rx),
            ("second", second_rx),
            ("alpha", steps_rx.clone()),
            ("beta", steps_rx),
            ("late", late_rx),
        ]
        .into_iter()
        .collect(),
    }));
    let rig = Rig { prompts, ..rig };
    let core = &rig.core;
    let rpc = core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    mutate(serde_json::json!({ "op": "createTask", "taskId": "t1", "title": "Shop backend" }))
        .await
        .unwrap();
    mutate(serde_json::json!({
        "op": "startTask", "taskId": "t1", "chatId": "task-lead",
        "spaceId": "space-tt", "orchestrate": true,
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "task-lead", "fromChatId": "task-lead",
        "steps": [
            { "title": "first" }, { "title": "second" },
            { "title": "alpha" }, { "title": "beta" }, { "title": "late" },
        ],
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "task-lead" }))
        .await
        .unwrap();
    wait_for(
        || !prompts_with(&rig, "The plan is approved. Run it.").is_empty(),
        "the lead's approval message",
    )
    .await;
    wait_for(|| idle(core, "task-lead"), "the lead's approval turn").await;

    let steps = core.workspace.steps_of("task-lead");
    let run = |step: &zeron_proto::TaskStep| {
        let reply = call(
            zeron_rpc::methods::DELEGATE_TASK,
            serde_json::json!({
                "ownerChatId": "task-lead", "task": format!("do: {}", step.title), "stepId": step.id,
            }),
        );
        let title = step.title.clone();
        async move {
            let Ok(zeron_rpc::RpcReply::Value(value)) = reply.await else {
                panic!("a step thread for {title}");
            };
            value["taskId"].as_str().unwrap().to_string()
        }
    };
    let handbacks = |rig: &Rig| prompts_with(rig, "(stepId ");

    let first = run(&steps[0]).await;
    let second_thread = run(&steps[1]).await;
    second.send(true).unwrap();
    wait_for(|| !handbacks(&rig).is_empty(), "the idle lead's handback").await;
    wait_for(|| idle(core, "task-lead"), "the lead's handback turn").await;
    let early = handbacks(&rig);
    assert_eq!(
        early.len(),
        1,
        "steps settling close together reach an idle lead once: {early:?}"
    );
    for (step, thread) in steps.iter().zip([&first, &second_thread]) {
        assert!(
            early[0].contains(&format!(
                "Step \"{}\" (stepId {}) finished a turn on its thread {thread}.",
                step.title, step.id
            )) && early[0].contains(&format!("{} is done", step.title)),
            "{}",
            early[0]
        );
    }

    queue_human_run(core, "task-lead", "cmd-1", "msg-1");
    wait_for(|| working(core, "task-lead"), "the lead's held turn").await;
    let mut threads = Vec::new();
    for step in &steps[2..] {
        threads.push(run(step).await);
    }
    steps_gate.send(true).unwrap();
    late.send(true).unwrap();
    wait_for(
        || {
            threads
                .iter()
                .all(|thread| !delegation(core, thread).is_running())
        },
        "alpha, beta and late to finish while the lead works",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(handbacks(&rig).len(), 1, "nothing reaches a lead mid-turn");

    lead.send(true).unwrap();
    wait_for(
        || !prompts_with(&rig, &format!("(stepId {})", steps[4].id)).is_empty(),
        "the folded handback's turn",
    )
    .await;
    wait_for(|| idle(core, "task-lead"), "the lead's handback turn").await;
    let all = handbacks(&rig);
    assert_eq!(all.len(), 2, "one lead message per fold: {all:?}");
    let message = &all[1];
    for (step, thread) in steps[2..].iter().zip(&threads) {
        assert!(
            message.contains(&format!(
                "Step \"{}\" (stepId {}) finished a turn on its thread {thread}.",
                step.title, step.id
            )),
            "{message}"
        );
    }
    assert!(
        message.contains(&"z".repeat(4_010)),
        "the whole reply rides the wake"
    );
    assert!(message.ends_with(
        "Read them with read_thread, then mark each step done or skipped with the plan tool, action \"step\", or tell its thread what is still missing with send_message_to_thread."
    ));
    core.shutdown().await;
}

#[tokio::test]
async fn a_mission_chat_waits_for_approval_only_on_a_plan_from_the_persons_message() {
    let rig = rig(Duration::from_millis(20));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let mission = |approve| zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: None,
        reasoning: None,
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::FullAccess,
        plan: true,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        tandem: None,
        mission: Some(zeron_proto::ChatMission {
            same_agents: false,
            approve,
            size: zeron_proto::PlanSize::Medium,
        }),
    };
    let stored: zeron_proto::ChatConfig =
        serde_json::from_value(serde_json::to_value(mission(true)).unwrap()).unwrap();
    assert!(!stored.plan, "Mission wins over the harness plan mode");
    rig.core.workspace.set_chat_config("lead", &stored).unwrap();
    let lead = |rig: &Rig| rig.core.workspace.chat("lead").unwrap().unwrap();
    let plan = |title: &str| {
        serde_json::json!({
            "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
            "steps": [{ "title": title }],
        })
    };
    let turn_over =
        |rig: &Rig, needle: &str| !prompts_with(rig, needle).is_empty() && idle(&rig.core, "lead");

    queue_run(&rig.core, "lead", "c1", "m1", "build the shop");
    wait_for(
        || !prompts_with(&rig, zeron_proto::MISSION_BRIEF_OPENING).is_empty(),
        "the mission brief",
    )
    .await;
    let brief = prompts_with(&rig, zeron_proto::MISSION_BRIEF_OPENING).remove(0);
    assert!(brief.contains("build the shop"), "{brief}");
    assert!(brief.contains("Then stop."), "{brief}");
    assert!(brief.contains("Plan at most 10 steps."), "{brief}");
    assert!(
        !lead(&rig).plan_pending,
        "nothing waits before a step exists"
    );
    let eleven: Vec<_> = (0..11)
        .map(|n| serde_json::json!({ "title": format!("Step {n}") }))
        .collect();
    let Err(err) = mutate(serde_json::json!({
        "op": "planSteps", "chatId": "lead", "fromChatId": "lead", "steps": eleven,
    }))
    .await
    else {
        panic!("an eleven-step plan is over Medium");
    };
    let err = err.to_string();
    assert!(
        err.contains("This mission is Medium: a plan holds up to 10 steps. Merge steps and write again."),
        "{err}"
    );
    assert!(!lead(&rig).plan_pending, "the refused write leaves nothing");
    mutate(plan("Build the API")).await.unwrap();
    assert!(lead(&rig).plan_pending, "the plan waits for the person");
    assert_eq!(
        lead(&rig).plan.and_then(|plan| plan.size),
        Some(zeron_proto::PlanSize::Medium),
        "the mission's size goes on the plan its turn writes"
    );
    let Err(err) = call(
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead", "task": "anything" }),
    )
    .await
    else {
        panic!("a bare delegate_task waits for the approval too");
    };
    assert!(err.to_string().contains("plan_pending"), "{err}");

    wait_for(
        || turn_over(&rig, "build the shop"),
        "the mission turn to end",
    )
    .await;
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "lead" }))
        .await
        .unwrap();
    assert!(!lead(&rig).plan_pending);
    wait_for(
        || !prompts_with(&rig, zeron_proto::PLAN_APPROVED_PROMPT).is_empty(),
        "the approval message",
    )
    .await;
    mutate(plan("Write the docs")).await.unwrap();
    assert!(
        !lead(&rig).plan_pending,
        "a step added after the approval does not ask again"
    );
    wait_for(
        || turn_over(&rig, zeron_proto::PLAN_APPROVED_PROMPT),
        "the approval turn to end",
    )
    .await;

    queue_run(&rig.core, "lead", "c2", "m2", "and a cart");
    wait_for(
        || turn_over(&rig, "and a cart"),
        "the second mission turn to end",
    )
    .await;
    rig.core
        .workspace
        .create_chat("peer", Some("space-tt"), None, None, None)
        .unwrap();
    rig.core
        .doc_host
        .queue_thread_message("lead", Some("peer"), "the cart research is done")
        .await
        .unwrap();
    wait_for(
        || turn_over(&rig, "the cart research is done"),
        "the woken turn to end",
    )
    .await;
    mutate(plan("Add the cart")).await.unwrap();
    assert!(
        lead(&rig).plan_pending,
        "a plan the person's message led to asks, even when another chat opened the turn"
    );
    mutate(serde_json::json!({ "op": "approvePlan", "chatId": "lead" }))
        .await
        .unwrap();
    wait_for(
        || {
            prompts_with(&rig, zeron_proto::PLAN_APPROVED_PROMPT).len() == 2
                && idle(&rig.core, "lead")
        },
        "the second approval turn to end",
    )
    .await;

    queue_run(&rig.core, "lead", "c3", "m3", "and payments");
    wait_for(
        || turn_over(&rig, "and payments"),
        "the payments turn to end",
    )
    .await;
    queue_run(&rig.core, "lead", "c4", "m4", "/status now");
    wait_for(
        || turn_over(&rig, "/status now"),
        "the command's turn to end",
    )
    .await;
    mutate(plan("Add payments")).await.unwrap();
    assert!(
        !lead(&rig).plan_pending,
        "a command the person sends ends the mission turn"
    );

    let chat_mode = zeron_proto::ChatConfig {
        plan: false,
        mission: None,
        tandem: None,
        ..mission(true)
    };
    queue_run(&rig.core, "lead", "c5", "m5", "and returns");
    wait_for(|| turn_over(&rig, "and returns"), "the returns turn to end").await;
    rig.core
        .workspace
        .set_chat_config("lead", &chat_mode)
        .unwrap();
    mutate(plan("Add returns")).await.unwrap();
    assert!(!lead(&rig).plan_pending, "with Mission off nothing waits");
    rig.core.workspace.set_chat_config("lead", &stored).unwrap();
    mutate(plan("Add returns again")).await.unwrap();
    assert!(
        !lead(&rig).plan_pending,
        "the write with Mission off took the mission turn"
    );

    queue_run(&rig.core, "lead", "c6", "m6", "and search");
    wait_for(|| turn_over(&rig, "and search"), "the search turn to end").await;
    rig.core
        .workspace
        .set_chat_config("lead", &chat_mode)
        .unwrap();
    queue_run(&rig.core, "lead", "c7", "m7", "just a question");
    wait_for(
        || turn_over(&rig, "just a question"),
        "the plain turn to end",
    )
    .await;
    rig.core.workspace.set_chat_config("lead", &stored).unwrap();
    mutate(plan("Add search")).await.unwrap();
    assert!(
        !lead(&rig).plan_pending,
        "the person's message with Mission off ends the mission turn"
    );

    let briefed = prompts_with(&rig, zeron_proto::MISSION_BRIEF_OPENING);
    for unbriefed in [
        zeron_proto::PLAN_APPROVED_PROMPT,
        "the cart research is done",
        "/status now",
        "just a question",
    ] {
        assert!(
            briefed.iter().all(|prompt| !prompt.contains(unbriefed)),
            "{unbriefed}: {briefed:?}"
        );
    }
    assert_eq!(
        briefed.len(),
        5,
        "only the person's typed messages with Mission on carry the brief"
    );

    rig.core
        .workspace
        .set_chat_config("lead", &mission(false))
        .unwrap();
    queue_run(&rig.core, "lead", "c8", "m8", "and a checkout");
    wait_for(
        || turn_over(&rig, "and a checkout"),
        "the unapproved mission turn to end",
    )
    .await;
    let unapproved: Vec<String> = prompts_with(&rig, zeron_proto::MISSION_BRIEF_OPENING)
        .into_iter()
        .filter(|prompt| prompt.contains("and a checkout"))
        .collect();
    assert_eq!(unapproved.len(), 1);
    assert!(!unapproved[0].contains("Then stop."), "{}", unapproved[0]);
    mutate(plan("Build the checkout")).await.unwrap();
    assert!(!lead(&rig).plan_pending, "with approval off nothing waits");
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_message_read_mid_turn_over_a_plan_that_ran_starts_plan_two() {
    let rig = rig_with(Duration::from_millis(700), true);
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let config = zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: None,
        reasoning: None,
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::FullAccess,
        plan: false,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        tandem: None,
        mission: Some(zeron_proto::ChatMission {
            same_agents: false,
            approve: true,
            size: zeron_proto::PlanSize::Medium,
        }),
    };
    rig.core.workspace.set_chat_config("lead", &config).unwrap();
    let plan = |titles: &[&str]| {
        let steps: Vec<_> = titles
            .iter()
            .map(|title| serde_json::json!({ "title": title }))
            .collect();
        serde_json::json!({ "op": "planSteps", "chatId": "lead", "fromChatId": "lead", "steps": steps })
    };
    let lead = |rig: &Rig| rig.core.workspace.chat("lead").unwrap().unwrap();

    queue_run(&rig.core, "lead", "c1", "m1", "grade the outputs");
    wait_for(|| working(&rig.core, "lead"), "the first goal's turn").await;
    mutate(plan(&["Parse", "Grade"])).await.unwrap();
    let first = rig.core.workspace.steps_of("lead");
    for step in &first {
        mutate(serde_json::json!({
            "op": "updateTaskStep", "stepId": step.id, "patch": { "outcome": "skipped" }, "fromChatId": "lead",
        }))
        .await
        .unwrap();
    }
    queue_steer(&rig.core, "lead", "s1", "now the cart");
    wait_for(
        || rig.steers.lock().unwrap().iter().any(|s| s.contains("now the cart")),
        "the steer read mid-turn",
    )
    .await;
    mutate(plan(&["Cart"])).await.unwrap();
    let chat = lead(&rig);
    let plan_now = chat.plan.clone().unwrap();
    assert_eq!(
        (plan_now.number(), plan_now.closed.len()),
        (2, 1),
        "a goal read mid-turn closes the plan that ran, as one sent to an idle lead does"
    );
    assert_eq!(plan_now.closed[0].until.as_deref(), Some("msg-s1"));
    assert!(chat.plan_pending, "and its plan waits for the person");
}

#[tokio::test]
async fn a_plan_takes_a_changed_size_until_a_step_of_it_runs() {
    let rig = rig(Duration::from_millis(500));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let sized = |size| zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: None,
        reasoning: None,
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::FullAccess,
        plan: false,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        tandem: None,
        mission: Some(zeron_proto::ChatMission {
            same_agents: false,
            approve: false,
            size,
        }),
    };
    let plan = |count: usize| {
        let steps: Vec<_> = (0..count)
            .map(|n| serde_json::json!({ "title": format!("Step {n}") }))
            .collect();
        serde_json::json!({ "op": "planSteps", "chatId": "lead", "fromChatId": "lead", "steps": steps })
    };
    let size = |rig: &Rig| {
        rig.core
            .workspace
            .chat("lead")
            .unwrap()
            .unwrap()
            .plan
            .and_then(|plan| plan.size)
    };
    let turn_over =
        |rig: &Rig, needle: &str| !prompts_with(rig, needle).is_empty() && idle(&rig.core, "lead");

    rig.core
        .workspace
        .set_chat_config("lead", &sized(zeron_proto::PlanSize::Medium))
        .unwrap();
    queue_run(&rig.core, "lead", "c1", "m1", "grade the outputs");
    wait_for(|| turn_over(&rig, "grade the outputs"), "the first goal").await;
    mutate(plan(2)).await.unwrap();
    rig.core
        .workspace
        .set_chat_config("lead", &sized(zeron_proto::PlanSize::Large))
        .unwrap();
    queue_run(&rig.core, "lead", "c2", "m2", "grade them all");
    wait_for(|| turn_over(&rig, "grade them all"), "the second goal").await;
    mutate(plan(11)).await.unwrap();
    assert_eq!(
        size(&rig),
        Some(zeron_proto::PlanSize::Large),
        "a plan nothing ran in takes the size of the goal that rewrites it"
    );

    let first = rig.core.workspace.steps_of("lead");
    rpc_value(
        &rig.core,
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead", "task": "do: Step 0", "stepId": first[0].id }),
    )
    .await;
    rig.core
        .workspace
        .set_chat_config("lead", &sized(zeron_proto::PlanSize::Small))
        .unwrap();
    queue_run(&rig.core, "lead", "c3", "m3", "drop the last one");
    wait_for(
        || !prompts_with(&rig, "drop the last one").is_empty(),
        "the third goal",
    )
    .await;
    mutate(plan(9)).await.unwrap();
    assert_eq!(
        size(&rig),
        Some(zeron_proto::PlanSize::Large),
        "a smaller size waits for the next plan: this one's running step stays"
    );
}

#[tokio::test]
async fn a_new_goal_adds_to_a_plan_with_steps_to_run_and_starts_plan_two_once_all_are_finished() {
    let rig = rig(Duration::from_millis(20));
    let rpc = rig.core.rpc_service();
    let call = |method: &'static str, params: serde_json::Value| {
        let rpc = rpc.clone();
        async move { zeron_rpc::RpcService::handle(&*rpc, method, params).await }
    };
    let mutate = |params| call(zeron_rpc::methods::MUTATE, params);
    let config = zeron_proto::ChatConfig {
        harness: HarnessId::Mock,
        model: None,
        reasoning: None,
        unrecognized_reasoning: None,
        model_options: Default::default(),
        sandbox: SandboxLevel::WorkspaceWrite,
        unrecognized_sandbox: None,
        access: zeron_proto::AccessMode::FullAccess,
        plan: true,
        instructions: String::new(),
        profile_id: None,
        instance_id: None,
        disabled_tools: Vec::new(),
        tandem: None,
        mission: Some(zeron_proto::ChatMission {
            same_agents: false,
            approve: false,
            size: zeron_proto::PlanSize::Medium,
        }),
    };
    rig.core.workspace.set_chat_config("lead", &config).unwrap();
    let plan = |titles: &[&str], overview: &str| {
        let steps: Vec<_> = titles
            .iter()
            .map(|title| serde_json::json!({ "title": title }))
            .collect();
        serde_json::json!({
            "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
            "steps": steps, "overview": overview,
        })
    };
    let chat_plan = |rig: &Rig| {
        rig.core
            .workspace
            .chat("lead")
            .unwrap()
            .unwrap()
            .plan
            .unwrap()
    };
    let steps = |rig: &Rig| {
        rig.core
            .workspace
            .steps_of("lead")
            .into_iter()
            .map(|step| (step.title, step.plan))
            .collect::<Vec<_>>()
    };
    let turn_over =
        |rig: &Rig, needle: &str| !prompts_with(rig, needle).is_empty() && idle(&rig.core, "lead");

    queue_run(&rig.core, "lead", "c1", "m1", "grade the outputs");
    wait_for(|| turn_over(&rig, "grade the outputs"), "the first goal").await;
    mutate(plan(&["Parse", "Grade"], "Grade them"))
        .await
        .unwrap();
    let first = rig.core.workspace.steps_of("lead");
    let thread = rpc_value(
        &rig.core,
        zeron_rpc::methods::DELEGATE_TASK,
        serde_json::json!({ "ownerChatId": "lead", "task": "do: Parse", "stepId": first[0].id }),
    )
    .await["taskId"]
        .as_str()
        .unwrap()
        .to_string();
    let finished = |rig: &Rig| {
        rig.core
            .workspace
            .chat(&thread)
            .unwrap()
            .and_then(|chat| chat.delegation)
            .is_some_and(|d| d.status == zeron_proto::DelegationStatus::Completed)
    };
    wait_for(
        || finished(&rig) && idle(&rig.core, "lead"),
        "Parse ready for review",
    )
    .await;
    mutate(plan(&["Grade", "Report"], "Grade them, then report"))
        .await
        .unwrap();
    assert_eq!(
        steps(&rig),
        [
            ("Parse".into(), 1),
            ("Grade".into(), 1),
            ("Report".into(), 1)
        ],
        "a write outside a goal's turn edits the plan it is in"
    );
    assert!(chat_plan(&rig).closed.is_empty());

    queue_run(&rig.core, "lead", "c2", "m2", "now the cart");
    wait_for(|| turn_over(&rig, "now the cart"), "the second goal").await;
    assert!(
        prompts_with(&rig, "now the cart")[0].contains("keeps its steps that have not run yet (Grade; Report)"),
        "the lead is told which steps stay"
    );
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
        "steps": [], "overview": "Add the cart",
    }))
    .await
    .unwrap();
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
        "steps": [{ "title": "Cart" }],
    }))
    .await
    .unwrap();
    assert_eq!(
        steps(&rig),
        [
            ("Parse".into(), 1),
            ("Grade".into(), 1),
            ("Report".into(), 1),
            ("Cart".into(), 1),
        ],
        "a goal over a plan with steps still to run adds to it"
    );
    assert!(chat_plan(&rig).closed.is_empty());

    for step in rig.core.workspace.steps_of("lead").iter().skip(1) {
        mutate(serde_json::json!({
            "op": "updateTaskStep", "stepId": step.id, "patch": { "outcome": "skipped" }, "fromChatId": "lead",
        }))
        .await
        .unwrap();
    }
    queue_run(&rig.core, "lead", "c3", "m3", "now the checkout");
    wait_for(|| turn_over(&rig, "now the checkout"), "the third goal").await;
    mutate(serde_json::json!({
        "op": "planSteps", "chatId": "lead", "fromChatId": "lead",
        "steps": [], "overview": "Build the checkout",
    }))
    .await
    .unwrap();
    let plan_now = chat_plan(&rig);
    assert_eq!(
        plan_now.number(),
        2,
        "a goal over a plan whose every step is finished starts the next, an overview alone too"
    );
    assert_eq!(plan_now.closed.len(), 1);
    let closed = &plan_now.closed[0];
    assert_eq!(
        (
            closed.number,
            closed.overview.as_str(),
            closed.until.as_deref()
        ),
        (1, "Add the cart", Some("m3"))
    );
    assert!(closed.written_at <= closed.closed_at);
    mutate(plan(&["Checkout"], "Build the checkout"))
        .await
        .unwrap();

    queue_run(&rig.core, "lead", "c4", "m4", "now the refunds");
    wait_for(|| turn_over(&rig, "now the refunds"), "the fourth goal").await;
    mutate(plan(&["Refunds", "Payments"], "Build the refunds"))
        .await
        .unwrap();
    let plan_now = chat_plan(&rig);
    assert_eq!(
        (plan_now.number(), plan_now.closed.len()),
        (2, 1),
        "a goal over a plan nothing ran in replaces it"
    );
    assert_eq!(plan_now.overview, "Build the refunds");
    assert_eq!(
        steps(&rig),
        [
            ("Parse".into(), 1),
            ("Grade".into(), 1),
            ("Report".into(), 1),
            ("Cart".into(), 1),
            ("Refunds".into(), 2),
            ("Payments".into(), 2),
        ]
    );

    mutate(serde_json::json!({
        "op": "updateTaskStep", "stepId": first[0].id, "patch": { "outcome": "done" }, "fromChatId": "lead",
    }))
    .await
    .unwrap();
    assert_eq!(
        rig.core.workspace.task_step(&first[0].id).unwrap().outcome,
        Some(zeron_proto::StepOutcome::Done),
        "a closed plan's review step can still be marked done"
    );
    assert!(
        mutate(serde_json::json!({ "op": "carryStep", "stepId": first[0].id }))
            .await
            .is_err(),
        "a step that ran stays in its plan"
    );

    mutate(plan(
        &["Refunds", "Payments", "Receipts"],
        "Build the refunds",
    ))
    .await
    .unwrap();
    let plan_now = chat_plan(&rig);
    assert_eq!(
        (plan_now.number(), plan_now.closed.len()),
        (2, 1),
        "a rewrite outside a goal's turn stays in the current plan"
    );
    assert_eq!(steps(&rig).len(), 7);
    rig.core.shutdown().await;
}
