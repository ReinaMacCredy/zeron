#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::json;

use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SteeringMode,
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

struct AsAgent(Arc<dyn zeron_rpc::RpcService>);

#[async_trait]
impl zeron_rpc::RpcService for AsAgent {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<zeron_rpc::RpcReply, zeron_rpc::RpcError> {
        let agent = zeron_rpc::Caller::Agent { chat: Some("parent".into()) };
        zeron_rpc::with_caller(agent, self.0.handle(method, params)).await
    }
}

struct Engine {
    core: EngineCore,
    client: RpcClient,
    runs: Runs,
    secrets: Arc<Mutex<Vec<String>>>,
    gate: Gate,
    rooms: String,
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
        rooms: rooms.to_owned(),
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

struct Devices {
    a: Engine,
    b: Engine,
    here: PathBuf,
    _registry: zeron_sync::registry::mock_server::MockRegistryServer,
    _tmp: tempfile::TempDir,
}

async fn a_project_only_one_device_has() -> Devices {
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
    let here = root.join("here");
    std::fs::create_dir_all(&here).unwrap();
    git(&here, &["init", "-q", "-b", "main"]);
    std::fs::write(here.join(".gitignore"), "build/\n").unwrap();
    std::fs::write(here.join("parser.rs"), "fn parse() {}\n").unwrap();
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-q", "-m", "base"]);
    a.core
        .workspace
        .create_space("space-a", "dev-a", here.to_str().unwrap(), None, true)
        .unwrap();
    let sees = |core: &EngineCore, device: &str| {
        core.workspace
            .read_devices()
            .unwrap_or_default()
            .iter()
            .any(|d| d.id == device && d.supports(zeron_proto::capabilities::DEVICE_WORK_V1))
    };
    wait_for(
        || sees(&a.core, "dev-b") && sees(&b.core, "dev-a"),
        "both devices to see each other",
    )
    .await;
    Devices {
        a,
        b,
        here,
        _registry: registry,
        _tmp: tmp,
    }
}

fn dirty_feature(here: &Path) -> String {
    git(here, &["switch", "-q", "-c", "feature"]);
    std::fs::write(here.join("lexer.rs"), "fn lex() {}\n").unwrap();
    git(here, &["add", "lexer.rs"]);
    git(here, &["commit", "-q", "-m", "unpushed lexer"]);
    std::fs::write(here.join("parser.rs"), "fn parse() { todo!() }\n").unwrap();
    std::fs::write(here.join("notes.md"), "half done\n").unwrap();
    git(here, &["rev-parse", "HEAD"])
}

fn run_command(chat: &str, prompt: &str, cwd: &str) -> serde_json::Value {
    json!({
        "chatId": chat,
        "command": {
            "kind": "run",
            "messageId": format!("m-{chat}"),
            "request": {
                "prompt": prompt, "harness": "mock", "cwd": cwd,
                "sandbox": "workspace-write", "access": "full-access",
            },
        },
    })
}

async fn a_parent_in_a_turn(
    a: &Engine,
    here: &Path,
) -> (zeron_mcp::ThreadTools, tokio::sync::oneshot::Sender<()>) {
    let (release, held) = tokio::sync::oneshot::channel();
    *a.gate.lock().unwrap() = Some(held);
    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "parent", "deviceId": "dev-a", "spaceId": "space-a", "cwd": here,
                "config": { "harness": "mock", "sandbox": "workspace-write", "access": "full-access" } }),
        )
        .await
        .expect("the parent chat");
    a.client
        .call(
            methods::QUEUE_COMMAND,
            run_command("parent", "hold", here.to_str().unwrap()),
        )
        .await
        .expect("the parent's turn");
    wait_for(|| a.runs.lock().unwrap().len() == 1, "the parent to work").await;
    let tools =
        zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(a.core.rpc_service()), "parent")
            .with_delegation(zeron_mcp::Delegation::Parent);
    (tools, release)
}

fn back_branches(here: &Path) -> Vec<String> {
    git(
        here,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/zeron",
        ],
    )
    .lines()
    .map(str::to_string)
    .collect()
}

