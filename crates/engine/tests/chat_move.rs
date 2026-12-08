#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::json;

use zeron_doc::{MessageRole, MessageStatus, SessionCommandPayload};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, Chat, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SandboxLevel,
    SteeringMode,
};
use zeron_rpc::{LinkCache, LinkCacheConfig, RpcClient, StaticToken, methods};

#[path = "support/device_rooms.rs"]
mod device_rooms;

type Runs = Arc<Mutex<Vec<(String, String)>>>;
type Gate = Arc<Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>;

struct Recorder {
    runs: Runs,
    secrets: Arc<Mutex<Vec<String>>>,
    gate: Gate,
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
        false
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[ReasoningLevel::Medium]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.runs
            .lock()
            .unwrap()
            .push((request.cwd.clone(), request.prompt.clone()));
        let secret = request
            .mcp
            .as_ref()
            .and_then(|server| server.env.get(zeron_rpc::COMPUTER_RUN_SECRET_ENV).cloned());
        self.secrets.lock().unwrap().extend(secret);
        let gate = self.gate.lock().unwrap().take();
        let events: Vec<Result<AgentEvent, HarnessError>> = vec![
            Ok(AgentEvent::SessionStarted {
                harness: HarnessId::Mock,
                model: "mock-1".into(),
                tools: vec![],
                cwd: request.cwd.clone(),
                session_id: "sess-move".into(),
                assistant_message_id: "a-1".into(),
            }),
            Ok(AgentEvent::TextDelta {
                text: "the parser is half rewritten".into(),
            }),
        ];
        let end = futures::stream::once(async move {
            let status = match gate {
                Some(gate) => tokio::select! {
                    _ = gate => DoneStatus::Completed,
                    _ = controls.interrupt.cancelled() => DoneStatus::Interrupted,
                },
                None => DoneStatus::Completed,
            };
            Ok(AgentEvent::Done {
                status,
                result: None,
                error: None,
                session_id: Some("sess-move".into()),
            })
        });
        Ok(futures::stream::iter(events).chain(end).boxed())
    }
}

struct Engine {
    core: EngineCore,
    client: RpcClient,
    runs: Runs,
    secrets: Arc<Mutex<Vec<String>>>,
    gate: Gate,
    _host: zeron_rpc::HostRelay,
}

fn engine(dir: &Path, device: &str, rooms: &str, registry_url: &str) -> Engine {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("device-id"), device).unwrap();
    let runs: Runs = Arc::default();
    let secrets: Arc<Mutex<Vec<String>>> = Arc::default();
    let gate: Gate = Arc::default();
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(Recorder {
        runs: runs.clone(),
        secrets: secrets.clone(),
        gate: gate.clone(),
    }));
    let core = EngineCore::assemble(dir, Arc::new(registry), HarnessId::Mock, None)
        .expect("engine assembles");
    core.sessions.set_ipc_port(1);
    core.workspace.connect_registry_url(registry_url);
    let mut links =
        LinkCacheConfig::new(rooms.to_string(), Arc::new(StaticToken("test-user".into())));
    links.probe_timeout = Duration::from_secs(5);
    let me = device.to_owned();
    links.caller_proof = Some(Arc::new(move |_: &str, _: &str, _: i64| {
        Some(zeron_rpc::CallerProof {
            device: me.clone(),
            key: "test-key".into(),
            signature: "test-sig".into(),
        })
    }));
    core.set_links(LinkCache::new(links));
    let host = core.start_host_relay(rooms);
    let client = zeron_rpc::memory_client(core.rpc_service());
    Engine {
        core,
        client,
        runs,
        secrets,
        gate,
        _host: host,
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@test")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@test")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn wait_for<F>(mut predicate: F, what: &str)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn texts(core: &EngineCore, chat: &str, role: MessageRole) -> Vec<String> {
    core.doc_host
        .open(chat)
        .ok()
        .and_then(|handle| handle.doc().read_entries().ok())
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry.role == role && entry.status != Some(MessageStatus::Streaming))
        .map(|entry| serde_json::to_string(&entry.parts).unwrap())
        .collect()
}

