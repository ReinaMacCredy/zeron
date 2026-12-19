#[cfg(target_os = "macos")]
pub mod allocator;
pub mod auth_cli;
pub mod background;
pub mod crash;
pub mod engine_commands;
pub mod ipc_cli;
pub mod mcp_cli;
pub mod plugin_cli;

pub use engine_commands::run_engine_command;
pub use zeron_cli::{
    DEFAULT_EDGE_URL, DEFAULT_WORKOS_CLIENT_ID, edge_url_from_env, init_logging,
    long_running_setup, open_log_file, paths, workos_client_id_from_env,
};

#[cfg(target_os = "macos")]
#[global_allocator]
static ALLOC: allocator::Allocator = allocator::Allocator;

pub fn engine_config_from_env() -> zeron_engine::EngineConfig {
    #[cfg(target_os = "macos")]
    zeron_engine::heap::set_trim(allocator::trim);
    let edge_token = std::env::var("ZERON_EDGE_TOKEN").ok();
    zeron_engine::EngineConfig {
        data_dir: paths::data_dir(),
        edge_url: edge_url_from_env(),
        ipc_port: zeron_cli::ipc_port_from_env(),
        default_harness: harness_from_env(),
        org_id: std::env::var("ZERON_ORG_ID").ok(),
        workos_client_id: workos_client_id_from_env(&edge_token),
        edge_token,
    }
}

pub fn harness_from_env() -> zeron_engine::HarnessId {
    match std::env::var("ZERON_HARNESS").as_deref().map(str::trim) {
        Ok("mock") => zeron_engine::HarnessId::Mock,
        Ok("codex") => zeron_engine::HarnessId::Codex,
        Ok("cursor") => zeron_engine::HarnessId::Cursor,
        Ok("devin") => zeron_engine::HarnessId::Devin,
        Ok("grok") => zeron_engine::HarnessId::Grok,
        Ok("hermes") => zeron_engine::HarnessId::Hermes,
        Ok("pi") => zeron_engine::HarnessId::Pi,
        Ok("omp") => zeron_engine::HarnessId::Omp,
        Ok("antigravity") => zeron_engine::HarnessId::Antigravity,
        Ok("muse") => zeron_engine::HarnessId::Muse,
        _ => zeron_engine::HarnessId::ClaudeCode,
    }
}

/// `mcp --chat <id> --port <port>`: one bridge per agent session, and it
/// only relays stdio requests out to the engine over IPC and replies back.
/// Two workers keep a burst of parallel tool calls close to per-core speed
/// without a worker per core in every agent's bridge.
pub fn run_mcp(caller: zeron_cli::McpCaller, port: Option<u16>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let port = port.unwrap_or_else(|| engine_config_from_env().ipc_port);
    match caller {
        zeron_cli::McpCaller::Chat(chat) => runtime.block_on(mcp_cli(chat, port)),
        zeron_cli::McpCaller::Client(name) => runtime.block_on(mcp_client_cli(name, port)),
    }
}

/// `hook --chat <id> --port <port>`: Claude Code's PostToolUse, PreCompact and SessionStart hook.
pub fn run_hook(chat: String, port: Option<u16>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let port = port.unwrap_or_else(|| engine_config_from_env().ipc_port);
    // A failing hook shows as an error on the agent's tool call: say nothing instead.
    if let Err(error) = runtime.block_on(hook_cli(chat, port)) {
        tracing::debug!(%error, "context hook skipped");
    }
    Ok(())
}