fn state(cwd: &Path) -> (String, String) {
    (
        git(cwd, &["rev-parse", "HEAD"]),
        git(
            cwd,
            &["status", "--porcelain", "--branch", "--untracked-files=all"],
        ),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_job_goes_to_a_device_that_never_had_the_project_and_its_result_comes_back_as_a_branch() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    let tip = dirty_feature(&here);
    let before = state(&here);

    let sent = a
        .client
        .call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "job", "cwd": here, "forChatId": "child-1" }),
        )
        .await
        .expect("send");
    assert_eq!(state(&here), before, "sending changes nothing here");
    assert_eq!(sent["key"], "child-1");
    let listed = a
        .client
        .call(methods::SENT_WORK, json!({}))
        .await
        .expect("what a sent");
    assert_eq!(
        listed["sent"],
        json!([{ "key": "child-1", "deviceId": "dev-b", "device": sent["device"], "branch": "feature", "back": null }])
    );
    let landed = PathBuf::from(sent["path"].as_str().expect("a folder"));
    let projects = b.core.repos.data_dir().join("projects");
    assert!(
        landed.starts_with(&projects),
        "{landed:?} under {projects:?}"
    );
    let space = sent["spaceId"].as_str().unwrap().to_string();
    wait_for(
        || {
            a.core
                .workspace
                .space(&space)
                .ok()
                .flatten()
                .is_some_and(|s| s.device_id == "dev-b")
        },
        "the cloned project to show on a",
    )
    .await;
    assert_eq!(git(&landed, &["rev-parse", "HEAD"]), tip);
    assert_eq!(
        git(&landed, &["symbolic-ref", "--short", "HEAD"]),
        "feature"
    );
    assert_eq!(
        std::fs::read_to_string(landed.join("parser.rs")).unwrap(),
        "fn parse() { todo!() }\n"
    );
    assert_eq!(
        std::fs::read_to_string(landed.join("notes.md")).unwrap(),
        "half done\n"
    );

    std::fs::write(landed.join("result.rs"), "fn result() {}\n").unwrap();
    git(&landed, &["add", "result.rs"]);
    git(&landed, &["commit", "-q", "-m", "result on b"]);
    let result = git(&landed, &["rev-parse", "HEAD"]);
    std::fs::write(landed.join("notes.md"), "finished there\n").unwrap();

    let back = a
        .client
        .call(
            methods::FETCH_WORK,
            json!({ "key": "child-1", "release": true }),
        )
        .await
        .expect("fetch");
    let branch = back["branch"].as_str().expect("a branch").to_string();
    assert!(
        branch.starts_with("zeron/") && branch.ends_with("/feature"),
        "{branch}"
    );
    assert_eq!(back["base"], result);
    assert_eq!(
        state(&here),
        before,
        "work coming back changes nothing here"
    );
    assert_eq!(git(&here, &["for-each-ref", "refs/zeron"]), "");
    assert_eq!(
        git(&here, &["show", &format!("{branch}:notes.md")]),
        "finished there"
    );
    assert_eq!(
        git(&here, &["show", &format!("{branch}:result.rs")]),
        "fn result() {}"
    );
    assert_eq!(git(&here, &["rev-parse", &format!("{branch}~1")]), result);

    assert_eq!(
        git(&landed, &["status", "--porcelain"]),
        "",
        "the borrowed checkout is given back clean"
    );
    assert_eq!(git(&landed, &["rev-parse", "feature"]), result);
    let listed = a
        .client
        .call(methods::SENT_WORK, json!({}))
        .await
        .expect("what a sent");
    assert_eq!(listed["sent"], json!([]), "given back");

    let unchanged = a
        .client
        .call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "check" }),
        )
        .await
        .expect("check");
    assert!(unchanged["device"].is_string());

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kept_folder_follows_the_senders_checkout_and_runs_commands_there() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    dirty_feature(&here);
    let send = || {
        a.client.call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "keep", "cwd": here }),
        )
    };
    let first = send().await.expect("first sync");
    let kept = PathBuf::from(first["path"].as_str().unwrap());
    assert!(
        kept.starts_with(b.core.repos.data_dir().join("work")),
        "{kept:?}"
    );
    std::fs::create_dir_all(kept.join("build")).unwrap();
    std::fs::write(kept.join("build/out.o"), "object\n").unwrap();

    std::fs::write(here.join("notes.md"), "second draft\n").unwrap();
    let second = send().await.expect("second sync");
    assert_eq!(second["path"], first["path"], "the same folder every time");
    assert_eq!(
        std::fs::read_to_string(kept.join("build/out.o")).unwrap(),
        "object\n"
    );

    let ran = a
        .client
        .call(
            methods::RUN_COMMAND,
            json!({ "command": "cat notes.md", "cwd": kept, "targetDeviceId": "dev-b" }),
        )
        .await
        .expect("command on b");
    assert_eq!(ran["exitCode"], 0);
    assert_eq!(ran["output"].as_str().unwrap().trim(), "second draft");

    let key = second["key"].as_str().expect("a key").to_string();
    let same = a
        .client
        .call(methods::FETCH_WORK, json!({ "key": key }))
        .await
        .expect("nothing to fetch");
    assert_eq!(same["unchanged"], true);

    std::fs::write(kept.join("generated.rs"), "// made by the command\n").unwrap();
    let before = state(&here);
    let back = a
        .client
        .call(methods::FETCH_WORK, json!({ "key": key }))
        .await
        .expect("fetch");
    let branch = back["branch"].as_str().unwrap().to_string();
    assert_eq!(
        git(&here, &["show", &format!("{branch}:generated.rs")]),
        "// made by the command"
    );
    assert_eq!(state(&here), before);

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_left_on_another_device_wakes_its_chat_once_even_past_a_restart() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    let (tools, parent_ends) = a_parent_in_a_turn(&a, &here).await;
    let as_agent = zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(Arc::new(AsAgent(a.core.rpc_service()))), "parent");
    let leave = |command: &str| json!({ "device": "dev-b", "command": command, "background": true, "wake": true });
    let started = as_agent
        .call("run_on_device", &leave("sleep 3; echo built"))
        .await
        .expect("a command on b");
    assert!(started["note"].as_str().unwrap().contains("wakes this chat"), "{started}");
    parent_ends.send(()).unwrap();
    let waits_on = |core: &EngineCore| -> Vec<String> {
        let waiting = core.sessions.session_status("parent").and_then(|row| row.waiting);
        waiting.into_iter().flat_map(|waiting| waiting.on).map(|on| on.label).collect()
    };
    wait_for(|| !waits_on(&a.core).is_empty(), "the chat to wait on the command").await;
    assert!(waits_on(&a.core)[0].starts_with("sleep 3; echo built on "), "{:?}", waits_on(&a.core));
    wait_for(|| a.runs.lock().unwrap().len() == 2, "the command's end to wake the chat").await;
    let wake = a.runs.lock().unwrap()[1].1.clone();
    assert!(zeron_proto::delegation::wake_notice(&wake).is_some(), "{wake}");
    assert!(wake.contains("status=\"exit code 0\"") && wake.contains("\nbuilt\n</result>"), "{wake}");
    wait_for(
        || a.core.sessions.session_status("parent").is_some_and(|row| row.waiting.is_none() && row.last_completed_turn.is_some()),
        "the woken turn to end the wait",
    )
    .await;

    // No agent's call: the command has no row on the chat, as after a lost connection.
    tools
        .call("run_on_device", &leave("sleep 6; echo again"))
        .await
        .expect("a second command on b");
    wait_for(|| !waits_on(&a.core).is_empty(), "the chat to wait again").await;
    let (data, rooms) = (a.core.repos.data_dir().to_owned(), a.rooms.clone());
    assert_eq!(a.runs.lock().unwrap().len(), 2, "one end wakes once");
    a.core.shutdown().await;
    drop((tools, as_agent, a));
    let a = engine(&data, "dev-a", &rooms, &_registry.url());
    wait_for(|| a.runs.lock().unwrap().len() == 1, "the restarted engine to wake the chat").await;
    let wake = a.runs.lock().unwrap()[0].1.clone();
    assert!(wake.contains("\nagain\n</result>"), "{wake}");

    let tools = zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(a.core.rpc_service()), "parent");
    wait_for(
        || a.core.workspace.read_devices().unwrap_or_default().iter().any(|d| d.id == "dev-b"),
        "a to see b again",
    )
    .await;
    tools
        .call("run_on_device", &leave("sleep 30"))
        .await
        .expect("a command that b's restart ends");
    wait_for(|| !waits_on(&a.core).is_empty(), "the chat to wait a third time").await;
    let there = b.core.repos.data_dir().to_owned();
    a.core.shutdown().await;
    b.core.shutdown().await;
    drop((tools, a, b));
    let b = engine(&there, "dev-b", &rooms, &_registry.url());
    let a = engine(&data, "dev-a", &rooms, &_registry.url());
    wait_for(|| a.runs.lock().unwrap().len() == 1, "a wake for a command b no longer knows").await;
    let wake = a.runs.lock().unwrap()[0].1.clone();
    assert!(wake.contains("status=\"lost: Zeron restarted"), "{wake}");

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_says_what_it_has_and_forgets_a_project_it_cloned() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    let sent = a
        .client
        .call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "none", "cwd": here }),
        )
        .await
        .expect("send");
    let cloned = PathBuf::from(sent["path"].as_str().unwrap());
    let space = sent["spaceId"].as_str().unwrap().to_string();
    let own = a
        .client
        .call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "check", "cwd": here }),
        )
        .await
        .expect("check");
    assert_eq!(
        (&own["spaceId"], &own["path"]),
        (&sent["spaceId"], &sent["path"]),
        "a check with a folder names that device's own copy, and sends nothing"
    );

    let profile = a
        .client
        .call(
            methods::DEVICE_PROFILE,
            json!({ "targetDeviceId": "dev-b" }),
        )
        .await
        .expect("profile of b, asked from a");
    assert_eq!(profile["deviceId"], "dev-b");
    assert_eq!(profile["os"], std::env::consts::OS);
    assert_eq!(profile["acceptsWork"], true);
    let tools = profile["toolchains"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "git" && tool["version"].is_string()),
        "{tools:?}"
    );
    let projects = profile["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1, "{projects:?}");
    assert_eq!(projects[0]["spaceId"], space.as_str());
    assert_eq!(projects[0]["kept"], true);
    assert!(projects[0]["bytes"].as_u64().is_some_and(|bytes| bytes > 0));
    let mine = a
        .client
        .call(methods::DEVICE_PROFILE, json!({}))
        .await
        .unwrap();
    assert_eq!(
        mine["projects"][0]["kept"], false,
        "a folder the person made is not Zeron's"
    );

    assert!(zeron_rpc::peer_refused(
        methods::FORGET_PROJECT,
        &json!({ "spaceId": space })
    ));
    let kept_by_person = a
        .client
        .call(methods::FORGET_PROJECT, json!({ "spaceId": "space-a" }))
        .await
        .expect("forget a project the person made");
    assert_eq!(kept_by_person["removedFolder"], false);
    assert!(here.join("parser.rs").exists(), "their folder stays");
    let forgotten = b
        .client
        .call(methods::FORGET_PROJECT, json!({ "spaceId": space }))
        .await
        .expect("forget the clone");
    assert_eq!(forgotten["removedFolder"], true);
    assert!(!cloned.exists());
    assert!(b.core.workspace.space(&space).unwrap().is_none());

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_stopped_accepting_work_refuses_every_door() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    b.client
        .call(methods::SET_ACCEPT_WORK, json!({ "accept": false }))
        .await
        .expect("switch off on its own device");
    let off = |core: &EngineCore| {
        core.workspace
            .read_devices()
            .unwrap_or_default()
            .iter()
            .any(|d| d.id == "dev-b" && d.supports(zeron_proto::capabilities::DEVICE_WORK_OFF_V1))
    };
    wait_for(|| off(&a.core), "a to see the switch").await;

    let refused = |err: zeron_rpc::RpcError| {
        let text = err.to_string();
        assert!(
            text.contains("isn't accepting work from other devices"),
            "{text}"
        );
    };
    refused(
        a.client
            .call(
                methods::SEND_WORK,
                json!({ "toDeviceId": "dev-b", "land": "job", "cwd": here }),
            )
            .await
            .unwrap_err(),
    );
    refused(
        a.client
            .call(
                methods::RUN_COMMAND,
                json!({ "command": "echo hi", "targetDeviceId": "dev-b" }),
            )
            .await
            .unwrap_err(),
    );
    assert!(
        !b.core.repos.data_dir().join("projects").exists(),
        "nothing was cloned"
    );
    let targets = a
        .client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "chat-src", "deviceId": "dev-a", "spaceId": "space-a" }),
        )
        .await
        .and(a.client.call(methods::MOVE_CHAT_TARGETS, json!({ "chatId": "chat-src" })).await)
        .expect("targets");
    assert!(
        targets["targets"][0]["spaceId"].is_null() && targets["targets"][0]["clones"].is_null()
    );
    assert!(
        targets["targets"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("isn't accepting work"),
        "{targets}"
    );

    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "far", "deviceId": "dev-b", "createdByChatId": "chat-src",
                "config": { "harness": "mock", "sandbox": "workspace-write", "access": "supervised" } }),
        )
        .await
        .expect("a row for a chat on b");
    a.client
        .call(methods::QUEUE_COMMAND, run_command("far", "run there", "~"))
        .await
        .expect("the run is written");
    let relayed = |nth: usize| {
        let entry = a
            .core
            .doc_host
            .open("far")
            .unwrap()
            .doc()
            .read_commands()
            .unwrap()[nth]
            .clone();
        b.client.call(
            methods::RELAY_COMMAND,
            json!({ "chatId": "far", "entry": entry }),
        )
    };
    relayed(0)
        .await
        .expect("b takes the command and refuses to run it");
    assert!(b.runs.lock().unwrap().is_empty(), "nothing ran on b");

    assert!(
        zeron_rpc::peer_refused(methods::SET_ACCEPT_WORK, &json!({ "accept": true })),
        "only the device's own window turns it back on"
    );
    b.client
        .call(methods::SET_ACCEPT_WORK, json!({ "accept": true }))
        .await
        .expect("switch on");
    wait_for(|| !off(&a.core), "a to see it back on").await;
    a.client
        .call(
            methods::QUEUE_COMMAND,
            run_command("far", "run there now", "~"),
        )
        .await
        .expect("a second run");
    relayed(1).await.expect("b takes it");
    wait_for(
        || b.runs.lock().unwrap().len() == 1,
        "the run once b accepts work",
    )
    .await;
    assert_eq!(b.runs.lock().unwrap()[0].1, "run there now");
    let sent = a
        .client
        .call(
            methods::SEND_WORK,
            json!({ "toDeviceId": "dev-b", "land": "none", "cwd": here }),
        )
        .await
        .expect("send once it accepts again");
    let cloned = PathBuf::from(sent["path"].as_str().unwrap());
    assert_eq!(
        git(&cloned, &["rev-parse", "HEAD"]),
        git(&here, &["rev-parse", "HEAD"])
    );

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agents_child_on_another_device_works_on_its_code_and_the_wake_names_the_branch() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    dirty_feature(&here);
    let before = state(&here);
    let (tools, parent_ends) = a_parent_in_a_turn(&a, &here).await;
    // No chat room in this rig: the child's reply never reaches a, so its wait for one is cut short.
    a.core
        .sessions
        .delegations()
        .set_timing(zeron_engine::delegation::Timing {
            reply_remote: Duration::from_millis(300),
            ..Default::default()
        });
    let (child_ends, held) = tokio::sync::oneshot::channel();
    *b.gate.lock().unwrap() = Some(held);

    let started = tools
        .call(
            "create_chat",
            &json!({ "prompt": "build it there", "device": "dev-b", "harness": "mock" }),
        )
        .await
        .expect("a child on b");
    assert_eq!(state(&here), before, "sending changes nothing here");
    let child = started["chatId"].as_str().unwrap().to_string();
    let landed = PathBuf::from(started["cwd"].as_str().expect("the folder it landed in"));
    assert!(
        landed.starts_with(b.core.repos.data_dir().join("projects")),
        "{landed:?}"
    );
    let row = a.core.workspace.chat(&child).unwrap().unwrap();
    assert_eq!(
        (row.device_id.as_str(), row.cwd.as_deref()),
        ("dev-b", landed.to_str())
    );
    // A delegated task on b, with its record, like a child on this device.
    assert_eq!(row.delegated_by(), Some("parent"));
    assert_eq!(row.child_kind, Some(zeron_proto::ChildKind::Subagent));
    wait_for(
        || b.runs.lock().unwrap().len() == 1,
        "the child to run on b",
    )
    .await;
    let listed = tools.call("list_threads", &json!({ "parentId": "self" })).await.unwrap();
    assert_eq!(listed["threads"][0]["delegatedByChatId"], "parent", "{listed}");
    let child_tools = zeron_mcp::ThreadTools::new(zeron_rpc::memory_client(b.core.rpc_service()), &child)
        .with_delegation(zeron_mcp::Delegation::Child);
    let reported = child_tools
        .call("report_progress", &json!({ "note": "half the parser builds" }))
        .await
        .expect("the child on b reports");
    assert!(reported.to_string().contains("Kept"), "{reported}");
    wait_for(
        || {
            a.core.workspace.chat(&child).ok().flatten().and_then(|c| c.delegation).and_then(|d| d.progress).is_some()
        },
        "its report to reach a",
    )
    .await;
    assert_eq!(b.runs.lock().unwrap()[0].0, landed.to_string_lossy());
    assert_eq!(
        std::fs::read_to_string(landed.join("notes.md")).unwrap(),
        "half done\n",
        "uncommitted work travelled"
    );

    std::fs::write(landed.join("made.rs"), "fn made() {}\n").unwrap();
    child_ends.send(()).unwrap();
    parent_ends.send(()).unwrap();
    wait_for(
        || a.runs.lock().unwrap().len() == 2,
        "the wake to start the parent",
    )
    .await;
    let wake = a.runs.lock().unwrap()[1].1.clone();
    let branches = back_branches(&here);
    assert_eq!(branches.len(), 1, "{branches:?}");
    let branch = branches[0].clone();
    assert!(branch.ends_with("/feature"), "{branch}");
    assert!(
        wake.contains(&format!("work back as branch `{branch}`")),
        "{wake}"
    );
    assert_eq!(
        git(&here, &["show", &format!("{branch}:made.rs")]),
        "fn made() {}"
    );
    assert_eq!(
        state(&here),
        before,
        "work coming back changes nothing here"
    );
    wait_for(
        || {
            a.core.workspace.chat(&child).ok().flatten().and_then(|c| c.delegation).is_some_and(|d| {
                d.status == zeron_proto::DelegationStatus::Completed
            })
        },
        "b to settle the child's record",
    )
    .await;
    let status = tools.call("task_status", &json!({})).await.unwrap();
    let work = &status["tasks"][0]["work"];
    assert_eq!(work["branch"], branch, "{status}");
    assert!(status["tasks"][0]["workState"].is_string(), "{status}");
    assert_eq!(
        git(
            &here,
            &[
                "diff",
                "--name-only",
                work["base"].as_str().unwrap(),
                work["commit"].as_str().unwrap()
            ]
        ),
        "made.rs",
        "from its base the work is only what the child changed"
    );

    let again = tools
        .call("fetch_work", &json!({ "threadId": child }))
        .await
        .expect("a second fetch");
    assert_eq!(again["branch"], branch);
    std::fs::write(landed.join("made.rs"), "fn made() { more() }\n").unwrap();
    let later = tools
        .call("fetch_work", &json!({ "threadId": child }))
        .await
        .expect("a later fetch");
    assert_eq!(later["branch"], branch);
    assert_eq!(
        back_branches(&here),
        [branch.clone()],
        "one branch for one chat"
    );
    assert_eq!(
        git(&here, &["show", &format!("{branch}:made.rs")]),
        "fn made() { more() }"
    );
    assert_eq!(state(&here), before);

    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "setChatArchived", "chatId": child, "archived": true }),
        )
        .await
        .expect("archive the child");
    let ledger = a.core.repos.data_dir().join("work.json");
    wait_for(
        || std::fs::read_to_string(&ledger).is_ok_and(|text| !text.contains(&child)),
        "the job to be given back once its chat is archived",
    )
    .await;
    assert_eq!(git(&landed, &["status", "--porcelain"]), "");

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_children_sent_at_once_land_in_two_folders() {
    let Devices {
        a,
        b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    dirty_feature(&here);
    let before = state(&here);
    let (tools, _parent_ends) = a_parent_in_a_turn(&a, &here).await;
    let request = |prompt: &str| json!({ "prompt": prompt, "device": "dev-b", "harness": "mock" });
    let started = tools
        .call(
            "create_chats",
            &json!({ "requests": [request("one"), request("two")] }),
        )
        .await
        .expect("two children");
    let folders: Vec<PathBuf> = started["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| {
            PathBuf::from(
                result["result"]["cwd"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{result}")),
            )
        })
        .collect();
    assert_ne!(folders[0], folders[1]);
    for folder in &folders {
        assert_eq!(
            std::fs::read_to_string(folder.join("notes.md")).unwrap(),
            "half done\n"
        );
    }
    assert_eq!(state(&here), before);
    wait_for(|| b.runs.lock().unwrap().len() == 2, "both children to run").await;

    a.core.shutdown().await;
    b.core.shutdown().await;
}

fn bot_folders(core: &EngineCore) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(core.repos.data_dir().join("bots"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bot_moves_to_another_device_with_its_memory_and_schedules() {
    let Devices {
        a,
        b,
        _registry,
        _tmp,
        ..
    } = a_project_only_one_device_has().await;
    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createBot", "botId": "keeper", "name": "Keeper", "memory": true, "schedules": true,
                "config": { "harness": "mock", "sandbox": "workspace-write", "access": "supervised" } }),
        )
        .await
        .expect("the Bot");
    let home = |core: &EngineCore| {
        core.workspace
            .bot("keeper")
            .and_then(|bot| bot.home_device_id)
    };
    assert_eq!(home(&a.core).as_deref(), Some("dev-a"));
    let note = |content: &str| json!({ "botId": "keeper", "action": "write", "path": "MEMORY.md", "content": content });
    let read = json!({ "botId": "keeper", "action": "read" });
    a.client
        .call(methods::BOT_MEMORY, note("- ship on Fridays"))
        .await
        .expect("a note");
    a.client
        .call(
            methods::BOT_SCHEDULE,
            json!({ "botId": "keeper", "action": "create", "prompt": "Sweep", "at": 1_000 }),
        )
        .await
        .expect("a schedule");
    wait_for(|| home(&b.core).is_some(), "b to know the Bot").await;
    let far = b
        .client
        .call(methods::BOT_MEMORY, read.clone())
        .await
        .expect("b reads the note where it is kept");
    assert_eq!(far["content"], "- ship on Fridays");
    assert!(
        bot_folders(&b.core).is_empty(),
        "{:?}",
        bot_folders(&b.core)
    );

    let moved = b
        .client
        .call(
            methods::MOVE_BOT,
            json!({ "botId": "keeper", "toDeviceId": "dev-b" }),
        )
        .await
        .expect("the move, asked of the device that is not its home");
    assert_eq!(moved["homeDeviceId"], "dev-b");
    assert_eq!(home(&b.core).as_deref(), Some("dev-b"));
    wait_for(
        || home(&a.core).as_deref() == Some("dev-b"),
        "a to see the new home",
    )
    .await;
    let bot = a.core.workspace.bot("keeper").unwrap();
    assert!(bot.lives_on("dev-b") && !bot.lives_on("dev-a"));
    assert_eq!(bot_folders(&b.core), ["keeper"]);
    let left = bot_folders(&a.core);
    assert!(
        left.len() == 1 && left[0].starts_with("keeper.moved-"),
        "{left:?}"
    );

    let near = a
        .client
        .call(methods::BOT_MEMORY, read.clone())
        .await
        .expect("a reads the note at its new home");
    assert_eq!(near["content"], "- ship on Fridays");
    a.client
        .call(methods::BOT_MEMORY, note("- ship on Mondays"))
        .await
        .expect("a writes the note at its new home");
    assert_eq!(
        std::fs::read_to_string(b.core.repos.data_dir().join("bots/keeper/memory/MEMORY.md"))
            .unwrap(),
        "- ship on Mondays"
    );
    assert_eq!(bot_folders(&a.core), left, "nothing was written on a");

    let awake = std::collections::HashSet::from(["keeper".to_string()]);
    let due = |core: &EngineCore| {
        zeron_engine::plugins::bots::take_due(core.repos.data_dir(), 2_000, &awake)
    };
    assert!(due(&a.core).is_empty(), "the old home fires nothing");
    assert_eq!(due(&b.core), [("keeper".to_string(), "Sweep".to_string())]);
    assert!(due(&b.core).is_empty(), "once");

    b.client
        .call(methods::SET_ACCEPT_WORK, json!({ "accept": false }))
        .await
        .expect("switch off on its own device");
    a.client
        .call(
            methods::MUTATE,
            json!({ "op": "createBot", "botId": "stayer", "name": "Stayer", "memory": true,
                "config": { "harness": "mock", "sandbox": "workspace-write", "access": "supervised" } }),
        )
        .await
        .expect("a second Bot");
    a.client
        .call(
            methods::BOT_MEMORY,
            json!({ "botId": "stayer", "action": "write", "path": "MEMORY.md", "content": "- stay" }),
        )
        .await
        .expect("its note");
    let refused = a
        .client
        .call(
            methods::MOVE_BOT,
            json!({ "botId": "stayer", "toDeviceId": "dev-b" }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("isn't accepting work from other devices"),
        "{refused}"
    );
    assert_eq!(
        a.core
            .workspace
            .bot("stayer")
            .and_then(|bot| bot.home_device_id)
            .as_deref(),
        Some("dev-a")
    );
    assert!(bot_folders(&a.core).contains(&"stayer".to_string()));
    assert_eq!(bot_folders(&b.core), ["keeper"]);

    a.core.shutdown().await;
    b.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_devices_thread_is_read_and_searched_through_its_host() {
    let Devices { a, b, _registry, _tmp, .. } = a_project_only_one_device_has().await;
    b.client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "far", "deviceId": "dev-b", "title": "Relay plan" }),
        )
        .await
        .expect("a chat on b");
    let entry = |id: &str, text: &str| zeron_doc::SessionMessageEntry {
        id: id.into(),
        role: zeron_doc::MessageRole::Assistant,
        parts: vec![zeron_doc::MessagePart::Text { id: format!("t-{id}"), text: text.into() }],
        created_at: 1,
        device_id: "dev-b".into(),
        status: None,
        continuation_of: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
        duration_ms: None,
    };
    let far = b.core.doc_host.open("far").unwrap();
    for n in 1..=5 {
        far.doc().push_message(&entry(&format!("m{n}"), &format!("quic step {n}"))).unwrap();
    }
    b.core
        .doc_host
        .open("far--sub--t1")
        .unwrap()
        .doc()
        .push_message(&entry("s1", "subagent notes"))
        .unwrap();
    wait_for(
        || a.core.workspace.chat("far").ok().flatten().is_some(),
        "a to see b's chat",
    )
    .await;

    let mut page = a
        .client
        .subscribe(
            methods::WATCH_DOC_MESSAGES,
            json!({ "chatId": "far", "targetDeviceId": "dev-b", "window": { "limit": 2 } }),
        )
        .await
        .expect("a window of b's transcript");
    let first = page.recv().await.expect("its first frame");
    drop(page);
    let ids: Vec<&str> = first["reset"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["m4", "m5"]);
    assert_eq!(first["window"]["start"], 3);

    let found = a
        .client
        .call(
            methods::SEARCH_THREADS,
            json!({ "chatIds": ["far"], "terms": ["quic step 4"], "limit": 1, "hits": 3, "targetDeviceId": "dev-b" }),
        )
        .await
        .expect("b searches its own chat");
    assert_eq!(found["threads"][0]["chatId"], "far");
    assert_eq!(found["threads"][0]["hits"][0]["entryId"], "m4");

    let sub = a
        .client
        .call(
            methods::READ_SUBAGENT_TRANSCRIPT,
            json!({ "chatId": "far", "subagent": "t1", "targetDeviceId": "dev-b" }),
        )
        .await
        .expect("b reads its subagent's transcript");
    assert_eq!(sub["entries"][0]["id"], "s1");
    // This device never had the subagent's transcript.
    assert!(a
        .client
        .call(methods::READ_SUBAGENT_TRANSCRIPT, json!({ "chatId": "far", "subagent": "t1" }))
        .await
        .is_err());

    // An edit's diff is kept only in its host's run journal.
    let journal = zeron_engine::RunJournal::open(
        _tmp.path()
            .canonicalize()
            .unwrap()
            .join("data-b/orgs/dev-org/dev-user/journals"),
    )
    .unwrap();
    let diff = zeron_proto::ToolDiff {
        path: "parser.rs".into(),
        old_text: None,
        new_text: "fn parse() { lex() }\n".into(),
        start_line: None,
        truncated: false,
        total_additions: None,
        total_deletions: None,
    };
    journal
        .append(
            "far",
            &AgentEvent::ToolResult {
                id: "t9".into(),
                is_error: false,
                output: None,
                diff: Some(diff),
                exit_code: None,
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
            },
        )
        .unwrap();
    journal.flush("far");
    let blob = a
        .client
        .call(
            methods::FETCH_TOOL_BLOB,
            json!({ "blobRef": "far/t9.diff", "targetDeviceId": "dev-b" }),
        )
        .await
        .expect("b reads the edit's diff from its journal");
    assert!(blob["text"].as_str().unwrap().contains("lex()"), "{blob}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_of_another_devices_thread_shows_here_from_its_own_copy_and_closes_there() {
    let Devices { a, b, here, _registry, _tmp } = a_project_only_one_device_has().await;
    let (_tools, release) = a_parent_in_a_turn(&a, &here).await;
    b.client
        .call(methods::MUTATE, json!({ "op": "createChat", "chatId": "far", "deviceId": "dev-b", "title": "Quota" }))
        .await
        .expect("a chat on b");
    let stored = _tmp.path().canonicalize().unwrap().join("data-b/orgs/dev-org/dev-user/uploads/html/far");
    std::fs::create_dir_all(&stored).unwrap();
    let html = "<p>round 1</p>".repeat(100_000);
    std::fs::write(stored.join("page.html"), &html).unwrap();
    let part = json!({
        "kind": "tool", "id": "t1", "resolved": true, "isError": false,
        "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": {} },
        "htmlRender": { "path": stored.join("page.html"), "title": "Round 1", "height": 400, "groups": ["A", "B"] },
    });
    b.core
        .doc_host
        .open("far")
        .unwrap()
        .doc()
        .push_message(&zeron_doc::SessionMessageEntry {
            id: "m1".into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![serde_json::from_value(part).unwrap()],
            created_at: 1,
            device_id: "dev-b".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
    wait_for(
        || a.core.workspace.chat("far").ok().flatten().is_some() && b.core.workspace.chat("parent").ok().flatten().is_some(),
        "each device to see the other's chat",
    )
    .await;

    let secret = a.secrets.lock().unwrap()[0].clone();
    let took = a
        .client
        .call(methods::PUBLISH_HTML_RENDER, json!({ "chatId": "parent", "runSecret": secret, "thread": "far" }))
        .await
        .expect("a shows b's page");
    let copy = took["htmlRender"]["path"].as_str().unwrap().to_owned();
    assert!(copy.contains("data-a"), "{copy}");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), html, "read whole, piece by piece");
    assert_eq!(took["htmlRender"]["from"]["entry"], "m1");
    release.send(()).ok();

    a.client
        .call(methods::MUTATE, json!({ "op": "createChat", "chatId": "asked", "deviceId": "dev-a", "title": "Asked here" }))
        .await
        .expect("another chat on a");
    wait_for(
        || a.core.workspace.chat("asked").ok().flatten().is_some() && b.core.workspace.chat("asked").ok().flatten().is_some(),
        "the other chat on both",
    )
    .await;
    b.client.call(methods::SHARE_PAGE, json!({ "chatId": "far", "to": "asked" })).await.expect("b shares it");
    b.client
        .call(methods::QUEUE_MESSAGE, json!({ "chatId": "far", "text": "Đã chọn trong \"Round 1\":\nA = A1 (Top)" }))
        .await
        .expect("the person answers on b");
    let pages = |engine: &Engine, chat: &str| -> Vec<zeron_proto::html_render::HtmlRenderRef> {
        let entries = engine.core.doc_host.open(chat).unwrap().doc().read_entries().unwrap();
        entries.iter().flat_map(|e| &e.parts).filter_map(|p| p.html_page().cloned()).collect()
    };
    let shown = || pages(&a, "asked").into_iter().next();
    wait_for(|| shown().is_some_and(|p| !p.from.unwrap().sent.is_empty()), "the page and its answer on a").await;
    let page = shown().unwrap();
    assert!(std::path::Path::new(&page.path).exists() && page.path.contains("data-a"));
    a.client
        .call(methods::CLOSE_PICK_PAGE, json!({ "chatId": "asked", "title": "Round 1" }))
        .await
        .expect("closed on a");
    wait_for(|| pages(&b, "far")[0].closed, "the close to reach b").await;
    a.core.shutdown().await;
    b.core.shutdown().await;
}

