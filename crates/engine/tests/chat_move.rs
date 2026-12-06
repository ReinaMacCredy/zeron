//! A chat continues on another device: two engines over in-memory device
//! rooms and a shared registry, each with its own clone of one repository.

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

struct Recorder {
    runs: Runs,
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
        _controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.runs
            .lock()
            .unwrap()
            .push((request.cwd.clone(), request.prompt.clone()));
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
            Ok(AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: Some("sess-move".into()),
            }),
        ];
        Ok(futures::stream::iter(events).boxed())
    }
}

struct Engine {
    core: EngineCore,
    client: RpcClient,
    runs: Runs,
    _host: zeron_rpc::HostRelay,
}

fn engine(dir: &Path, device: &str, rooms: &str, registry_url: &str) -> Engine {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("device-id"), device).unwrap();
    let runs: Runs = Arc::default();
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(Recorder { runs: runs.clone() }));
    let core = EngineCore::assemble(dir, Arc::new(registry), HarnessId::Mock, None)
        .expect("engine assembles");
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

fn run(prompt: &str, cwd: &str) -> SessionCommandPayload {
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
        },
        message_id: "msg-1".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_continues_on_another_device_with_its_branch_and_uncommitted_changes() {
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
            run("rewrite the parser", here.to_str().unwrap()),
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
