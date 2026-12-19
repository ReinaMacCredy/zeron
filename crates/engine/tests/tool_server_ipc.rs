//! The thread tools over real IPC, dialled with the token file a run's tool
//! server is given, as `zeron mcp` does: every tool's method must be open to it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::json;

use zeron_doc::{SessionCommandEntry, SessionCommandPayload, SessionCommandStatus};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AccessMode, AgentEvent, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SandboxLevel,
    SteeringMode,
};
use zeron_rpc::{RpcService, methods};

const LEAD: &str = "lead";

type Env = Vec<(String, String)>;

struct EnvHarness(Arc<Mutex<Vec<Env>>>);

#[async_trait]
impl Harness for EnvHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Env probe"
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
        let env: Vec<(String, String)> = request
            .mcp
            .map(|server| server.env.into_iter().collect())
            .unwrap_or_default();
        self.0.lock().unwrap().push(env);
        let interrupt = controls.interrupt.clone();
        Ok(futures::stream::once(async move {
            interrupt.cancelled().await;
            Ok(AgentEvent::Done {
                status: DoneStatus::Interrupted,
                result: None,
                error: None,
                session_id: None,
            })
        })
        .boxed())
    }
}

fn run_payload() -> SessionCommandPayload {
    SessionCommandPayload::Run {
        request: RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: "stay".into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: Default::default(),
            cwd: "/tmp".into(),
            sandbox: SandboxLevel::WorkspaceWrite,
            access: AccessMode::FullAccess,
            plan: false,
            auto_approve: false,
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
        message_id: "m-lead".into(),
    }
}

fn value_of<'a>(env: &'a Env, name: &str) -> &'a str {
    env.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .unwrap_or_else(|| panic!("the tool server has no {name}"))
}