fn run(message_id: &str, prompt: &str, cwd: &str) -> SessionCommandPayload {
    SessionCommandPayload::Run {
        request: RunRequest {
            mcp: None,
            prompt: prompt.into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: Default::default(),
            cwd: cwd.into(),
            sandbox: SandboxLevel::WorkspaceWrite,
            auto_approve: true,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            code_mode: false,
            zeron_mcp_only: false,
            attachments: Vec::new(),
            resume: None,
            worktree: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        },
        message_id: message_id.into(),
    }
}

struct Devices {
    a: Engine,
    b: Engine,
    root: PathBuf,
    here: PathBuf,
    there: PathBuf,
    rooms: String,
    _registry: zeron_sync::registry::mock_server::MockRegistryServer,
    _tmp: tempfile::TempDir,
}

async fn two_devices_with_one_turn() -> Devices {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rooms = device_rooms::device_rooms().await;
    let registry = zeron_sync::registry::mock_server::MockRegistryServer::start().await;
    let a = engine(&root.join("data-a"), "dev-a", &rooms, &registry.url());
    let b = engine(&root.join("data-b"), "dev-b", &rooms, &registry.url());
    b.client
        .call(
            methods::SET_WORKTREE_SETTINGS,
            json!({ "useCustomDirectory": true, "customDirectory": root.join("worktrees-b") }),
        )
        .await
        .expect("worktree directory on b");

    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&seed, &["init", "-q", "-b", "main"]);
    std::fs::write(seed.join("parser.rs"), "fn parse() {}\n").unwrap();
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "base"]);
    git(
        &seed,
        &[
            "push",
            "-q",
            root.join("origin.git").to_str().unwrap(),
            "main",
        ],
    );
    for name in ["here", "there"] {
        git(&root, &["clone", "-q", "origin.git", name]);
    }
    let (here, there) = (root.join("here"), root.join("there"));
    a.core
        .workspace
        .create_space("space-a", "dev-a", here.to_str().unwrap(), None, true)
        .unwrap();
    b.core
        .workspace
        .create_space("space-b", "dev-b", there.to_str().unwrap(), None, true)
        .unwrap();
    let ready = |core: &EngineCore| {
        let spaces = core.workspace.read_spaces().unwrap_or_default();
        let id = |space: &str| {
            spaces
                .iter()
                .find(|s| s.id == space)
                .and_then(|s| s.repository_id.clone())
        };
        id("space-a").is_some_and(|id| id.starts_with("commit:"))
            && id("space-a") == id("space-b")
            && core
                .workspace
                .read_devices()
                .unwrap_or_default()
                .iter()
                .any(|d| d.id == "dev-b" && d.supports(zeron_proto::capabilities::CHAT_MOVE_V1))
    };
    wait_for(
        || ready(&a.core) && ready(&b.core),
        "both devices to know the repository",
    )
    .await;

    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "chat-src", "deviceId": "dev-a", "spaceId": "space-a" }),
        )
        .await
        .expect("createChat");
    a.core
        .workspace
        .rename_chat("chat-src", "Parser rewrite")
        .unwrap();
    a.core
        .doc_host
        .queue_command(
            "chat-src",
            run("msg-1", "rewrite the parser", here.to_str().unwrap()),
        )
        .expect("queue run");
    wait_for(
        || !texts(&a.core, "chat-src", MessageRole::Assistant).is_empty(),
        "the first turn on a",
    )
    .await;
    wait_for(
        || {
            a.core
                .sessions
                .session_status("chat-src")
                .is_none_or(|s| s.status == zeron_proto::SessionStatus::Idle)
        },
        "the source chat to go idle",
    )
    .await;
    Devices {
        a,
        b,
        root,
        here,
        there,
        rooms,
        _registry: registry,
        _tmp: tmp,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_continues_on_another_device_with_its_branch_and_uncommitted_changes() {
    let Devices {
        a,
        b,
        root,
        here,
        there,
        _registry,
        _tmp,
        ..
    } = two_devices_with_one_turn().await;

    git(&here, &["switch", "-q", "-c", "parser-rewrite"]);
    std::fs::write(here.join("lexer.rs"), "fn lex() {}\n").unwrap();
    git(&here, &["add", "lexer.rs"]);
    git(&here, &["commit", "-q", "-m", "unpushed lexer"]);
    let tip = git(&here, &["rev-parse", "HEAD"]);
    std::fs::write(here.join("parser.rs"), "fn parse() { todo!() }\n").unwrap();
    std::fs::write(here.join("notes.md"), "half done\n").unwrap();
    let there_before = git(&there, &["status", "--porcelain", "--branch"]);

    let moved = a
        .client
        .call(
            methods::MOVE_CHAT,
            json!({
                "sourceChatId": "chat-src",
                "chatId": "chat-moved",
                "toDeviceId": "dev-b",
                "continuation": "finish the parser",
            }),
        )
        .await
        .expect("move");
    let chat: Chat = serde_json::from_value(moved).unwrap();
    assert_eq!(chat.device_id, "dev-b");
    assert_eq!(chat.space_id.as_deref(), Some("space-b"));
    assert_eq!(chat.branch.as_deref(), Some("parser-rewrite"));
    assert_eq!(chat.title.as_deref(), Some("Parser rewrite (cont.)"));
    let landed = PathBuf::from(chat.cwd.clone().expect("a folder"));
    assert!(landed.starts_with(root.join("worktrees-b")), "{landed:?}");
    assert_eq!(git(&landed, &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        git(&landed, &["symbolic-ref", "--short", "HEAD"]),
        "parser-rewrite"
    );
    let mut status: Vec<String> = git(&landed, &["status", "--porcelain"])
        .lines()
        .map(|line| line.trim().to_string())
        .collect();
    status.sort();
    assert_eq!(status, ["?? notes.md", "M parser.rs"]);
    assert_eq!(
        std::fs::read_to_string(landed.join("parser.rs")).unwrap(),
        "fn parse() { todo!() }\n"
    );
    assert_eq!(
        git(&there, &["status", "--porcelain", "--branch"]),
        there_before
    );
    assert_eq!(git(&here, &["for-each-ref", "refs/zeron"]), "");

    wait_for(
        || !b.runs.lock().unwrap().is_empty(),
        "the continuation to run on b",
    )
    .await;
    let (cwd, prompt) = b.runs.lock().unwrap()[0].clone();
    assert_eq!(PathBuf::from(cwd), landed);
    assert!(prompt.contains("finish the parser"), "{prompt}");
    assert!(prompt.contains("rewrite the parser"), "{prompt}");
    assert!(prompt.contains("the parser is half rewritten"), "{prompt}");

    let noted = texts(&a.core, "chat-src", MessageRole::System);
    assert!(
        noted
            .iter()
            .any(|note| note.contains("Continued on ") && note.contains("Parser rewrite (cont.)")),
        "{noted:?}"
    );
    wait_for(
        || a.core.workspace.chat("chat-moved").ok().flatten().is_some(),
        "the moved chat to show on a",
    )
    .await;
    assert_eq!(
        move_state(&a.core, "chat-src"),
        Some(zeron_proto::ChatMoveState::Moved)
    );

    let again = a
        .client
        .call(
            methods::MOVE_CHAT,
            json!({ "sourceChatId": "chat-src", "chatId": "chat-moved", "toDeviceId": "dev-b" }),
        )
        .await
        .expect("a retry answers with the chat it made");
    assert_eq!(again["id"], "chat-moved");
    assert_eq!(git(&there, &["worktree", "list"]).lines().count(), 2);

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_moves_to_a_device_that_never_had_the_project() {
    let Devices {
        a,
        b,
        root,
        here,
        there,
        _registry,
        _tmp,
        ..
    } = two_devices_with_one_turn().await;
    b.client
        .call(
            methods::MUTATE,
            json!({ "op": "deleteSpace", "spaceId": "space-b" }),
        )
        .await
        .expect("b forgets the project");
    wait_for(
        || a.core.workspace.space("space-b").ok().flatten().is_none(),
        "a to see b without the project",
    )
    .await;
    let targets = a
        .client
        .call(methods::MOVE_CHAT_TARGETS, json!({ "chatId": "chat-src" }))
        .await
        .expect("targets");
    assert_eq!(targets["targets"][0]["clones"], true, "{targets}");
    assert!(targets["targets"][0]["reason"].is_null(), "{targets}");

    git(&here, &["switch", "-q", "-c", "parser-rewrite"]);
    std::fs::write(here.join("lexer.rs"), "fn lex() {}\n").unwrap();
    git(&here, &["add", "lexer.rs"]);
    git(&here, &["commit", "-q", "-m", "unpushed lexer"]);
    let tip = git(&here, &["rev-parse", "HEAD"]);
    std::fs::write(here.join("notes.md"), "half done\n").unwrap();
    let before = git(&here, &["status", "--porcelain", "--branch"]);
    let config = json!({ "harness": "mock", "sandbox": "workspace-write", "access": "supervised" });
    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createBot", "botId": "keeper", "name": "Keeper", "memory": true, "config": config }),
        )
        .await
        .expect("a Bot");
    let mut owned = config.clone();
    owned["profileId"] = json!("keeper");
    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "setChatConfig", "chatId": "chat-src", "config": owned }),
        )
        .await
        .expect("the chat is the Bot's");
    a.client
        .call(
            methods::BOT_MEMORY,
            json!({ "botId": "keeper", "action": "write", "path": "MEMORY.md", "content": "- rule" }),
        )
        .await
        .expect("a note");
    wait_for(
        || b.core.workspace.bot("keeper").is_some(),
        "b to know the Bot",
    )
    .await;

    let moved = a
        .client
        .call(
            methods::MOVE_CHAT,
            json!({ "sourceChatId": "chat-src", "chatId": "chat-moved", "toDeviceId": "dev-b" }),
        )
        .await
        .expect("move");
    let chat: Chat = serde_json::from_value(moved).unwrap();
    assert_eq!(chat.device_id, "dev-b");
    assert_eq!(
        a.core
            .workspace
            .bot("keeper")
            .and_then(|bot| bot.home_device_id)
            .as_deref(),
        Some("dev-b"),
        "the Bot's home follows its moved chat"
    );
    assert_eq!(
        std::fs::read_to_string(b.core.repos.data_dir().join("bots/keeper/memory/MEMORY.md"))
            .unwrap(),
        "- rule"
    );
    let space = b
        .core
        .workspace
        .space(chat.space_id.as_deref().expect("a project"))
        .unwrap()
        .expect("the project b cloned");
    assert!(
        Path::new(&space.path).starts_with(b.core.repos.data_dir().join("projects")),
        "{}",
        space.path
    );
    assert_eq!(git(Path::new(&space.path), &["rev-parse", "HEAD"]), tip);
    let landed = PathBuf::from(chat.cwd.clone().expect("a folder"));
    assert!(landed.starts_with(root.join("worktrees-b")), "{landed:?}");
    assert_eq!(git(&landed, &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        std::fs::read_to_string(landed.join("notes.md")).unwrap(),
        "half done\n"
    );
    assert_eq!(git(&here, &["status", "--porcelain", "--branch"]), before);
    assert_eq!(git(&there, &["worktree", "list"]).lines().count(), 1);

    a.core.shutdown().await;
    b.core.shutdown().await;
}