/// The PC as sender: a chat on b delegates to a through the stdio tool
/// server a Windows agent reaches Zeron by (`zeron mcp`, one JSON-RPC
/// request a line), and the work comes back to b.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_on_the_other_device_delegates_back_through_the_stdio_tool_server() {
    let Devices { a, b, _registry, _tmp, .. } = a_project_only_one_device_has().await;
    let there = _tmp.path().canonicalize().unwrap().join("there");
    std::fs::create_dir_all(&there).unwrap();
    git(&there, &["init", "-q", "-b", "main"]);
    std::fs::write(there.join("game.rs"), "fn play() {}\n").unwrap();
    git(&there, &["add", "-A"]);
    git(&there, &["commit", "-q", "-m", "base"]);
    b.core
        .workspace
        .create_space("space-b", "dev-b", there.to_str().unwrap(), None, true)
        .unwrap();
    let (release, held) = tokio::sync::oneshot::channel();
    *b.gate.lock().unwrap() = Some(held);
    b.client
        .call(
            methods::MUTATE,
            json!({ "op": "createChat", "chatId": "pc-parent", "deviceId": "dev-b", "spaceId": "space-b", "cwd": there,
                "config": { "harness": "mock", "sandbox": "workspace-write", "access": "full-access" } }),
        )
        .await
        .expect("the parent chat on b");
    b.client
        .call(methods::QUEUE_COMMAND, run_command("pc-parent", "hold", there.to_str().unwrap()))
        .await
        .expect("its turn");
    wait_for(|| b.runs.lock().unwrap().len() == 1, "the parent on b to work").await;
    b.core
        .sessions
        .delegations()
        .set_timing(zeron_engine::delegation::Timing {
            reply_remote: Duration::from_millis(300),
            ..Default::default()
        });
    let client = || zeron_rpc::memory_client(b.core.rpc_service());
    let tools = zeron_mcp::Tools::new(Arc::new(zeron_mcp::Zeron::with_client(
        client(),
        zeron_mcp::Origin::default(),
    )))
    .with_thread_tools(Arc::new(
        zeron_mcp::ThreadTools::new(client(), "pc-parent").with_delegation(zeron_mcp::Delegation::Parent),
    ));
    let (child_ends, child_held) = tokio::sync::oneshot::channel();
    *a.gate.lock().unwrap() = Some(child_held);
    let reply = zeron_mcp::handle_request(
        &tools,
        json!(7),
        "tools/call",
        json!({ "name": "create_chat", "arguments": { "prompt": "build it on the Mac", "device": "dev-a", "harness": "mock" } }),
    )
    .await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let started: serde_json::Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let child = started["chatId"].as_str().unwrap().to_string();
    let row = b.core.workspace.chat(&child).unwrap().unwrap();
    assert_eq!((row.device_id.as_str(), row.delegated_by()), ("dev-a", Some("pc-parent")));
    wait_for(|| a.runs.lock().unwrap().len() == 1, "the child to run on a").await;
    let landed = PathBuf::from(a.runs.lock().unwrap()[0].0.clone());
    assert_eq!(std::fs::read_to_string(landed.join("game.rs")).unwrap(), "fn play() {}\n");
    std::fs::write(landed.join("made.rs"), "fn made() {}\n").unwrap();
    child_ends.send(()).unwrap();
    release.send(()).unwrap();
    wait_for(|| b.runs.lock().unwrap().len() == 2, "the wake to start the parent on b").await;
    let wake = b.runs.lock().unwrap()[1].1.clone();
    let branches = back_branches(&there);
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert!(wake.contains(&format!("work back as branch `{}`", branches[0])), "{wake}");
    assert_eq!(git(&there, &["show", &format!("{}:made.rs", branches[0])]), "fn made() {}");
    a.core.shutdown().await;
    b.core.shutdown().await;
}