#[tokio::test]
async fn the_tool_server_reaches_its_tools_with_the_token_it_is_given() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("device-id"), "dev-a").unwrap();
    let envs: Arc<Mutex<Vec<Env>>> = Arc::default();
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(EnvHarness(envs.clone())));
    let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None).unwrap();
    core.workspace
        .create_space("space", "dev-a", "/tmp", None, false)
        .unwrap();
    core.workspace
        .create_chat(LEAD, Some("space"), None, None, None)
        .unwrap();

    let port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let server = zeron_engine::serve_ipc(port, dir.path(), core.rpc_service())
        .await
        .unwrap();
    core.sessions.set_ipc_port(port);
    core.sessions
        .set_ipc_token_file(zeron_rpc::ipc_auth::agent_token_path(dir.path()));

    core.doc_host
        .open(LEAD)
        .unwrap()
        .doc()
        .queue_command(&SessionCommandEntry {
            id: "c1".into(),
            payload: run_payload(),
            issued_by: "viewer".into(),
            issued_at: chrono::Utc::now().timestamp_millis(),
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        })
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while envs.lock().unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no run started");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let env = envs.lock().unwrap()[0].clone();

    let token_file = value_of(&env, zeron_rpc::ipc_auth::TOKEN_FILE_ENV);
    assert!(token_file.ends_with(zeron_rpc::ipc_auth::AGENT_TOKEN_FILE_NAME), "{token_file}");
    let token = std::fs::read_to_string(token_file).expect("the token file the run names");
    let secret = value_of(&env, zeron_rpc::COMPUTER_RUN_SECRET_ENV).to_owned();
    let client = zeron_rpc::connect_ws(&format!("ws://127.0.0.1:{port}"), Some(token.trim()))
        .await
        .unwrap();
    client
        .call(
            methods::BIND_RUN,
            json!({ "chatId": LEAD, "runSecret": secret }),
        )
        .await
        .expect("the tool server speaks for its chat");
    let tools = zeron_mcp::ThreadTools::new(client, LEAD)
        .with_run_secret(Some(secret))
        .with_ipc_port(port);

    let created = tools
        .call("tasks", &json!({ "action": "create", "title": "Ship it" }))
        .await
        .expect("tasks create");
    let task_id = created["taskId"].as_str().expect("task id");
    assert_eq!(core.workspace.task(task_id).unwrap().title, "Ship it");
    tools
        .call(
            "tasks",
            &json!({ "action": "update", "taskId": task_id, "notes": "today" }),
        )
        .await
        .expect("tasks update");
    assert_eq!(core.workspace.task(task_id).unwrap().notes, "today");

    let thread = tools
        .call("create_thread", &json!({ "prompt": "look at this" }))
        .await
        .expect("create_thread");
    let peer = core
        .workspace
        .chat(thread["threadId"].as_str().expect("thread id"))
        .unwrap()
        .expect("the peer's row");
    assert_eq!(peer.created_by_chat_id.as_deref(), Some(LEAD));
    let groups = core.workspace.sidebar_preferences_snapshot().sections;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].session_ids, [LEAD, peer.id.as_str()]);

    let opened = tools
        .call("terminal", &json!({ "action": "open", "waitMs": 0 }))
        .await
        .expect("terminal open");
    assert!(opened["terminal"]["id"].is_string(), "{opened}");

    let delegated = tools
        .call("create_chat", &json!({ "prompt": "write the parser" }))
        .await
        .expect("create_chat");
    let child = core
        .workspace
        .chat(delegated["chatId"].as_str().expect("chat id"))
        .unwrap()
        .expect("the delegate's row");
    assert!(child.is_child_of(LEAD));
    let groups = core.workspace.sidebar_preferences_snapshot().sections;
    assert_eq!(groups[0].session_ids, [LEAD, peer.id.as_str(), child.id.as_str()]);

    let output = tools
        .call(
            "read_thread",
            &json!({ "threadId": LEAD, "toolOutput": "nope" }),
        )
        .await
        .unwrap_err();
    assert!(output.contains("tool_output.unavailable"), "{output}");

    let agent = zeron_rpc::connect_ws(&format!("ws://127.0.0.1:{port}"), Some(token.trim()))
        .await
        .unwrap();
    for method in [
        methods::DECIDE_PLUGIN,
        methods::REVIEW_PLUGIN,
        methods::SIGN_PLUGIN,
        methods::ACCESS_TOKEN,
        methods::SET_TOOL_SETTINGS,
        methods::REPORT_TABS,
        methods::REPORT_PERSON_TYPING,
    ] {
        let refused = agent.call(method, json!({})).await.unwrap_err().to_string();
        assert!(refused.contains("isn't open to agents"), "{method}: {refused}");
    }
    // A connection that hasn't proved a chat can't reach the terminal or speak for one.
    assert!(agent.call(methods::OPEN_TERMINAL, json!({})).await.is_err());
    assert!(
        agent
            .call(
                methods::SEND_THREAD_MESSAGE,
                json!({ "chatId": LEAD, "fromChatId": LEAD, "text": "forged" })
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("BindRun")
    );

    let plugins = tools
        .call("list_plugins", &json!({}))
        .await
        .expect("list_plugins");
    assert!(plugins["plugins"].is_array(), "{plugins}");
    let dark = json!({
        "background": "#14181f", "raised": "#232a35", "text": "#d8dee9", "muted": "#a3acb9",
        "faint": "#7c8594", "accent": "#7aa2f7", "danger": "#f7768e", "warning": "#e0af68",
        "success": "#9ece6a",
        "syntax": [
            "#5c6773", "#c792ea", "#c3e88d", "#f78c6c", "#ffcb6b", "#82aaff",
            "#d8dee9", "#d8dee9", "#a3acb9", "#f7768e", "#ffcb6b", "#f7768e"
        ],
    });
    let made = tools
        .call("create_theme", &json!({ "name": "Ink", "dark": dark }))
        .await
        .expect("create_theme");
    let theme_id = made["id"].as_str().expect("theme id");
    let listed_theme_ids = async || {
        let listed = tools
            .call("list_themes", &json!({}))
            .await
            .expect("list_themes");
        listed["themes"]
            .as_array()
            .expect("themes")
            .iter()
            .map(|theme| theme["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(listed_theme_ids().await.iter().any(|id| id == theme_id));
    tools
        .call("delete_theme", &json!({ "id": theme_id }))
        .await
        .expect("delete_theme");
    assert!(!listed_theme_ids().await.iter().any(|id| id == theme_id));

    let held = tools
        .call("takeover", &json!({ "action": "start" }))
        .await
        .expect("takeover start");
    assert_eq!(held["holding"], true, "{held}");
    assert!(held["rules"].as_str().is_some_and(|rules| !rules.is_empty()));
    let cared_for = |rows: &serde_json::Value| {
        rows.as_array()
            .expect("rows")
            .iter()
            .find(|row| row["id"] == peer.id.as_str())
            .cloned()
    };
    assert!(cared_for(&held["managed"]).is_some(), "{held}");
    assert!(
        held["managed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["id"] != child.id.as_str()),
        "a delegated task stays its parent's: {held}"
    );
    let threads = tools
        .call("list_threads", &json!({}))
        .await
        .expect("list_threads");
    let row = cared_for(&threads["threads"]).expect("the peer is listed");
    assert_eq!(row["takeover"], "managed", "{row}");
    let found = tools
        .call("search_threads", &json!({ "terms": ["no such words"] }))
        .await
        .expect("search_threads");
    assert!(found["searched"].as_u64() >= Some(1), "{found}");
    assert_eq!(found["matchedThreads"], 0, "{found}");
    let refused = tools
        .call(
            "read_thread",
            &json!({ "threadId": peer.id, "subagent": "nobody" }),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("no such subagent"), "{refused}");
    let status = tools
        .call("takeover", &json!({ "action": "status" }))
        .await
        .expect("takeover status");
    assert_eq!(status["holding"], true, "{status}");
    tools
        .call("takeover", &json!({ "action": "release" }))
        .await
        .expect("takeover release");
    let status = tools
        .call("takeover", &json!({ "action": "status" }))
        .await
        .expect("takeover status");
    assert_eq!(status["holding"], false, "{status}");

    server.abort();
    core.shutdown().await;
}

#[tokio::test]
async fn a_client_outside_zeron_binds_a_hidden_chat_and_acts_as_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("device-id"), "dev-a").unwrap();
    let project = tempfile::tempdir().unwrap();
    let cwd = project.path().to_str().unwrap().to_owned();
    let envs: Arc<Mutex<Vec<Env>>> = Arc::default();
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(EnvHarness(envs.clone())));
    let core = EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None).unwrap();
    core.workspace
        .create_space("space", "dev-a", &cwd, None, false)
        .unwrap();
    core.workspace
        .create_chat(LEAD, Some("space"), None, None, None)
        .unwrap();
    let voice = format!("{}1", zeron_proto::voice::ORCHESTRATOR_CHAT_PREFIX);
    core.workspace
        .create_chat(&voice, None, Some("dev-a"), None, None)
        .unwrap();
    let port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let server = zeron_engine::serve_ipc(port, dir.path(), core.rpc_service())
        .await
        .unwrap();
    core.sessions.set_ipc_port(port);
    core.sessions
        .set_ipc_token_file(zeron_rpc::ipc_auth::agent_token_path(dir.path()));
    let url = format!("ws://127.0.0.1:{port}");
    let bind = json!({ "name": "Claude Code", "cwd": cwd });
    let refusal =
        |result: Result<serde_json::Value, zeron_rpc::RpcError>| result.unwrap_err().to_string();

    // Only a connection that dialed with the full token as a client may bind.
    let agent = zeron_rpc::connect_ipc_as_agent(port, Some(dir.path()))
        .await
        .unwrap();
    let refused = refusal(agent.call(methods::BIND_CLIENT, bind.clone()).await);
    assert!(refused.contains("isn't open to agents"), "{refused}");
    let app = zeron_rpc::connect_ipc(port, Some(dir.path()))
        .await
        .unwrap();
    let refused = refusal(app.call(methods::BIND_CLIENT, bind.clone()).await);
    assert!(refused.contains("dialed as a client"), "{refused}");

    let client = zeron_rpc::connect_ipc_as_client(port, Some(dir.path()))
        .await
        .unwrap();
    // Before it binds it is an agent that proved no chat, as any other.
    let refused = refusal(
        client
            .call(
                methods::SEND_THREAD_MESSAGE,
                json!({ "chatId": LEAD, "fromChatId": LEAD, "text": "forged" }),
            )
            .await,
    );
    assert!(refused.contains("BindRun"), "{refused}");
    let bound = client
        .call(methods::BIND_CLIENT, bind.clone())
        .await
        .unwrap();
    let me = bound["chatId"].as_str().unwrap().to_owned();
    let row = core.workspace.chat(&me).unwrap().unwrap();
    assert!(row.is_system(), "{me}");
    assert_eq!(row.space_id.as_deref(), Some("space"));
    assert_eq!(row.config.as_ref().unwrap().access, AccessMode::FullAccess);

    // Bound, it is still an agent: nothing of the person's, no other chat, no second binding.
    for method in [
        methods::SET_TOOL_SETTINGS,
        methods::ACCESS_TOKEN,
        methods::DECIDE_PLUGIN,
    ] {
        let refused = refusal(client.call(method, json!({})).await);
        assert!(
            refused.contains("isn't open to agents"),
            "{method}: {refused}"
        );
    }
    let refused = refusal(
        client
            .call(
                methods::SEND_THREAD_MESSAGE,
                json!({ "chatId": me, "fromChatId": LEAD, "text": "as another" }),
            )
            .await,
    );
    assert!(refused.contains("speaks for thread"), "{refused}");
    assert!(
        client
            .call(methods::BIND_CLIENT, bind.clone())
            .await
            .is_err()
    );
    assert!(
        client
            .call(
                methods::BIND_RUN,
                json!({ "chatId": LEAD, "runSecret": "x" })
            )
            .await
            .is_err()
    );
    let again = zeron_rpc::connect_ipc_as_client(port, Some(dir.path()))
        .await
        .unwrap();
    assert_eq!(
        again.call(methods::BIND_CLIENT, bind).await.unwrap()["chatId"],
        me.as_str()
    );

    let tools = zeron_mcp::ThreadTools::outside(client, me.clone()).with_ipc_port(port);
    let thread = tools
        .call(
            "create_thread",
            &json!({ "prompt": "look at this", "title": "From outside" }),
        )
        .await
        .expect("create_thread");
    let peer = core
        .workspace
        .chat(thread["threadId"].as_str().expect("thread id"))
        .unwrap()
        .expect("the new chat's row");
    assert_eq!(peer.created_by_chat_id, None);
    assert!(peer.is_top_level());
    assert_eq!(peer.space_id.as_deref(), Some("space"));
    assert_eq!(peer.config.as_ref().unwrap().access, AccessMode::FullAccess);
    assert!(
        core.workspace
            .sidebar_preferences_snapshot()
            .sections
            .is_empty()
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while envs.lock().unwrap().is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the new chat's run never started"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sent = tools
        .call(
            "send_message_to_thread",
            &json!({ "threadId": LEAD, "text": "hello from outside" }),
        )
        .await
        .expect("send_message_to_thread");
    assert!(sent["messageId"].is_string(), "{sent}");
    let opened = tools
        .call("terminal", &json!({ "action": "open", "waitMs": 0 }))
        .await
        .expect("terminal open");
    assert!(opened["terminal"]["id"].is_string(), "{opened}");

    // The switches in Settings and the system-chat rule hold for it as for any chat.
    let refused = tools
        .call("read_thread", &json!({ "threadId": voice }))
        .await
        .unwrap_err();
    assert!(refused.contains("Zeron system chat"), "{refused}");
    core.rpc_service()
        .handle(
            methods::SET_TOOL_SETTINGS,
            json!({ "disabledTools": ["create_thread"] }),
        )
        .await
        .unwrap();
    let refused = tools
        .call("create_thread", &json!({ "prompt": "again" }))
        .await
        .unwrap_err();
    assert!(refused.contains("switched off"), "{refused}");

    // What reaches its chat starts no run there: it waits until the client takes it.
    let runs = envs.lock().unwrap().len();
    core.rpc_service()
        .handle(
            methods::QUEUE_MESSAGE,
            json!({ "chatId": me, "text": "a note for the client" }),
        )
        .await
        .unwrap();
    let got = tools
        .call(
            "wait_threads",
            &json!({ "mode": "message", "timeoutSeconds": 10 }),
        )
        .await
        .expect("wait_threads");
    assert_eq!(got["reason"], "message", "{got}");
    assert!(
        got["messages"]
            .to_string()
            .contains("a note for the client"),
        "{got}"
    );
    assert!(core.sessions.session_status(&me).is_none());
    assert_eq!(envs.lock().unwrap().len(), runs);

    server.abort();
    core.shutdown().await;
}