fn open_question(core: &EngineCore, chat: &str) -> Option<(String, Vec<String>)> {
    core.doc_host
        .open(chat)
        .ok()?
        .doc()
        .read_entries()
        .ok()?
        .into_iter()
        .flat_map(|entry| entry.parts)
        .find_map(|part| match part {
            zeron_doc::MessagePart::Input {
                request_id,
                questions,
                resolved: false,
                ..
            } => Some((request_id, questions[0].options.clone())),
            _ => None,
        })
}

async fn ask_in_a_turn(
    a: &Engine,
    here: &Path,
    message: &str,
    turns: usize,
) -> tokio::sync::oneshot::Sender<()> {
    let (release, gate) = tokio::sync::oneshot::channel();
    *a.gate.lock().unwrap() = Some(gate);
    a.core
        .doc_host
        .queue_command("chat-src", run(message, "carry on", here.to_str().unwrap()))
        .expect("queue run");
    wait_for(
        || a.secrets.lock().unwrap().len() == turns && a.core.sessions.turn_in_flight("chat-src"),
        "the asking turn",
    )
    .await;
    let secret = a.secrets.lock().unwrap().last().cloned().unwrap();
    let client = zeron_rpc::memory_client(a.core.rpc_service());
    let asked = tokio::spawn(async move {
        client
                .call(
                    methods::REQUEST_MOVE_CHAT,
                    json!({ "chatId": "chat-src", "runSecret": secret, "continuation": "finish the parser" }),
                )
                .await
    });
    wait_for(
        || open_question(&a.core, "chat-src").is_some(),
        "the move card",
    )
    .await;
    let (request_id, options) = open_question(&a.core, "chat-src").unwrap();
    assert_eq!(options.len(), 2, "{options:?}");
    assert_eq!(options[1], zeron_proto::handoff::MOVE_STAY);
    a.core
        .doc_host
        .queue_command(
            "chat-src",
            SessionCommandPayload::RespondInput {
                request_id,
                answers: vec![zeron_proto::UserInputAnswer {
                    question_id: "device".into(),
                    labels: vec![options[0].clone()],
                    note: None,
                }],
            },
        )
        .expect("answer");
    let reply = asked.await.unwrap().expect("the ask answers");
    assert_eq!(reply["accepted"], true, "{reply}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    release
}

fn move_state(core: &EngineCore, chat: &str) -> Option<zeron_proto::ChatMoveState> {
    core.workspace
        .chat(chat)
        .ok()
        .flatten()
        .and_then(|chat| chat.moved)
        .map(|moved| moved.state)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_asks_and_the_move_waits_for_its_turn_and_a_stop_or_a_newer_message_keeps_the_chat()
 {
    let devices = two_devices_with_one_turn().await;
    let (a, b, here) = (&devices.a, &devices.b, &devices.here);
    std::fs::write(here.join("notes.md"), "half done\n").unwrap();
    let moved = || -> Vec<Chat> {
        b.core
            .workspace
            .read_chats()
            .unwrap_or_default()
            .into_iter()
            .filter(|chat| chat.device_id == "dev-b")
            .collect()
    };

    let release = ask_in_a_turn(a, here, "msg-2", 2).await;
    assert_eq!(
        move_state(&a.core, "chat-src"),
        Some(zeron_proto::ChatMoveState::Pending)
    );
    a.core
        .doc_host
        .queue_message("chat-src", "one more thing", Vec::new())
        .expect("a message under the asking turn");
    let _ = release.send(());
    wait_for(
        || {
            texts(&a.core, "chat-src", MessageRole::System)
                .iter()
                .any(|note| note.contains("a newer message reached this chat"))
        },
        "the outrun move's note",
    )
    .await;
    assert_eq!(move_state(&a.core, "chat-src"), None);
    wait_for(
        || {
            a.secrets.lock().unwrap().len() == 3
                && !a.core.sessions.turn_in_flight("chat-src")
                && a.core
                    .doc_host
                    .open("chat-src")
                    .unwrap()
                    .doc()
                    .read_queue()
                    .unwrap()
                    .is_empty()
        },
        "the queued message's own turn",
    )
    .await;
    assert!(
        moved().is_empty(),
        "a message under the asking turn keeps the chat"
    );

    let _held = ask_in_a_turn(a, here, "msg-3", 4).await;
    a.core
        .doc_host
        .queue_command(
            "chat-src",
            SessionCommandPayload::Interrupt { teardown: false },
        )
        .expect("stop");
    wait_for(
        || {
            texts(&a.core, "chat-src", MessageRole::System)
                .iter()
                .any(|note| note.contains(zeron_proto::handoff::MOVE_STOPPED))
        },
        "the stopped move's note",
    )
    .await;
    wait_for(
        || !a.core.sessions.turn_in_flight("chat-src"),
        "the stopped turn to end",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(moved().is_empty(), "a stopped turn moves nothing");
    assert_eq!(move_state(&a.core, "chat-src"), None);

    let release = ask_in_a_turn(a, here, "msg-4", 5).await;
    assert!(moved().is_empty(), "nothing moves under the asking turn");
    let _ = release.send(());
    wait_for(
        || !b.runs.lock().unwrap().is_empty(),
        "the continuation on b",
    )
    .await;
    let (_, prompt) = b.runs.lock().unwrap()[0].clone();
    assert!(prompt.contains("finish the parser"), "{prompt}");
    assert!(prompt.contains("rewrite the parser"), "{prompt}");
    let landed = moved();
    assert_eq!(landed.len(), 1);
    let continuation = b
        .core
        .doc_host
        .open(&landed[0].id)
        .unwrap()
        .doc()
        .read_entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.role == MessageRole::User)
        .expect("the continuation entry");
    assert_eq!(
        continuation.from_chat_id.as_deref(),
        Some(landed[0].id.as_str()),
        "the agent's words, not the person's"
    );
    wait_for(
        || move_state(&a.core, "chat-src") == Some(zeron_proto::ChatMoveState::Moved),
        "the source to read as moved",
    )
    .await;

    a.core
        .doc_host
        .queue_command("chat-src", run("msg-5", "one more", here.to_str().unwrap()))
        .expect("queue run");
    a.core
        .doc_host
        .queue_message("chat-src", "and another", Vec::new())
        .expect("queue message");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        a.secrets.lock().unwrap().len(),
        5,
        "a moved chat takes no turn"
    );
    assert!(
        a.core
            .sessions
            .compact("chat-src", None)
            .await
            .is_err_and(|err| err.to_string().contains("Continue it there")),
        "a moved chat takes no compaction"
    );
    let chats = a.core.workspace.read_chats().unwrap();
    assert!(
        zeron_proto::handoff::moved_copies(chats.iter().map(zeron_proto::handoff::move_row))
            .contains("chat-src")
    );
    let again = a
        .client
        .call(
            methods::MOVE_CHAT,
            json!({ "sourceChatId": "chat-src", "chatId": "chat-again", "toDeviceId": "dev-b" }),
        )
        .await
        .expect_err("a moved chat does not move again");
    assert!(again.to_string().contains("Continue it there"), "{again}");

    devices.a.core.shutdown().await;
    devices.b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_move_waiting_for_its_turn_survives_an_engine_restart() {
    let Devices {
        a,
        b,
        root,
        here,
        rooms,
        _registry,
        _tmp,
        ..
    } = two_devices_with_one_turn().await;
    let _held = ask_in_a_turn(&a, &here, "msg-2", 2).await;
    a.core.shutdown().await;
    drop(a);
    assert!(b.runs.lock().unwrap().is_empty());

    let a = engine(&root.join("data-a"), "dev-a", &rooms, &_registry.url());
    wait_for(
        || !b.runs.lock().unwrap().is_empty(),
        "the continuation on b",
    )
    .await;
    let (_, prompt) = b.runs.lock().unwrap()[0].clone();
    assert!(prompt.contains("finish the parser"), "{prompt}");
    wait_for(
        || move_state(&a.core, "chat-src") == Some(zeron_proto::ChatMoveState::Moved),
        "the source to read as moved",
    )
    .await;

    a.core.shutdown().await;
    b.core.shutdown().await;
}