/// Device b behind its relay as the queue meets it: it says how much memory it has free, and whether a game covers its screen.
struct Playing {
    inner: Arc<dyn zeron_rpc::RpcService>,
    game: Arc<std::sync::atomic::AtomicBool>,
    memory: Arc<std::sync::atomic::AtomicU64>,
}

#[async_trait]
impl zeron_rpc::RpcService for Playing {
    async fn handle(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<zeron_rpc::RpcReply, zeron_rpc::RpcError> {
        let reply = self.inner.handle(method, params).await?;
        match reply {
            zeron_rpc::RpcReply::Value(mut stats) if method == methods::DEVICE_STATS => {
                let game = self.game.load(std::sync::atomic::Ordering::SeqCst);
                stats["fullScreen"] = json!(if game { "game" } else { "none" });
                stats["memory"]["availableBytes"] = json!(self.memory.load(std::sync::atomic::Ordering::SeqCst));
                Ok(zeron_rpc::RpcReply::Value(stats))
            }
            reply => Ok(reply),
        }
    }
}

fn runs_in(log: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn alive(pid: &str) -> bool {
    let probe = Command::new("kill").args(["-0", pid]).output().unwrap();
    probe.status.success()
}

/// A check goes to the device with the most free memory. Allowed on b alone, it runs
/// there on the batch's own tree, leaves b to a game, and no game, lost device or
/// restart makes it red or runs it twice at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_check_runs_on_another_device_and_waits_rather_than_fails() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let Devices {
        mut a,
        mut b,
        here,
        _registry,
        _tmp,
    } = a_project_only_one_device_has().await;
    let root = _tmp.path().canonicalize().unwrap();
    a.client
        .call(
            methods::SET_WORKTREE_SETTINGS,
            json!({ "useCustomDirectory": true, "customDirectory": root.join("worktrees-a") }),
        )
        .await
        .expect("worktree directory on a");
    let game = Arc::new(AtomicBool::new(false));
    let memory = Arc::new(AtomicU64::new(1 << 50));
    let host = |b: &Engine| {
        let config = zeron_rpc::HostRelayConfig::new(
            b.rooms.clone(),
            "dev-b",
            Arc::new(StaticToken("test-user".into())),
        );
        let service = Arc::new(Playing {
            inner: b.core.rpc_service(),
            game: game.clone(),
            memory: memory.clone(),
        });
        zeron_rpc::HostRelay::spawn(config, service, Arc::new(|_| true))
    };
    b._host = host(&b);