/// stdout is the MCP wire, so nothing else may print there: tracing already
/// goes to stderr, and every failure below is returned, not printed.
async fn mcp_cli(chat: String, ipc_port: u16) -> anyhow::Result<()> {
    // A run the headless engine revives at boot can start before the engine binds its port.
    let mut attempts = 0;
    let client = loop {
        match zeron_rpc::connect_ipc_as_agent(ipc_port, Some(&paths::data_dir())).await {
            Ok(client) => break client,
            Err(e) if attempts >= 40 => {
                anyhow::bail!("no engine listening on 127.0.0.1:{ipc_port} ({e})")
            }
            Err(_) => {
                attempts += 1;
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        }
    };
    if let Ok(secret) = std::env::var(zeron_rpc::COMPUTER_RUN_SECRET_ENV)
        && let Err(error) = client
            .call(
                zeron_rpc::methods::BIND_RUN,
                serde_json::json!({ "chatId": chat, "runSecret": secret }),
            )
            .await
    {
        tracing::warn!(%error, chat = %chat, "the engine did not bind this server to its run");
    }
    let mut origin = zeron_mcp::Origin::from_env();
    origin.chat_id = Some(chat.clone());
    let zeron = zeron_mcp::Zeron::new(ipc_port, Some(paths::data_dir()), origin);
    let thread = zeron_mcp::ThreadTools::new(client, chat).with_ipc_port(ipc_port);
    let tools = zeron_mcp::Tools::new(std::sync::Arc::new(zeron))
        .with_thread_tools(std::sync::Arc::new(thread));
    zeron_mcp::serve_stdio(std::sync::Arc::new(tools)).await?;
    Ok(())
}

/// `mcp --client <name>`: a client outside Zeron. The full token proves the
/// person and the engine answers the connection only as the client's hidden
/// chat. A bind that fails ends here, so nothing is ever served unscoped.
async fn mcp_client_cli(name: String, ipc_port: u16) -> anyhow::Result<()> {
    let data_dir = paths::data_dir();
    let client = zeron_rpc::connect_ipc_as_client(ipc_port, Some(&data_dir))
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "no Zeron engine reachable on 127.0.0.1:{ipc_port} ({e}): is Zeron running?"
            )
        })?;
    let cwd = std::env::current_dir()?;
    let bound = client
        .call(
            zeron_rpc::methods::BIND_CLIENT,
            serde_json::json!({ "name": name, "cwd": cwd }),
        )
        .await
        .map_err(|e| anyhow::anyhow!("Zeron did not take this client: {e}"))?;
    let chat = bound["chatId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Zeron named no chat for this client"))?
        .to_owned();
    let origin = zeron_mcp::Origin {
        chat_id: Some(chat.clone()),
        ..Default::default()
    };
    let zeron = zeron_mcp::Zeron::new(ipc_port, Some(data_dir), origin);
    let thread =
        std::sync::Arc::new(zeron_mcp::ThreadTools::outside(client, chat).with_ipc_port(ipc_port));
    let tools = zeron_mcp::Tools::new(std::sync::Arc::new(zeron))
        .with_thread_tools(thread.clone())
        .outside();
    // The binding lives on that one connection: once Zeron quits or restarts, this server could only answer errors.
    tokio::select! {
        served = zeron_mcp::serve_stdio(std::sync::Arc::new(tools)) => Ok(served?),
        _ = thread.engine_closed() => {
            anyhow::bail!("Zeron closed the connection (it quit or restarted): start this server again")
        }
    }
}

async fn hook_cli(chat: String, ipc_port: u16) -> anyhow::Result<()> {
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let event: serde_json::Value = serde_json::from_str(&input)?;
    if event.get("hook_event_name").and_then(|name| name.as_str()) == Some("PreToolUse") {
        let client = zeron_rpc::connect_ipc_as_agent(ipc_port, Some(&paths::data_dir()))
            .await
            .map_err(|e| anyhow::anyhow!("could not reach the engine: {e}"))?;
        let reply = client
            .call(zeron_rpc::methods::TOOL_GATE, serde_json::json!({ "chatId": chat }))
            .await
            .map_err(|e| anyhow::anyhow!("ToolGate failed: {e}"))?;
        if let Some(reason) = reply.get("deny").and_then(|reason| reason.as_str()) {
            let output = serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            });
            println!("{output}");
        }
        return Ok(());
    }
    // A subagent's tool call: it cannot compact the chat it runs under.
    if event
        .get("agent_id")
        .and_then(|id| id.as_str())
        .is_some_and(|id| !id.is_empty())
    {
        return Ok(());
    }
    let client = zeron_rpc::connect_ipc_as_agent(ipc_port, Some(&paths::data_dir()))
        .await
        .map_err(|e| anyhow::anyhow!("no engine listening on 127.0.0.1:{ipc_port} ({e})"))?;
    let hook_event = event.get("hook_event_name").and_then(|name| name.as_str());
    // PreCompact appends plain stdout to the summary's instructions.
    if hook_event == Some("PreCompact") {
        let reply = client
            .call(
                zeron_rpc::methods::PRE_COMPACT_NOTE,
                serde_json::json!({ "chatId": chat }),
            )
            .await
            .map_err(|e| anyhow::anyhow!("PreCompactNote failed: {e}"))?;
        if let Some(text) = reply.get("text").and_then(|text| text.as_str()) {
            println!("{text}");
        }
        return Ok(());
    }
    if hook_event == Some("SessionStart") {
        let reply = client
            .call(
                zeron_rpc::methods::COMPACTED_NOTE,
                serde_json::json!({ "chatId": chat }),
            )
            .await
            .map_err(|e| anyhow::anyhow!("CompactedNote failed: {e}"))?;
        if let Some(text) = reply.get("text").and_then(|text| text.as_str()) {
            let output = serde_json::json!({
                "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": text }
            });
            println!("{output}");
        }
        return Ok(());
    }
    let reply = client
        .call(
            zeron_rpc::methods::MID_TURN_NUDGE,
            serde_json::json!({ "chatId": chat }),
        )
        .await
        .map_err(|e| anyhow::anyhow!("MidTurnNudge failed: {e}"))?;
    if let Some(text) = reply.get("text").and_then(|text| text.as_str()) {
        let output = serde_json::json!({
            "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": text }
        });
        println!("{output}");
    }
    Ok(())
}