    // Each run writes its shell, a child of it, its tree and its folder; `hold` keeps it going.
    let (ran, hold, setups) = (root.join("ran"), root.join("hold"), root.join("setups"));
    let later = root.join("later");
    std::fs::write(
        here.join("check.sh"),
        format!(
            "sleep 600 & child=$!\necho \"$$ $child $(git rev-parse 'HEAD^{{tree}}') $ZERON_WORKTREE_PATH\" >> {}\necho testing\nwhile [ -e {} ]; do sleep 0.1; done\nkill $child\ntest ! -e {} || exit 75\n",
            ran.display(),
            hold.display(),
            later.display()
        ),
    )
    .unwrap();
    let file_checks = |extra: &str| {
        format!(r#"{{"checks":[{{"name":"Tests","command":"sh check.sh","heavy":true{extra}}}]}}"#)
    };
    std::fs::write(here.join("zeron.json"), file_checks("")).unwrap();
    git(&here, &["config", "user.name", "test"]);
    git(&here, &["config", "user.email", "test@test"]);
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-q", "-m", "checks"]);
    let branch = |name: &str| {
        git(&here, &["switch", "-q", "-c", name]);
        std::fs::write(here.join(format!("{name}.txt")), "new\n").unwrap();
        git(&here, &["add", "-A"]);
        git(&here, &["commit", "-q", "-m", name]);
        git(&here, &["switch", "-q", "main"]);
    };
    branch("one");
    a.client
        .call(
            methods::UPSERT_PROJECT_ACTION,
            json!({ "spaceId": "space-a", "action": { "name": "Setup", "icon": "configure", "runOnWorktreeCreate": true,
                "command": format!("echo \"$ZERON_WORKTREE_PATH\" >> {}", setups.display()) } }),
        )
        .await
        .expect("a setup action");

    let (_tools, parent_ends) = a_parent_in_a_turn(&a, &here).await;
    let secret = a.secrets.lock().unwrap()[0].clone();
    let pace = |a: &Engine| {
        a.core
            .doc_host
            .merge_queue()
            .unwrap()
            .set_pace(zeron_engine::merge_queue::Pace {
                look: Duration::from_millis(400),
                again: Duration::from_millis(200),
                lost: Duration::from_secs(3),
                nobody: Duration::from_secs(2),
            });
    };
    pace(&a);
    let queue = |rpc: Arc<dyn zeron_rpc::RpcService>, mut params: serde_json::Value| async move {
        params["chatId"] = json!("parent");
        match AsAgent(rpc).handle(methods::MERGE_QUEUE, params).await {
            Ok(zeron_rpc::RpcReply::Value(value)) => Ok(value),
            Ok(_) => panic!("a stream"),
            Err(error) => Err(error.to_string()),
        }
    };
    use zeron_rpc::RpcService as _;
    let act = |a: &Engine, params: serde_json::Value| queue(a.core.rpc_service(), params);
    act(&a, json!({ "action": "manage" })).await.unwrap();

    // The shared file may not name devices; the card adds them to its checks by name.
    std::fs::write(here.join("zeron.json"), file_checks(r#","devices":["dev-b"]"#)).unwrap();
    git(&here, &["commit", "-q", "-am", "devices in the file"]);
    let refused = act(&a, json!({ "action": "ask_checks", "runSecret": secret }))
        .await
        .unwrap_err();
    assert!(refused.contains("pass them in ask_checks"), "{refused}");
    git(&here, &["reset", "-q", "--hard", "HEAD~1"]);
    let page = |a: &Engine| {
        let rpc = a.core.rpc_service();
        async move {
            match rpc
                .handle(methods::GET_MERGE_QUEUE, json!({ "spaceId": "space-a" }))
                .await
            {
                Ok(zeron_rpc::RpcReply::Value(value)) => value,
                _ => panic!("no page"),
            }
        }
    };
    let allow = async |devices: serde_json::Value| {
        let asked = tokio::spawn(act(
            &a,
            json!({ "action": "ask_checks", "runSecret": secret, "checks": [{ "name": "Tests", "devices": devices }] }),
        ));
        let card = loop {
            let page = page(&a).await;
            if let Some(id) = page["asks"][0]["requestId"].as_str() {
                assert_eq!(page["asks"][0]["kind"]["checks"][0]["devices"], devices);
                assert!(page["devices"]["dev-b"]["name"].is_string(), "{page}");
                break id.to_owned();
            }
            assert!(!asked.is_finished(), "{:?}", asked.await);
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        let shown = || {
            let entries = a.core.doc_host.open("parent").unwrap().doc().read_entries().unwrap();
            format!("{entries:?}").contains(&card)
        };
        wait_for(shown, "the card to show in the chat").await;
        a.client
            .call(
                methods::ANSWER_MERGE_QUEUE,
                json!({ "spaceId": "space-a", "action": "allow_checks", "requestId": card }),
            )
            .await
            .expect("the person allows it");
        asked.await.unwrap().unwrap();
    };

    // The check's row on the Git page once it is as `is` says, with the run count at that moment.
    let row = |a: &Engine, is: &'static str| {
        let rpc = a.core.rpc_service();
        async move {
            let give_up = tokio::time::Instant::now() + Duration::from_secs(60);
            loop {
                let Ok(zeron_rpc::RpcReply::Value(page)) = rpc
                    .handle(methods::GET_MERGE_QUEUE, json!({ "spaceId": "space-a" }))
                    .await
                else {
                    panic!("no page")
                };
                let row = page["batch"]["checks"][0].clone();
                if row["is"] == is {
                    return row;
                }
                assert!(row["is"] != "failed", "never red: {row}");
                assert!(tokio::time::Instant::now() < give_up, "waited for {is}: {row}");
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        }
    };
    let woken = |a: &Engine, with: &str| {
        let runs = a.runs.lock().unwrap();
        runs.iter().filter(|(_, prompt)| prompt.contains(with)).count()
    };

    let check = async |a: &Engine| {
        let run = json!({ "action": "check", "names": ["Tests"] });
        while let Err(why) = act(a, run.clone()).await {
            assert!(why.contains("already running"), "{why}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    // Allowed on both, it goes where more memory is free: b first, then a.
    allow(json!(["dev-a", "dev-b"])).await;
    act(&a, json!({ "action": "submit", "branch": "one", "asked": "one", "visible": false }))
        .await
        .unwrap();
    let batch = act(&a, json!({ "action": "batch" })).await.unwrap();
    let worktree = PathBuf::from(batch["batch"]["worktree"].as_str().unwrap());
    let kept = b.core.repos.data_dir().join("work");
    let folder = |line: &str| PathBuf::from(line.split(' ').nth(3).unwrap());
    check(&a).await;
    row(&a, "passed").await;
    memory.store(1, Ordering::SeqCst);
    check(&a).await;
    wait_for(|| runs_in(&ran).len() == 2, "the second run").await;
    row(&a, "passed").await;
    let at: Vec<PathBuf> = runs_in(&ran).iter().map(|line| folder(line)).collect();
    assert!(at[0].starts_with(&kept) && at[1].starts_with(root.join("worktrees-a")), "{at:?}");
    let ready: Vec<PathBuf> = runs_in(&setups).iter().map(PathBuf::from).collect();
    assert_eq!(ready, at, "the setup ran once on each, though a's folder first only sent the code");
    allow(json!(["dev-b"])).await;
    parent_ends.send(()).unwrap();

    // A game covers b: the check waits, says for what, and the managing chat hears of it once.
    game.store(true, Ordering::SeqCst);
    check(&a).await;
    let waiting = row(&a, "waiting").await;
    assert_eq!(waiting["waiting"][0]["is"], "game", "{waiting}");
    let status = act(&a, json!({ "action": "status" })).await.unwrap();
    assert!(
        status["running"]["waiting"]
            .as_str()
            .is_some_and(|words| words.starts_with("Waiting for ") && words.ends_with(": a game is running")),
        "{status}"
    );
    assert_eq!(status["devices"][0]["fullScreen"], "game", "{status}");
    wait_for(|| woken(&a, "has found no device to run on") == 1, "the managing chat to hear of the wait").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(woken(&a, "has found no device to run on"), 1, "once");
    assert_eq!(runs_in(&ran).len(), 2, "nothing ran beside the game");

    // The game is over: it runs there, on the very tree of the batch, and the batch lands.
    game.store(false, Ordering::SeqCst);
    let passed = row(&a, "passed").await;
    assert!(passed["device"].is_string(), "{passed}");
    let runs = runs_in(&ran);
    assert_eq!(runs.len(), 3, "{runs:?}");
    let words: Vec<&str> = runs[2].split(' ').collect();
    assert_eq!(words[2], git(&worktree, &["rev-parse", "HEAD^{tree}"]));
    assert!(folder(&runs[2]).starts_with(&kept), "{} under {kept:?}", runs[2]);
    wait_for(|| woken(&a, "Tests: passed in") > 0, "the result to reach the managing chat").await;

    // A command that says "try again later" is not red either.
    std::fs::write(&later, "").unwrap();
    check(&a).await;
    let waiting = row(&a, "waiting").await;
    assert_eq!(waiting["waiting"][0]["is"], "failed", "{waiting}");
    assert!(waiting["waiting"][0]["detail"].as_str().unwrap().contains("exit 75"), "{waiting}");
    std::fs::remove_file(&later).unwrap();
    row(&a, "passed").await;
    let so_far = runs_in(&ran).len();
    act(&a, json!({ "action": "merge" })).await.unwrap();

    // A game that starts meanwhile ends the command and all it started.
    branch("two");
    std::fs::write(&hold, "").unwrap();
    act(&a, json!({ "action": "submit", "branch": "two", "asked": "two", "visible": false }))
        .await
        .unwrap();
    act(&a, json!({ "action": "batch" })).await.unwrap();
    act(&a, json!({ "action": "check" })).await.unwrap();
    let nth = |n: usize| {
        let ran = ran.clone();
        async move {
            wait_for(|| runs_in(&ran).len() == so_far + n, "the next run").await;
            let line = runs_in(&ran)[so_far + n - 1].clone();
            let mut words = line.split(' ').map(str::to_owned);
            [words.next().unwrap(), words.next().unwrap()]
        }
    };
    let second = nth(1).await;
    assert!(second.iter().all(|pid| alive(pid)));
    game.store(true, Ordering::SeqCst);
    let waiting = row(&a, "waiting").await;
    assert_eq!(waiting["waiting"][0]["is"], "game", "{waiting}");
    wait_for(|| !second.iter().any(|pid| alive(pid)), "the stopped check to leave no process").await;
    assert_eq!(runs_in(&ran).len(), so_far + 1);

    // b goes away while it runs: not a red check. Back again, what was left there ends first.
    game.store(false, Ordering::SeqCst);
    let third = nth(2).await;
    let away = std::mem::replace(&mut b._host, {
        let nowhere = zeron_rpc::HostRelayConfig::new(
            "http://127.0.0.1:9",
            "dev-b",
            Arc::new(StaticToken("test-user".into())),
        );
        zeron_rpc::HostRelay::spawn(nowhere, b.core.rpc_service(), Arc::new(|_| true))
    });
    drop(away);
    let waiting = row(&a, "waiting").await;
    assert!(
        waiting["waiting"][0]["is"] == "failed" || waiting["waiting"][0]["is"] == "offline",
        "{waiting}"
    );
    assert!(third.iter().all(|pid| alive(pid)), "b itself goes on");
    b._host = host(&b);
    let fourth = nth(3).await;
    assert!(!third.iter().any(|pid| alive(pid)), "never two runs of it at once");

    // a restarts: the command on b goes on, and a takes it up again.
    let data = a.core.repos.data_dir().to_owned();
    let rooms = a.rooms.clone();
    a.core.shutdown().await;
    drop((_tools, a));
    a = engine(&data, "dev-a", &rooms, &_registry.url());
    pace(&a);
    row(&a, "running").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(fourth.iter().all(|pid| alive(pid)), "the restart left it alone");
    std::fs::remove_file(&hold).unwrap();
    let passed = row(&a, "passed").await;
    assert!(passed["log"].as_str().unwrap().contains("testing"), "{passed}");
    assert_eq!(runs_in(&ran).len(), so_far + 3, "it ran once across the restart");
    assert_eq!(runs_in(&setups).len(), 2);
    wait_for(|| woken(&a, "Tests: passed in") == 1, "the result after the restart").await;

    // Told to stop, it ends there too.
    std::fs::write(&hold, "").unwrap();
    check(&a).await;
    let fifth = nth(4).await;
    act(&a, json!({ "action": "stop" })).await.unwrap();
    wait_for(|| !fifth.iter().any(|pid| alive(pid)), "the stop to reach b").await;
    act(&a, json!({ "action": "merge" })).await.unwrap();

    a.core.shutdown().await;
    b.core.shutdown().await;
}
