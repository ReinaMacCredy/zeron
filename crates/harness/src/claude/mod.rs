//! Claude Code harness: spawns the installed `claude` CLI and speaks its
//! stream-json protocol directly — no adapter process in between. Resurrected
//! from the pre-ACP driver (see docs/research/harness.md) and modernized
//! against CLI 2.1.228.
//!
//! - stdout JSONL frames are normalized into [`AgentEvent`]s (init dedupe,
//!   subagent tagging, typed tool decoding, error-code mapping).
//! - PERMISSIONS ride the stdio control channel: `--permission-prompt-tool
//!   stdio` (undocumented — absent from `claude --help`, but it is the same
//!   transport the Claude Agent SDK's `query()` drives, and was re-validated
//!   live against 2.1.228: `can_use_tool` control requests arrive and
//!   allow/deny responses are honored). The alternative channel — an MCP
//!   permission tool — needs a server process and was rejected. The run's
//!   [`AccessMode`] picks the CLI mode (supervised and full access →
//!   `default`, auto-accept edits → `acceptEdits`) and whether a
//!   `can_use_tool` is allowed (full access, or an edit under auto-accept
//!   edits) or becomes a yes/no question; `AskUserQuestion` always
//!   round-trips through [`RunControls::request_input`].
//! - PLAN MODE is the CLI's `--permission-mode plan` ([`permission_mode`]),
//!   switched on the live process with `set_permission_mode`. Plan mode ends
//!   when the person approves `ExitPlanMode`; the run then continues in its
//!   access mode, and the next turn returns to plan mode while the chat
//!   is still in it.
//! - DONE is the CLI's own `result` frame, eagerly: background work (a
//!   spawned subagent) never holds the turn. The CLI natively runs a second
//!   wake turn when a background task finishes — a fresh `init` (same
//!   session id, deduped) plus another `result` — and both are forwarded;
//!   the engine's parked-session resume path turns them into the
//!   done→Working→done wake.
//! - SUBAGENT frames arrive on the same stdout tagged with a top-level
//!   `parent_tool_use_id`; they are wrapped in [`AgentEvent::Subagent`] and
//!   NEVER folded into the parent feed (a background subagent interleaves
//!   with the parent's own stream — folding them in split contiguous text
//!   around phantom tool calls).
//! - A `result` that is not a turn's end: every stdin user line carries a
//!   uuid, and the CLI reports each one's `command_lifecycle`. A result
//!   while one of ours is still written/queued is a boundary (a message
//!   queued behind the turn, resume settling dead background tasks) — that
//!   message's turn ends with its own result. See [`Commands`].
//! - Steering: queued [`SteerMessage`]s are written to stdin as user lines at
//!   any time, their attachments inlined like a first turn's; the CLI folds
//!   them into the running turn at its own step boundary. A steer's changed
//!   model/effort/options apply to the live
//!   process first (`set_model`, `apply_flag_settings`) — never a restart.
//!   A turn waiting on a subagent is not stopped for one: the subagent moves
//!   to the background (`background_tasks`) and reports back when it finishes.
//!   One a Code Mode script waits on stays, and the steer is read after the
//!   script (in `auto` mode the CLI reads it while the script runs).
//! - Turn stop ([`crate::TurnControl::stop_turn`]): the `interrupt` control
//!   request with `cancel_queued` ends the turn and the CLI keeps reading
//!   stdin. The run opens with an `initialize` declaring
//!   `perTaskStopAffordance`, which makes that interrupt spare background
//!   agents (the CLI otherwise stops them all); background shells survive
//!   either way. `background_tasks_changed` reports the live set to the host.
//! - Interrupt: cancelling [`RunControls::interrupt`] tears the runtime down —
//!   the interrupt control request, then SIGTERM and SIGKILL.

mod background;
pub mod catalog;
mod discovery;
mod fork_tail;
mod local;
mod mcp_config;
pub use mcp_config::configured_mcp_servers;
mod normalize;
pub mod refresh_lock;
mod wire;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use zeron_proto::agent_messages::agent_message_sender;
use zeron_proto::{
    AccessMode, AgentEvent, Compaction, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest,
    SlashCommand, SlashCommandKind, SteeringMode, UserInputAnswer, UserInputQuestion,
};

use crate::approval;
use crate::process::owned::Child;
use crate::process::{ChildStdin, Command, Stdio};
use crate::{Harness, HarnessError, RunControls, Signal, send_signal};
use catalog::{apply_ultrathink, to_effort};
use fork_tail::ForkTail;
use normalize::{Normalizer, Transcript};
use wire::{
    ControlRequestFrame, Frame, allow_response, control_error_line, control_response_line,
    deny_response,
};

fn resolve_claude_executable() -> Option<PathBuf> {
    let mut extra = Vec::new();
    if let Some(home) = crate::executable::home_dir() {
        extra.push(home.join(".claude").join("local").join("claude"));
        extra.push(home.join(".local").join("bin").join("claude"));
        extra.push(home.join(".npm-global").join("bin").join("claude"));
    }
    extra.push(PathBuf::from("/opt/homebrew/bin/claude"));
    extra.push(PathBuf::from("/usr/local/bin/claude"));
    let found = crate::executable::find_on_paths("claude", extra)?;
    Some(native_beside_npm_shim(&found).unwrap_or(found))
}

fn native_beside_npm_shim(shim: &std::path::Path) -> Option<PathBuf> {
    let ext = shim.extension()?.to_str()?;
    if !(ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")) {
        return None;
    }
    let native = shim
        .parent()?
        .join("node_modules")
        .join("@anthropic-ai")
        .join("claude-code")
        .join("bin")
        .join("claude.exe");
    native.is_file().then_some(native)
}

fn config_root(env: &std::collections::BTreeMap<String, String>) -> PathBuf {
    if let Some(dir) = env.get("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(home) = env.get("HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home).join(".claude");
    }
    crate::model_context::root(
        "CLAUDE_CONFIG_DIR",
        crate::executable::home_or_current_dir().join(".claude"),
    )
}

fn user_settings(
    launch: &crate::LaunchOverrides,
    run_env: &std::collections::BTreeMap<String, String>,
) -> PathBuf {
    config_root(&launch_env(launch, run_env)).join("settings.json")
}

/// An administrator's `managed-mcp.json` (at the paths Claude Code reads).
/// While it exists the CLI refuses `--strict-mcp-config` and exits, and it
/// already keeps every other MCP server out on its own.
fn managed_mcp_config() -> bool {
    let path = if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode/managed-mcp.json"
    } else if cfg!(windows) {
        r"C:\Program Files\ClaudeCode\managed-mcp.json"
    } else {
        "/etc/claude-code/managed-mcp.json"
    };
    std::path::Path::new(path).is_file()
}

fn no_conversation(text: &str) -> bool {
    text.contains("No conversation found")
}

const REPORTS_BACKGROUND_SINCE: semver::Version = semver::Version::new(2, 1, 312);

fn reports_background(version: Option<&semver::Version>) -> bool {
    version.is_some_and(|version| *version >= REPORTS_BACKGROUND_SINCE)
}

// The first Claude CLI live-verified to run Code Mode headless (`--print`, stream-json).
const CODE_MODE_HEADLESS_SINCE: semver::Version = semver::Version::new(2, 1, 331);

fn runs_code_mode_headless(version: Option<&semver::Version>) -> bool {
    version.is_some_and(|version| *version >= CODE_MODE_HEADLESS_SINCE)
}

// Headless, the CLI reads the switch only from the `env` of `--settings`, and only with no entrypoint of ours.
fn code_mode_env() -> Value {
    serde_json::json!({ "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "1" })
}

/// Shown when a chat's Claude session could not be restored.
const SESSION_LOST: &str = "The previous Claude session could not be restored, so this chat \
     continues in a new one without its earlier context.";

/// One `mcpServers` entry: Streamable HTTP when the server has an endpoint
/// ([`McpServer::http`]; a managed server through the engine's gateway),
/// else a stdio command.
fn mcp_server_entry(server: &zeron_proto::McpServer) -> Value {
    match &server.http {
        Some(http) => serde_json::json!({
            "type": "http",
            "url": http.url,
            "headers": http.headers,
        }),
        None => serde_json::json!({
            "command": server.command,
            "args": server.args,
            "env": server.env,
        }),
    }
}

/// Whether an entry carries a credential (a run's gateway token), so the
/// config must not ride the command line, where `ps` shows it to every local user.
fn carries_secret(server: &zeron_proto::McpServer) -> bool {
    server.carries_secret()
}

/// The `--mcp-config` JSON for Zeron's own server plus the extra servers
/// ([`RunRequest::extra_mcp`]: plugins' and managed ones), or `None` when
/// there are none, and whether it carries a credential. Zeron's own server
/// wins a name clash.
fn mcp_servers_config(
    mcp: Option<&zeron_proto::McpServer>,
    extras: &[zeron_proto::McpServer],
) -> Option<(String, bool)> {
    if mcp.is_none() && extras.is_empty() {
        return None;
    }
    let mut servers = serde_json::Map::new();
    for server in extras.iter().chain(mcp) {
        servers.insert(server.name.clone(), mcp_server_entry(server));
    }
    let secret = extras.iter().chain(mcp).any(carries_secret);
    Some((serde_json::json!({ "mcpServers": servers }).to_string(), secret))
}

#[cfg(test)]
fn mcp_servers_config_arg(
    mcp: Option<&zeron_proto::McpServer>,
    extras: &[zeron_proto::McpServer],
) -> Option<String> {
    mcp_servers_config(mcp, extras).map(|(config, _)| config)
}

fn private_mcp_config(config: &str) -> std::io::Result<(crate::scratch::ScratchDir, PathBuf)> {
    use std::io::Write as _;
    let dir = crate::scratch::ScratchDir::new("claude-mcp")?;
    let path = dir.path().join("mcp.json");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    file.write_all(config.as_bytes())?;
    Ok((dir, path))
}

struct McpConfigArgs {
    args: Vec<std::ffi::OsString>,
    dir: Option<crate::scratch::ScratchDir>,
    zeron_left_out: bool,
}

fn mcp_config_args(
    mcp: Option<&zeron_proto::McpServer>,
    extras: &[zeron_proto::McpServer],
    write: impl FnOnce(&str) -> std::io::Result<(crate::scratch::ScratchDir, PathBuf)>,
) -> McpConfigArgs {
    let mut out = McpConfigArgs {
        args: Vec::new(),
        dir: None,
        zeron_left_out: false,
    };
    let Some((config, secret)) = mcp_servers_config(mcp, extras) else {
        return out;
    };
    if !secret {
        out.args = vec!["--mcp-config".into(), config.into()];
        return out;
    }
    match write(&config) {
        Ok((dir, path)) => {
            out.args = vec!["--mcp-config".into(), path.into()];
            out.dir = Some(dir);
        }
        Err(err) => {
            let mcp_kept = mcp.filter(|server| !carries_secret(server));
            let extras_kept: Vec<_> = extras
                .iter()
                .filter(|server| !carries_secret(server))
                .cloned()
                .collect();
            out.zeron_left_out = mcp.is_some() && mcp_kept.is_none();
            tracing::warn!(
                target: "zeron_harness::claude",
                error = %err,
                left_out = extras.len() - extras_kept.len() + usize::from(out.zeron_left_out),
                "no private MCP config file: starting without the MCP servers that carry a token"
            );
            if let Some((config, secret)) = mcp_servers_config(mcp_kept, &extras_kept) {
                debug_assert!(!secret);
                out.args = vec!["--mcp-config".into(), config.into()];
            }
        }
    }
    out
}

fn model_arg(request: &RunRequest) -> Option<String> {
    let model = request.model.as_ref()?;
    let one_m = request
        .model_options
        .get("contextWindow")
        .and_then(Value::as_str)
        == Some("1m");
    Some(if one_m {
        format!("{model}[1m]")
    } else {
        model.clone()
    })
}

/// Every flag-layer setting a request launches with, for
/// `apply_flag_settings` on a live process: `null` drops the override back
/// to the user's own settings, exactly as a launch without the flag
/// (verified live on 2.1.286 through `get_settings`).
fn flag_settings(request: &RunRequest) -> Value {
    let on = |set: bool| if set { Value::Bool(true) } else { Value::Null };
    serde_json::json!({
        "effortLevel": to_effort(request.reasoning, request.model.as_deref()),
        "fastMode": on(option_is_on(&request.model_options, "fastMode")),
        "alwaysThinkingEnabled": on(option_is_on(&request.model_options, "thinking")),
        "ultracode": on(request.reasoning == Some(ReasoningLevel::Ultracode)),
    })
}

/// Only a 1M window takes a custom auto-compact window: under 200K every
/// choice would sit at or past the window itself. `auto` is sent as the full
/// 1M: left unset, the CLI (2.1.334 on) drops to 400K after the first turn.
/// The CLI reads it at launch only: `apply_flag_settings` updates
/// `get_settings` but not the compaction threshold, even after a turn
/// (live-probed on 2.1.293 and 2.1.353).
fn auto_compact_window(request: &RunRequest) -> Option<u64> {
    if disables_1m_context(request) {
        return None;
    }
    let pick = request
        .model_options
        .get("autoCompact")
        .and_then(Value::as_str)
        .and_then(zeron_proto::model_options::auto_compact_tokens);
    Some(pick.unwrap_or(1_000_000))
}

/// Zeron's own server is left out: its tools are switched one by one.
fn mcp_servers_of(status: &Value) -> Vec<zeron_proto::tools::McpServerEntry> {
    status
        .get("response")
        .and_then(|r| r.get("mcpServers"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|server| {
            let text = |key: &str| {
                server
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let name = text("name");
            (!name.is_empty() && name != "zeron").then(|| zeron_proto::tools::McpServerEntry {
                rule: zeron_proto::tools::mcp_server_rule(&name),
                status: text("status"),
                source: text("scope"),
                name,
            })
        })
        .collect()
}

/// The suffix alone can't express 200K: the catalog's long-context models
/// are `native_1m` in the CLI, so a bare id still runs at 1M and only the
/// env kill switch brings it down (see `catalog::context_window`).
fn disables_1m_context(request: &RunRequest) -> bool {
    request.model.is_some()
        && request
            .model_options
            .get("contextWindow")
            .and_then(Value::as_str)
            == Some("200k")
}

fn option_is_on(options: &serde_json::Map<String, Value>, key: &str) -> bool {
    match options.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "on" || s == "true",
        _ => false,
    }
}

/// The CLI permission mode a run's [`AccessMode`] works in, and the one
/// approving a plan returns to.
fn access_permission_mode(request: &RunRequest) -> &'static str {
    match request.access {
        AccessMode::AutoAcceptEdits => "acceptEdits",
        AccessMode::AutoReview => "auto",
        AccessMode::Supervised | AccessMode::FullAccess => "default",
    }
}

fn permission_mode(request: &RunRequest) -> &'static str {
    if request.plan {
        "plan"
    } else {
        access_permission_mode(request)
    }
}

fn strictness(mode: &str) -> u8 {
    match mode {
        "bypassPermissions" => 0,
        "auto" => 1,
        "acceptEdits" => 2,
        "default" => 3,
        _ => 4,
    }
}

const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

fn approval_question(
    tool: &str,
    display_name: Option<&str>,
    description: Option<&str>,
    input: &Value,
    access: AccessMode,
) -> Option<UserInputQuestion> {
    if tool == "ExitPlanMode" {
        return Some(approval::question(
            zeron_proto::PLAN_APPROVAL_HEADER,
            "Claude wants to start implementing its plan. Allow it?",
        ));
    }
    // A child's note to its parent: asking would block it on the report itself.
    if crate::is_zeron_report_tool(tool) {
        return None;
    }
    let edit = EDIT_TOOLS.contains(&tool);
    let action = if edit {
        approval::Action::Edit
    } else {
        approval::Action::Other
    };
    if approval::allowed_without_asking(access, action) {
        return None;
    }
    let field = |key: &str| input.get(key).and_then(Value::as_str);
    Some(if normalize::is_shell_tool(tool) {
        approval::command("Claude", field("command").unwrap_or_default())
    } else if edit {
        let paths: Vec<&str> = field("file_path")
            .or_else(|| field("notebook_path"))
            .into_iter()
            .collect();
        approval::edit("Claude", &paths)
    } else {
        let name = display_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(tool);
        approval::tool("Claude", name, description)
    })
}

const APPROVAL_DENIED: &str = "The user did not allow this.";

pub struct ClaudeHarness {
    launch: crate::LaunchOverrides,
    /// Grace between the interrupt control request and SIGTERM.
    interrupt_grace: Duration,
    kill_grace: Duration,
    /// Command discovery cache: only a successful probe is cached, so a
    /// broken CLI retries on the next picker open (ACP-harness parity).
    initialize: discovery::InitializeCache,
    models_cache: crate::catalog::Catalog,
    workspace_commands: crate::skills::CommandDiscovery,
}

impl Default for ClaudeHarness {
    fn default() -> Self {
        Self {
            launch: crate::LaunchOverrides::default(),
            interrupt_grace: Duration::from_secs(2),
            kill_grace: Duration::from_secs(3),
            initialize: discovery::InitializeCache::default(),
            models_cache: crate::catalog::Catalog::default(),
            workspace_commands: crate::skills::CommandDiscovery::default(),
        }
    }
}

impl ClaudeHarness {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_executable(mut self, path: impl Into<PathBuf>) -> Self {
        self.launch.executable = Some(path.into());
        self
    }

    pub fn with_launch(mut self, launch: crate::LaunchOverrides) -> Self {
        self.launch = launch;
        self
    }

    fn config_dir(&self) -> PathBuf {
        self.launch.home_or(
            "CLAUDE_CONFIG_DIR",
            crate::executable::home_or_current_dir().join(".claude"),
        )
    }

    /// Tune the interrupt→SIGTERM→SIGKILL escalation timing.
    pub fn with_graces(mut self, interrupt_grace: Duration, kill_grace: Duration) -> Self {
        self.interrupt_grace = interrupt_grace;
        self.kill_grace = kill_grace;
        self
    }

    /// Skill names for the `$name` rewrite. The probe runs only when the
    /// prompt carries a `$` at all, so an ordinary first turn never waits on
    /// it; the initialize response it reads is cached.
    async fn skill_names(&self, prompt: &str) -> Vec<String> {
        if !prompt.contains('$') {
            return Vec::new();
        }
        match self.commands().await {
            Ok(commands) => commands
                .into_iter()
                .filter(|command| command.kind == SlashCommandKind::Skill)
                .map(|command| command.name)
                .collect(),
            Err(error) => {
                tracing::debug!(%error, "skill probe failed; `$` mentions sent as typed");
                Vec::new()
            }
        }
    }

    fn resolve_executable(&self) -> Result<PathBuf, HarnessError> {
        Self::resolve_executable_for(self.launch.executable.as_deref())
    }

    fn resolve_executable_for(override_path: Option<&std::path::Path>) -> Result<PathBuf, HarnessError> {
        if let Some(p) = override_path {
            return crate::executable::validate_native_override(p);
        }
        if let Some(p) = std::env::var_os("CLAUDE_CODE_EXECUTABLE")
            && !p.is_empty()
        {
            return crate::executable::validate_native_override(&PathBuf::from(p));
        }
        resolve_claude_executable().ok_or_else(|| {
            HarnessError::NotInstalled(
                "claude (searched PATH, the login shell's PATH, ~/.claude/local, \
                 ~/.local/bin, /opt/homebrew/bin, /usr/local/bin, and \
                 fnm/nvm/volta/pnpm/bun install dirs; Windows also checks USERPROFILE \
                 and explicit NVM_SYMLINK/VOLTA_HOME/PNPM_HOME; set \
                 CLAUDE_CODE_EXECUTABLE to override)"
                    .into(),
            )
        })
    }

    /// The configuration arguments a run launches with — everything the
    /// process bakes in at spawn except the session to resume. Two requests
    /// with equal arguments (and cwd) are the same runtime.
    fn launch_args(request: &RunRequest, hook: Option<&str>, code_mode: bool) -> Vec<String> {
        let mut args: Vec<String> = [
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Newer Claude models emit no readable thinking text unless a
            // summary is asked for (raw reasoning stays provider-private).
            "--thinking-display",
            "summarized",
            "--permission-prompt-tool",
            "stdio",
            // Echo each prompt back with its transcript uuid — the anchor a
            // later rewind or fork cuts at.
            "--replay-user-messages",
        ]
        .map(str::to_owned)
        .into();
        if let Some(model) = model_arg(request) {
            args.push("--model".into());
            args.push(model);
        }
        if let Some(effort) = to_effort(request.reasoning, request.model.as_deref()) {
            args.extend(["--effort".into(), effort.into()]);
        }
        // Full access allows each `can_use_tool` itself: `bypassPermissions` is refused under a managed disableBypassPermissionsMode.
        args.extend(["--permission-mode".into(), permission_mode(request).into()]);
        let mut settings = serde_json::Map::new();
        if option_is_on(&request.model_options, "fastMode") {
            settings.insert("fastMode".into(), Value::Bool(true));
        }
        if option_is_on(&request.model_options, "thinking") {
            settings.insert("alwaysThinkingEnabled".into(), Value::Bool(true));
        }
        if request.reasoning == Some(ReasoningLevel::Ultracode) {
            settings.insert("ultracode".into(), Value::Bool(true));
        }
        if let Some(window) = auto_compact_window(request) {
            settings.insert("autoCompactWindow".into(), Value::from(window));
        }
        if let Some(command) = hook {
            settings.insert(
                "hooks".into(),
                serde_json::json!({
                    "PreCompact": [{
                        "hooks": [{ "type": "command", "command": command }],
                    }],
                    "SessionStart": [{
                        "matcher": "compact",
                        "hooks": [{ "type": "command", "command": command }],
                    }],
                }),
            );
        }
        if code_mode {
            settings.insert("env".into(), code_mode_env());
        }
        if !settings.is_empty() {
            args.push("--settings".into());
            args.push(Value::Object(settings).to_string());
        }
        let mut disallowed = request.disabled_tools.clone();
        // Delegation goes through Zeron chats only. A bare tool name
        // "removes the matching tools from Claude's context"
        // (https://code.claude.com/docs/en/cli-reference), so the model
        // never calls them: a call refused at run time would stay
        // running (#893). The model calls the spawn tool `Agent`, the
        // init frame lists it as `Task`, and `Workflow` runs agents of
        // its own; with the rule, the init frame lists neither `Task`
        // nor `Workflow` (live-verified 2.1.310).
        if request.disable_native_subagents
            || request
                .mcp
                .as_ref()
                .is_some_and(zeron_proto::McpServer::side_chats_only)
        {
            for tool in ["Agent", "Task", "Workflow"] {
                if !disallowed.iter().any(|t| t == tool) {
                    disallowed.push(tool.to_owned());
                }
            }
        }
        if !disallowed.is_empty() {
            args.push("--disallowedTools".into());
            args.push(disallowed.join(","));
        }
        args
    }

    fn lock_dir(&self) -> PathBuf {
        refresh_lock::config_dir_for(&launch_env(&self.launch, &Default::default()))
    }

    fn launcher(&self, exe: &std::path::Path) -> Launcher {
        Launcher {
            exe: exe.to_owned(),
            overrides: self.launch.clone(),
            hook: None,
            one_shot: None,
            prompt_suggestions: false,
            code_mode_headless: false,
        }
    }

    async fn resolve_cacheable_key(&self) -> Result<[u8; 32], HarnessError> {
        self.resolve_model_context(Duration::from_millis(1500))
            .await?
            .filter(|c| c.cacheable)
            .map(|c| c.key())
            .ok_or_else(|| {
                HarnessError::Protocol(
                    "Harness credentials changed during model discovery; retry".into(),
                )
            })
    }

    async fn uncached_model_catalog(
        &self,
        cli: Option<String>,
    ) -> Result<crate::ModelCatalog, HarnessError> {
        let cli = match cli {
            Some(cli) => Some(cli),
            None => {
                let executable = self.launch.executable.clone();
                tokio::task::spawn_blocking(move || {
                    let exe = Self::resolve_executable_for(executable.as_deref())?;
                    Ok::<Option<String>, HarnessError>(
                        crate::executable::binary_version(&exe).map(|v| v.to_string()),
                    )
                })
                .await
                .map_err(|err| {
                    HarnessError::Protocol(format!("model discovery task failed: {err}"))
                })??
            }
        };
        let response = tokio::time::timeout(Duration::from_secs(35), self.probe_initialize(None))
            .await
            .map_err(|_| {
                HarnessError::from(crate::CatalogFailure {
                    code: crate::CatalogFailureCode::Timeout,
                    message: "Harness model discovery timed out".into(),
                })
            })??;
        let models = catalog::with_discovered_models_for(
            catalog::configured_models(&self.config_dir()),
            &response,
            cli.as_deref(),
        )?;
        Ok(crate::ModelCatalog {
            models,
            source: "live",
        })
    }

    async fn initialize_for(&self, ctx: &crate::ModelContext) -> Result<Value, HarnessError> {
        if !ctx.cacheable {
            return self.probe_initialize(None).await;
        }
        self.initialize
            .get_async(
                ctx.key(),
                || self.resolve_cacheable_key(),
                || self.probe_initialize(None),
            )
            .await
    }

    async fn initialize(&self) -> Result<Value, HarnessError> {
        let Some(ctx) = self
            .resolve_model_context(Duration::from_millis(1500))
            .await?
        else {
            return self.probe_initialize(None).await;
        };
        self.initialize_for(&ctx).await
    }

    async fn discover_commands(
        &self,
        cwd: Option<&std::path::Path>,
    ) -> Result<Vec<SlashCommand>, HarnessError> {
        let response = match cwd {
            Some(cwd) => self.probe_initialize(Some(cwd)).await?,
            None => self.initialize().await?,
        };
        Ok(parse_initialize_commands(&response))
    }

    async fn probe_initialize(&self, cwd: Option<&std::path::Path>) -> Result<Value, HarnessError> {
        self.probe_control(cwd, "initialize").await
    }

    async fn probe_control(
        &self,
        cwd: Option<&std::path::Path>,
        subtype: &str,
    ) -> Result<Value, HarnessError> {
        let exe = self.resolve_executable()?;
        let mut cmd = Command::new(&exe);
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        crate::process::owned::configure(&mut cmd);
        crate::compose_child_path(&mut cmd, &exe);
        self.launch.apply(&mut cmd, Some("CLAUDE_CONFIG_DIR"));
        cmd.args([
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--settings",
            r#"{"disableAllHooks":true}"#,
        ]);
        cmd.args(&self.launch.args);
        // Nor may it attach to (or install into) a running IDE.
        cmd.env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
            .env("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1");
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = crate::process::spawn_agent(&mut cmd).map_err(|e| {
            crate::executable::spawn_error(e, cwd, || crate::executable::binary_hint(&exe))
        })?;
        let stdio = (child.stdin.take(), child.stdout.take());
        let stderr_tail = crate::StderrTail::default();
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(read_stderr(stderr, stderr_tail.clone()));
        }
        let mut child = Child::new(child);
        let (Some(mut stdin), Some(stdout)) = stdio else {
            refresh_lock::settle(&self.lock_dir(), refresh_lock::SETTLE_MAX).await;
            child.shutdown(self.kill_grace).await;
            return Err(HarnessError::Protocol("claude child has no stdio".into()));
        };
        const PROBE_ID: &str = "zeron-command-probe";
        let discovery = async {
            let request = serde_json::json!({
                "type": "control_request",
                "request_id": PROBE_ID,
                "request": { "subtype": subtype },
            });
            let sent = match stdin.write_all(format!("{request}\n").as_bytes()).await {
                Ok(()) => stdin.flush().await,
                Err(error) => Err(error),
            };
            if let Err(error) = sent {
                tracing::debug!(
                    target: "zeron_harness::claude",
                    %error,
                    "initialize request not delivered to the discovery probe"
                );
            }
            let mut lines = crate::lossy_lines::lossy_lines(stdout);
            while let Some(line) = lines.next_line().await.map_err(HarnessError::Io)? {
                let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if frame.get("type").and_then(Value::as_str) != Some("control_response") {
                    continue;
                }
                let response = frame.get("response").cloned().unwrap_or(Value::Null);
                if response.get("request_id").and_then(Value::as_str) != Some(PROBE_ID) {
                    continue;
                }
                if response.get("subtype").and_then(Value::as_str) == Some("error") {
                    let msg = response
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{subtype} control request failed"));
                    return Err(HarnessError::Protocol(msg));
                }
                return Ok(Some(response));
            }
            Ok(None)
        };
        let result = tokio::time::timeout(PROBE_TIMEOUT, discovery).await;
        let result = match result {
            Ok(Ok(Some(response))) => Ok(response),
            Ok(Ok(None)) => {
                let status = tokio::time::timeout(Duration::from_millis(200), child.wait())
                    .await
                    .ok()
                    .and_then(Result::ok);
                stderr_tail.wait_closed().await;
                Err(HarnessError::Protocol(format!(
                    "{} before answering the {subtype} control request",
                    crate::crash_message("claude", status, &stderr_tail)
                )))
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(HarnessError::Protocol(probe_timeout_message(
                subtype,
                stderr_tail.snapshot(),
            ))),
        };
        let kill_grace = self.kill_grace;
        let lock_dir = self.lock_dir();
        tokio::spawn(async move {
            refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
            drop(stdin);
            child.shutdown(kill_grace).await;
        });
        result
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(25);

/// The discovery probe's timeout, with what the CLI printed (redacted).
fn probe_timeout_message(subtype: &str, stderr: Option<String>) -> String {
    let timed_out = format!(
        "Claude {subtype} timed out after {}s",
        PROBE_TIMEOUT.as_secs()
    );
    match stderr {
        Some(tail) => format!("{timed_out}: {}", crate::redact_secrets(&tail)),
        None => timed_out,
    }
}

/// `commands` out of an `initialize` control_response payload
/// (`response.response.commands`: name / description / argumentHint /
/// builtin). Entries without `builtin: true` are skills and user commands.
fn parse_initialize_commands(response: &Value) -> Vec<SlashCommand> {
    response
        .get("response")
        .and_then(|r| r.get("commands"))
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|c| {
            let name = c.get("name").and_then(Value::as_str)?.trim();
            if name.is_empty() {
                return None;
            }
            Some(SlashCommand {
                name: name.to_owned(),
                description: c
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                input_hint: c
                    .get("argumentHint")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|h| !h.is_empty())
                    .map(str::to_owned),
                kind: if c.get("builtin").and_then(Value::as_bool) == Some(true) {
                    SlashCommandKind::BuiltIn
                } else {
                    SlashCommandKind::Skill
                },
            })
        })
        .collect()
}

#[async_trait]
impl Harness for ClaudeHarness {
    fn id(&self) -> HarnessId {
        HarnessId::ClaudeCode
    }
    fn wakes_on_background(&self) -> bool {
        true
    }
    fn configured_mcp_servers(&self, request: &RunRequest) -> Vec<crate::process::KnownServer> {
        if request.zeron_mcp_only {
            return Vec::new();
        }
        let cwd = if request.cwd.is_empty() {
            std::env::current_dir().unwrap_or_default()
        } else {
            PathBuf::from(&request.cwd)
        };
        configured_mcp_servers(&request.env, &cwd)
    }
    fn stops_when_idle(&self) -> bool {
        reports_background(
            self.executable_path()
                .and_then(|path| crate::executable::binary_version(&path))
                .as_ref(),
        )
    }
    fn display_name(&self) -> &str {
        "Claude Code"
    }
    fn supports_steering(&self) -> bool {
        true
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::StepBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[
            ReasoningLevel::Low,
            ReasoningLevel::Medium,
            ReasoningLevel::High,
            ReasoningLevel::XHigh,
            ReasoningLevel::Max,
        ]
    }
    fn installed(&self) -> bool {
        self.resolve_executable().is_ok()
    }
    fn executable_path(&self) -> Option<PathBuf> {
        self.resolve_executable().ok()
    }
    fn deterministic_turn_end(&self) -> bool {
        true
    }
    /// The CLI compacts itself: `/compact` as prompt text, answered with a
    /// `system`/`compact_boundary` frame.
    fn branching(&self) -> bool {
        true
    }

    fn compaction(&self) -> Compaction {
        Compaction::SlashText("/compact".into())
    }
    /// The `interrupt` control request ends the turn and the CLI keeps
    /// reading stdin; background agents and shells run on.
    fn stops_turn_in_place(&self) -> bool {
        true
    }
    fn compacts_in_place(&self) -> bool {
        true
    }
    /// A steer during an open tool call: the `interrupt` control request
    /// stops the foreground call (a running Bash is killed) and the CLI keeps
    /// its background shells and agents (`perTaskStopAffordance`). A foreground
    /// subagent would die with it, so the driver reports one
    /// ([`crate::TurnControl::awaits_subagent`]) and nothing is stopped.
    fn steer_stops_tool(&self) -> bool {
        true
    }
    fn compaction_summary(&self, session_id: &str, pre_tokens: u64) -> Option<String> {
        normalize::compact_summary(
            &config_root(&launch_env(&self.launch, &Default::default())),
            session_id,
            pre_tokens,
        )
    }
    /// Same launch arguments and cwd. The CLI ignores the sandbox level, and
    /// option spellings that launch the same flags are the same runtime.
    fn same_runtime(&self, live: &RunRequest, next: &RunRequest) -> bool {
        self.reconfigures_in_place(live, next)
            && Self::launch_args(live, None, false) == Self::launch_args(next, None, false)
            && live.system_instructions == next.system_instructions
            && live.disable_native_subagents == next.disable_native_subagents
    }
    /// Model, context window, effort, fast mode, thinking, ultracode and
    /// plan mode all change on the live process (`set_model`,
    /// `apply_flag_settings`, `set_permission_mode`). The directory, the
    /// access mode, the computer grant, a fork or branch cut, the 200K
    /// env switch, the auto-compact window and the disallowed tools it
    /// launched with need a new one, and so does entering plan mode: the
    /// prompt follows the switch on stdin, so a switch the CLI refused would
    /// run it with less asked than chosen.
    fn reconfigures_in_place(&self, live: &RunRequest, next: &RunRequest) -> bool {
        live.cwd == next.cwd
            && live.auto_approve == next.auto_approve
            && live.access == next.access
            && live.computer_control == next.computer_control
            && (next.forked_at.is_none() || next.forked_at == live.forked_at)
            && (next.branch.is_none() || next.branch == live.branch)
            && disables_1m_context(live) == disables_1m_context(next)
            && auto_compact_window(live) == auto_compact_window(next)
            && live.disabled_tools == next.disabled_tools
            && live.zeron_mcp_only == next.zeron_mcp_only
            && strictness(permission_mode(next)) <= strictness(permission_mode(live))
    }
    fn access_modes(&self) -> &[AccessMode] {
        &AccessMode::ALL
    }
    fn supports_plan(&self) -> bool {
        true
    }
    fn launch_reads_instructions(&self) -> bool {
        true
    }

    fn model_context(&self) -> Result<Option<crate::ModelContext>, HarnessError> {
        crate::model_context::context_opt(
            self.id(),
            &self.resolve_executable()?,
            &[],
            &self.launch,
        )
    }
    async fn resolve_model_context(
        &self,
        budget: Duration,
    ) -> Result<Option<crate::ModelContext>, HarnessError> {
        let id = self.id();
        let launch = self.launch.clone();
        tokio::task::spawn_blocking(move || {
            let exe = Self::resolve_executable_for(launch.executable.as_deref())?;
            crate::model_context::context_opt_with_budget(id, &exe, &[], &launch, budget)
        })
        .await
        .map_err(|err| HarnessError::Protocol(format!("model context task failed: {err}")))?
    }
    fn fallback_models(&self) -> Vec<Model> {
        let cli = self
            .resolve_executable()
            .ok()
            .and_then(|p| crate::executable::binary_version(&p).map(|v| v.to_string()));
        catalog::fallback_models(&self.config_dir(), cli.as_deref())
    }
    async fn model_catalog(&self, force: bool) -> Result<crate::ModelCatalog, HarnessError> {
        self.model_catalog_with_context(force, None).await
    }
    async fn model_catalog_uncached(&self) -> Result<crate::ModelCatalog, HarnessError> {
        self.uncached_model_catalog(None).await
    }
    async fn model_catalog_with_context(
        &self,
        force: bool,
        initial_context: Option<&crate::ModelContext>,
    ) -> Result<crate::ModelCatalog, HarnessError> {
        let ctx = match initial_context {
            Some(ctx) => ctx.clone(),
            None => match self
                .resolve_model_context(Duration::from_millis(1500))
                .await?
            {
                Some(ctx) => ctx,
                None => return self.uncached_model_catalog(None).await,
            },
        };
        if !ctx.cacheable {
            return self.uncached_model_catalog(ctx.binary_version.clone()).await;
        }
        ctx.log();
        let cli = ctx.binary_version.clone();
        self.models_cache
            .get_with_timeout_async(
                force,
                Duration::from_secs(35),
                ctx.key(),
                || self.resolve_cacheable_key(),
                || async {
                    let response = self.initialize_for(&ctx).await?;
                    catalog::with_discovered_models_for(
                        catalog::configured_models(&self.config_dir()),
                        &response,
                        cli.as_deref(),
                    )
                },
            )
            .await
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        self.resolve_executable()?;
        match self.model_catalog(false).await {
            Ok(catalog) => Ok(catalog.models),
            Err(error) => {
                tracing::warn!(%error, source = "static", "Claude model discovery failed");
                Ok(self.fallback_models())
            }
        }
    }

    async fn skills(
        &self,
        cwd: &std::path::Path,
    ) -> Result<Option<Vec<zeron_proto::invocation::Skill>>, HarnessError> {
        let (skills, commands) = tokio::try_join!(
            crate::skills::discover(self.id(), cwd, &self.launch),
            self.workspace_commands
                .get(cwd, self.discover_commands(Some(cwd)))
        )?;
        Ok(Some(
            skills
                .into_iter()
                .filter_map(|mut skill| {
                    if crate::skills::is_shared_skill(&skill.path) {
                        Some(skill)
                    } else if zeron_proto::invocation::valid_skill_command_name(&skill.name)
                        && commands.iter().any(|command| command.name == skill.name)
                    {
                        skill.command = Some(zeron_proto::invocation::SkillCommand {
                            name: skill.name.clone(),
                            harness: self.id(),
                        });
                        Some(skill)
                    } else {
                        None
                    }
                })
                .collect(),
        ))
    }

    async fn tool_inventory(
        &self,
        cwd: &std::path::Path,
    ) -> Result<zeron_proto::tools::HarnessToolInventory, HarnessError> {
        let status = self.probe_control(Some(cwd), "mcp_status").await?;
        Ok(zeron_proto::tools::HarnessToolInventory {
            builtin: catalog::builtin_tool_groups(),
            mcp_servers: mcp_servers_of(&status),
        })
    }
    async fn commands(&self) -> Result<Vec<SlashCommand>, HarnessError> {
        self.discover_commands(None).await
    }

    async fn claude_config(
        &self,
        cwd: &std::path::Path,
        env: &std::collections::BTreeMap<String, String>,
    ) -> Result<zeron_proto::claude_config::ClaudeConfigSnapshot, HarnessError> {
        Ok(local::read_config(self, cwd, env))
    }

    fn claude_settings_file(
        &self,
        env: &std::collections::BTreeMap<String, String>,
    ) -> Option<PathBuf> {
        Some(user_settings(&self.launch, env))
    }

    async fn local_command(
        &self,
        request: &RunRequest,
        command: &str,
        connect_mcp: bool,
    ) -> Result<zeron_proto::claude_config::LocalCommandOutput, HarnessError> {
        local::run(self, request, command, connect_mcp).await
    }

    async fn commands_for(&self, cwd: &std::path::Path) -> Result<Vec<SlashCommand>, HarnessError> {
        self.workspace_commands
            .get(cwd, self.discover_commands(Some(cwd)))
            .await
    }

    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.run_with_mode(request, controls, None).await
    }

    async fn run_one_shot(
        &self,
        request: RunRequest,
        controls: RunControls,
        instructions: &'static str,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.run_with_mode(
            crate::one_shot_request(request),
            controls,
            Some(instructions),
        )
        .await
    }
}

impl ClaudeHarness {
    async fn run_with_mode(
        &self,
        mut request: RunRequest,
        controls: RunControls,
        one_shot: Option<&'static str>,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let title_only = one_shot.is_some();
        let exe = self.resolve_executable()?;
        let mut launcher = self.launcher(&exe);
        launcher.hook = controls
            .hook_command
            .clone()
            .filter(|_| one_shot.is_none());
        launcher.one_shot = one_shot;
        launcher.prompt_suggestions = one_shot.is_none() && controls.turn.prompt_suggestions() && {
            let exe = exe.clone();
            tokio::task::spawn_blocking(move || suggests_prompts(&exe))
                .await
                .unwrap_or(false)
        };
        launcher.code_mode_headless = one_shot.is_none() && request.code_mode && {
            let exe = exe.clone();
            tokio::task::spawn_blocking(move || {
                runs_code_mode_headless(crate::executable::binary_version(&exe).as_ref())
            })
            .await
            .unwrap_or(false)
        };
        // A session whose transcript holds no conversation cannot be
        // resumed: the CLI says so and exits, every time. Start fresh
        // instead — the chat's history is gone either way, and the user is
        // told. A transcript not found here is still resumed: the CLI may
        // keep it elsewhere, and says so when it does not.
        let mut notice = None;
        let mut normalizer = match request.resume.clone() {
            Some(session_id) => {
                let (normalizer, transcript) =
                    Normalizer::for_resume(&config_root(&launcher.env(&request)), &session_id)
                        .await;
                if transcript == Transcript::Empty {
                    tracing::info!(
                        target: "zeron_harness::claude",
                        %session_id,
                        "no conversation to resume; starting a new session"
                    );
                    request.resume = None;
                    notice = Some(SESSION_LOST.to_owned());
                }
                normalizer
            }
            None => Normalizer::new(),
        };
        if launcher.code_mode(&request) {
            normalizer.code_mode.root = Some(config_root(&launcher.env(&request)));
            if let Some(session_id) = &request.resume {
                normalizer.code_mode.skip_to_end(session_id);
            }
        }
        let Runtime {
            child,
            stdout_lines,
            mut stdin,
            stderr_tail,
            mcp_config,
        } = launcher.launch(&request)?;
        // The host looks at what this process runs before stopping it idle.
        controls.turn.set_agent_pid(child.id());
        controls.turn.set_agent_ids(normalizer.agent_ids());

        let lock_dir = refresh_lock::config_dir_for(&launcher.env(&request));
        if !title_only {
            let after_tool = controls.turn.note_after_tool.is_some();
            stdin.line(wire::initialize_request_line(
                "zeron_initialize",
                after_tool,
            ));
        }

        let images = load_image_blocks(&request.attachments).await;
        let skills = if title_only {
            Vec::new()
        } else {
            self.skill_names(&request.prompt).await
        };
        let clear_goal_first = !title_only && controls.turn.take_goal_clear();
        if clear_goal_first {
            stdin.line(wire::user_message_line("/goal clear"));
        }
        let first_command = uuid::Uuid::new_v4().to_string();
        let first = wire::prompt_line(
            &apply_ultrathink(
                request.reasoning,
                &crate::skill_mentions_as_slash(&request.prompt, &skills),
            ),
            &first_command,
            &images,
        );
        stdin.line(first);

        let (event_tx, event_rx) = mpsc::channel::<Result<AgentEvent, HarnessError>>(256);
        if let Some(message) = notice {
            let _ = event_tx.try_send(Ok(AgentEvent::Error { message }));
        }
        tokio::spawn(run_session(Session {
            normalizer,
            title_only,
            launcher,
            launched: request.clone(),
            child,
            stdout_lines,
            first_command,
            clear_goal_first,
            stdin,
            event_tx,
            controls,
            config: request,
            skills,
            interrupt_grace: self.interrupt_grace,
            kill_grace: self.kill_grace,
            lock_dir,
            stderr_tail,
            mcp_config,
        }));

        Ok(futures::stream::unfold(event_rx, |mut rx| async move {
            rx.recv().await.map(|ev| (ev, rx))
        })
        .boxed())
    }
}

async fn read_stderr(stderr: impl tokio::io::AsyncRead + Unpin, tail: crate::StderrTail) {
    let mut lines = crate::lossy_lines::lossy_lines(stderr);
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::debug!(target: "zeron_harness::claude", "stderr: {line}");
        tail.push(&line);
    }
    tail.close();
}

/// Kept so a session the CLI cannot restore relaunches fresh with the same flags.
struct Launcher {
    exe: PathBuf,
    overrides: crate::LaunchOverrides,
    hook: Option<String>,
    one_shot: Option<&'static str>,
    prompt_suggestions: bool,
    code_mode_headless: bool,
}

impl Launcher {
    fn env(&self, request: &RunRequest) -> std::collections::BTreeMap<String, String> {
        launch_env(&self.overrides, &request.env)
    }

    fn code_mode(&self, request: &RunRequest) -> bool {
        if self.one_shot.is_some() {
            return false;
        }
        match &request.resume {
            Some(session_id) => {
                normalize::started_in_code_mode(&config_root(&self.env(request)), session_id)
            }
            None => request.code_mode && self.code_mode_headless,
        }
    }

    #[cfg(test)]
    fn command(&self, request: &RunRequest) -> Command {
        self.command_with_config(request).0
    }

    fn command_with_config(
        &self,
        request: &RunRequest,
    ) -> (Command, Option<crate::scratch::ScratchDir>) {
        let mut mcp_config = None;
        let exe = &self.exe;
        let mut cmd = Command::new(exe);
        // Its own process group, so teardown reaches the MCP servers and
        // tools it started; and no inherited Claude Code session markers.
        crate::process::owned::configure(&mut cmd);
        crate::compose_child_path(&mut cmd, exe);
        // The variable, not `--forward-subagent-text`: a CLI older than 2.1.211 exits on the flag.
        cmd.env("CLAUDE_CODE_FORWARD_SUBAGENT_TEXT", "1");
        // No session title of the CLI's own: Zeron titles chats itself, and the
        // CLI's titling is one more Haiku request on every new session.
        cmd.env("CLAUDE_CODE_DISABLE_TERMINAL_TITLE", "1");
        // The app can inherit these from the shell that launched it, and they override every chat's own pick.
        for var in [
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
            "CLAUDE_CODE_DISABLE_1M_CONTEXT",
        ] {
            cmd.env_remove(var);
        }
        self.overrides.apply(&mut cmd, Some("CLAUDE_CONFIG_DIR"));
        // Host-resolved environment (a Cloud device's `ANTHROPIC_API_KEY`
        // from the user's own key, `GH_TOKEN`, …). Never a Claude.ai
        // subscription token: those stay inside the CLI's own login.
        crate::apply_run_env(&mut cmd, &request.env);
        if request.env.contains_key("ANTHROPIC_API_KEY") && request.env.contains_key("ANTHROPIC_BASE_URL") {
            cmd.env_remove("ANTHROPIC_AUTH_TOKEN");
            cmd.env_remove("CLAUDE_CODE_OAUTH_TOKEN");
        }
        let code_mode = self.code_mode(request);
        if code_mode {
            cmd.env_remove("CLAUDE_CODE_ENTRYPOINT");
        }
        cmd.args(ClaudeHarness::launch_args(
            request,
            self.hook.as_deref(),
            code_mode,
        ));
        if self.prompt_suggestions {
            cmd.arg("--prompt-suggestions=true");
        }
        cmd.args(&self.overrides.args);
        // File checkpoints are only recorded for sessions that ran with this
        // set; a chat that never had it can never restore code later.
        cmd.env("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true");
        if disables_1m_context(request) {
            cmd.env("CLAUDE_CODE_DISABLE_1M_CONTEXT", "1");
        }
        if let Some(resume) = &request.resume {
            cmd.arg(format!("--resume={resume}"));
            // Naming the source's id, or no id, also skips copying file checkpoints (CLI 2.1.280).
            if let Some(forked_at) = &request.forked_at {
                let session = match &request.branch {
                    Some(_) => {
                        let minted = uuid::Uuid::new_v4().to_string();
                        cmd.args(["--session-id", &minted]);
                        minted
                    }
                    None => resume.clone(),
                };
                cmd.env(
                    "CLAUDE_CODE_RESUME_SOURCE_ALIVE",
                    format!("{session}|{forked_at}"),
                );
            }
            // A branch runs on a COPY of the resumed session cut at the kept
            // reply; `--resume-drops-turn` names the discarded prompt so the
            // CLI accepts a cut that spans its own bookkeeping frames. Both
            // are print-mode flags absent from `--help` (SDK `resumeSessionAt`
            // / `resumeDropsTurn`, 2.1.223+).
            if let Some(branch) = &request.branch {
                cmd.arg("--fork-session");
                if let Some(keep) = &branch.keep {
                    cmd.arg(format!("--resume-session-at={keep}"));
                }
                if let Some(drop) = &branch.drop {
                    cmd.arg(format!("--resume-drops-turn={drop}"));
                }
            }
        }
        if let Some(instructions) = self.one_shot {
            cmd.args([
                "--system-prompt",
                instructions,
                "--tools",
                "",
                "--mcp-config",
                "{\"mcpServers\":{}}",
                "--setting-sources",
                "",
            ]);
            if !managed_mcp_config() {
                cmd.arg("--strict-mcp-config");
            }
        } else {
            // Zeron's own server (and the plugins' native ones) ride beside
            // the user's configured servers (no `--strict-mcp-config`): the
            // CLI merges an inline JSON config with settings-sourced ones.
            // A config with a run's MCP token goes in an owner-only file:
            // inline JSON would sit on the command line.
            let config =
                mcp_config_args(request.mcp.as_ref(), &request.extra_mcp, private_mcp_config);
            cmd.args(&config.args);
            mcp_config = config.dir;
            if request.mcp.is_some() && !config.zeron_left_out {
                // The CLI cuts MCP calls at 5 min by default; 30 min is its cap (2.1.274).
                cmd.env("MCP_TOOL_TIMEOUT", "1800000");
            }
            // Only Zeron's MCP servers: the CLI loads those from
            // `--mcp-config` alone, its user's and project's servers, its
            // plugins' and claude.ai's connectors left out (its skills and
            // slash commands stay: live-checked on 2.1.325). An admin's
            // managed MCP config refuses the flag, so then only the
            // connectors go, which the environment switch also covers.
            if request.zeron_mcp_only {
                if !managed_mcp_config() {
                    // `--strict-mcp-config` expects an explicit `--mcp-config`;
                    // in CLI-first mode (`mcp: None`, `extra_mcp: []`) pass an
                    // empty server table just like a one-shot.
                    if config.args.is_empty() {
                        cmd.args(["--mcp-config", "{\"mcpServers\":{}}"]);
                    }
                    cmd.arg("--strict-mcp-config");
                }
                cmd.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false");
            }
            // Host-stamped developer/CLI instructions (including background-wait
            // and side-chats-only guidance when enabled). Falls back to the
            // legacy `WAIT_ON_BACKGROUND_NOTE` when only `request.mcp` carries
            // `waits_on_background` (legacy MCP mode / unit tests).
            if let Some(instr) = request
                .system_instructions
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                cmd.args(["--append-system-prompt", instr]);
            } else if !config.zeron_left_out
                && request
                    .mcp
                    .as_ref()
                    .is_some_and(zeron_proto::McpServer::waits_on_background)
            {
                cmd.args(["--append-system-prompt", zeron_proto::McpServer::WAIT_ON_BACKGROUND_NOTE]);
            }
        }
        if !request.cwd.is_empty() {
            cmd.current_dir(&request.cwd);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        (cmd, mcp_config)
    }

    /// Start one CLI process for a run, with its stdio wired up.
    fn launch(&self, request: &RunRequest) -> Result<Runtime, HarnessError> {
        let (mut command, mcp_config) = self.command_with_config(request);
        let mut child = crate::process::spawn_agent(&mut command).map_err(|e| {
            let cwd = (!request.cwd.is_empty()).then(|| std::path::Path::new(&request.cwd));
            crate::executable::spawn_error(e, cwd, || crate::executable::binary_hint(&self.exe))
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let child = Child::new(child);
        let stdin =
            stdin.ok_or_else(|| HarnessError::Protocol("claude child has no stdin".into()))?;
        let stdout =
            stdout.ok_or_else(|| HarnessError::Protocol("claude child has no stdout".into()))?;
        let stderr_tail = crate::StderrTail::default();
        if let Some(stderr) = stderr {
            tokio::spawn(read_stderr(stderr, stderr_tail.clone()));
        }
        Ok(Runtime {
            child,
            stdout_lines: crate::lossy_lines::lossy_lines(stdout),
            stdin: Stdin::new(
                stdin,
                request.resume.is_some(),
                refresh_lock::config_dir_for(&self.env(request)),
            ),
            stderr_tail,
            mcp_config,
        })
    }
}

// An older CLI exits on the flag; 2.1.319 is the oldest seen to take it.
fn suggests_prompts(exe: &std::path::Path) -> bool {
    crate::executable::binary_version(exe)
        .is_some_and(|version| version >= semver::Version::new(2, 1, 319))
}

/// The run's env wins over the instance's, as it does on the command line.
fn launch_env(
    overrides: &crate::LaunchOverrides,
    run_env: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    let mut env = overrides.env.clone();
    if let Some(home) = &overrides.home {
        env.insert(
            "CLAUDE_CONFIG_DIR".to_owned(),
            home.to_string_lossy().into_owned(),
        );
    }
    env.extend(run_env.iter().map(|(k, v)| (k.clone(), v.clone())));
    env
}

/// One launched CLI process and its stdio.
struct Runtime {
    child: Child,
    stdout_lines: crate::lossy_lines::LossyLines<crate::process::ChildStdout>,
    stdin: Stdin,
    stderr_tail: crate::StderrTail,
    mcp_config: Option<crate::scratch::ScratchDir>,
}

struct Stdin {
    tx: mpsc::UnboundedSender<StdinMsg>,
    replay: Option<Vec<StdinMsg>>,
}

impl Stdin {
    fn new(stdin: ChildStdin, keep_for_replay: bool, lock_dir: PathBuf) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(stdin_writer(stdin, rx, lock_dir));
        Self {
            tx,
            replay: keep_for_replay.then(Vec::new),
        }
    }

    fn send(&mut self, msg: StdinMsg) -> bool {
        if let Some(replay) = &mut self.replay {
            replay.push(msg.clone());
        }
        self.tx.send(msg).is_ok()
    }

    fn line(&mut self, line: String) -> bool {
        self.send(StdinMsg::Line(line))
    }

    fn close_for_teardown(&self) {
        #[cfg(windows)]
        let _ = self.tx.send(StdinMsg::Close);
    }
}

#[derive(Clone)]
enum StdinMsg {
    Line(String),
    Close,
}

const MAX_INLINE_IMAGE_BYTES: u64 = 5 * 1024 * 1024;

fn image_media_type(path: &std::path::Path, bytes: &[u8]) -> Option<&'static str> {
    let by_ext = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("image/png"),
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        Some("gif") => Some("image/gif"),
        Some("webp") => Some("image/webp"),
        _ => None,
    };
    by_ext.or(match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    })
}

async fn load_image_blocks(paths: &[String]) -> Vec<wire::ImageBlock> {
    use base64::Engine as _;
    let mut blocks = Vec::new();
    for path in paths {
        let owned = PathBuf::from(path);
        let read = tokio::task::spawn_blocking(move || {
            crate::bounded_file::read_if_header(&owned, MAX_INLINE_IMAGE_BYTES, 12, |head| {
                if head.is_empty() {
                    return None;
                }
                image_media_type(&owned, head)
            })
            .map(|found| {
                found.map(|(media_type, bytes)| wire::ImageBlock {
                    media_type: media_type.to_string(),
                    data: base64::engine::general_purpose::STANDARD.encode(&bytes),
                })
            })
        })
        .await;
        match read {
            Ok(Ok(Some(block))) => blocks.push(block),
            Ok(Ok(None)) => {
                tracing::debug!(target: "zeron_harness::claude", %path, "attachment not an inline-supported image; path ref only");
            }
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::FileTooLarge => {
                tracing::debug!(target: "zeron_harness::claude", %path, "attachment over inline cap; path ref only");
            }
            Ok(Err(err)) => {
                tracing::warn!(target: "zeron_harness::claude", %path, error = %err, "attachment unreadable; path ref only");
            }
            Err(err) => {
                tracing::warn!(target: "zeron_harness::claude", %path, error = %err, "attachment reader task failed; path ref only");
            }
        }
    }
    blocks
}

async fn stdin_writer(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<StdinMsg>,
    lock_dir: PathBuf,
) {
    while let Some(msg) = rx.recv().await {
        match msg {
            StdinMsg::Line(line) => {
                let write = async {
                    stdin.write_all(line.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                    stdin.flush().await
                };
                if let Err(e) = write.await {
                    tracing::debug!(target: "zeron_harness::claude", "stdin write failed (tolerated): {e}");
                    return;
                }
            }
            StdinMsg::Close => {
                refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
                let _ = stdin.shutdown().await;
                return;
            }
        }
    }
}

struct Session {
    normalizer: Normalizer,
    title_only: bool,
    /// What the process was launched from, for a fresh relaunch when its
    /// session cannot be restored.
    launcher: Launcher,
    launched: RunRequest,
    child: Child,
    stdout_lines: crate::lossy_lines::LossyLines<crate::process::ChildStdout>,
    first_command: String,
    clear_goal_first: bool,
    stdin: Stdin,
    event_tx: mpsc::Sender<Result<AgentEvent, HarnessError>>,
    controls: RunControls,
    config: RunRequest,
    /// Skill names the `$name` rewrite recognizes, for steers too.
    skills: Vec<String>,
    interrupt_grace: Duration,
    kill_grace: Duration,
    lock_dir: PathBuf,
    stderr_tail: crate::StderrTail,
    mcp_config: Option<crate::scratch::ScratchDir>,
}

async fn run_session(session: Session) {
    let Session {
        normalizer: mut norm,
        title_only,
        launcher,
        launched,
        mut child,
        stdout_lines,
        first_command,
        clear_goal_first,
        mut stdin,
        event_tx,
        controls,
        mut config,
        skills,
        interrupt_grace,
        kill_grace,
        lock_dir,
        mut stderr_tail,
        mcp_config: mut _mcp_config,
    } = session;
    let RunControls {
        realtime: _,
        execution_lease: _execution_lease,
        request_input,
        mut steering,
        interrupt,
        turn,
        stop_tasks,
        ..
    } = controls;
    let mut stdout_lines = read_stdout(stdout_lines, &turn, &stdin.tx);
    let request_input = Arc::new(request_input);
    let mut stop_tasks = stop_tasks;
    let mut stop_seq: u64 = 0;

    let mut pending_steers = std::collections::VecDeque::new();
    let mut reconfigures = 0u64;
    let mut mode_switches = 0u64;
    let mut steering_open = true;
    let mut interrupted = false;
    let mut interrupt_sent = false;
    let mut turn_open = true;
    turn.set_wakes_on_background(true);
    let mut restore_fallback = launched.resume.is_some();
    let mut relaunch = false;
    const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);
    let mut pending_controls: std::collections::HashMap<
        String,
        (&'static str, Value, tokio::time::Instant),
    > = std::collections::HashMap::new();
    let mut config_unsure = false;
    let mut refused: std::collections::HashMap<&'static str, Value> =
        std::collections::HashMap::new();
    let mut cli_mode: Option<String> = None;
    const STOP_SETTLE: Duration = Duration::from_secs(3);
    let mut stops_sent = 0u64;
    let mut stopping: Option<String> = None;
    let mut stop_settle_at: Option<tokio::time::Instant> = None;
    let mut stopped_end: Option<AgentEvent> = None;
    let mut stop_done_at: Option<tokio::time::Instant> = None;
    let mut active_since_stop = false;
    let mut commands = Commands::default();
    commands.written(first_command);
    let mut held_done: Option<AgentEvent> = None;
    let mut last_frame_at = tokio::time::Instant::now();
    let mut done_after_interrupt = false;
    let mut escalation: Option<tokio::task::JoinHandle<()>> = None;
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut torn_down: Vec<crate::process::Tracked> = Vec::new();
    let claude_root = config_root(&launched.env);
    let mut tail: Option<ForkTail> = None;
    let mut shells = background::BackgroundShells::default();
    let mut task_stops_sent = 0u64;
    let mut first_lines = 0u8;
    // Written without a uuid, so the CLI reports no lifecycle and replays nothing.
    let mut hidden: std::collections::VecDeque<HiddenGoal> = std::collections::VecDeque::new();
    let mut hidden_answer: Option<Option<zeron_proto::GoalReading>> = None;
    let mut hidden_deadline: Option<tokio::time::Instant> = None;
    let mut goal_hold: Option<AgentEvent> = None;
    let mut goal_turn_failed = false;
    let mut late_answers = 0usize;
    let mut swallowed_init = false;
    let mut command_running: Option<String> = None;
    if clear_goal_first {
        hidden.push_back(HiddenGoal::Clear);
    }

    'main: loop {
        if std::mem::take(&mut relaunch) {
            let replay = stdin.replay.take().unwrap_or_default();
            if matches!(child.try_wait(), Ok(None)) {
                refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
            }
            stdin.close_for_teardown();
            child.shutdown(kill_grace).await;
            shells = background::BackgroundShells::default();
            turn.set_background_processes(Vec::new());
            turn.set_background_agents(Vec::new());
            turn.set_wake_pending(None);
            let mut fresh = launched.clone();
            fresh.resume = None;
            match launcher.launch(&fresh) {
                Ok(runtime) => {
                    child = runtime.child;
                    stdin = runtime.stdin;
                    stdout_lines = read_stdout(runtime.stdout_lines, &turn, &stdin.tx);
                    stderr_tail = runtime.stderr_tail;
                    _mcp_config = runtime.mcp_config;
                    turn.set_agent_pid(child.id());
                }
                Err(error) => {
                    let _ = event_tx.send(Err(error)).await;
                    break 'main;
                }
            }
            for msg in replay {
                if !stdin.send(msg) {
                    break;
                }
            }
            if event_tx
                .send(Ok(AgentEvent::Error {
                    message: SESSION_LOST.to_owned(),
                }))
                .await
                .is_err()
            {
                break 'main;
            }
        }
        let control_deadline = pending_controls.values().map(|(_, _, at)| *at).min();
        match norm.fork_to_follow() {
            Some(fork) if tail.as_ref().is_none_or(|t| t.chip != fork.0) => {
                tail = Some(ForkTail::new(&claude_root, fork));
            }
            Some(_) => {}
            None => tail = None,
        }
        let tail_at = tail.as_ref().and_then(ForkTail::next_read);
        tokio::select! {
            line = stdout_lines.recv() => match line {
                Some(Ok((line, _held))) => {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    last_frame_at = tokio::time::Instant::now();
                    if first_lines < 16 {
                        first_lines += 1;
                        tracing::debug!(target: "first_word", title_only, frame = %line.chars().take(60).collect::<String>(), "claude stdout");
                    }
                    let frame = match wire::parse_frame(line) {
                        Ok(frame) => frame,
                        Err(e) => {
                            tracing::debug!(target: "zeron_harness::claude", "unparseable frame (skipped): {e}");
                            continue;
                        }
                    };
                    if restore_fallback
                        && !interrupted
                        && !norm.started()
                        && let Frame::Result(result) = &frame
                        && result
                            .errors
                            .iter()
                            .any(|e| e.as_str().is_some_and(no_conversation))
                    {
                        tracing::info!(
                            target: "zeron_harness::claude",
                            session = ?launched.resume,
                            "session could not be restored; relaunching fresh"
                        );
                        restore_fallback = false;
                        relaunch = true;
                        continue;
                    }
                    match &frame {
                        Frame::CommandLifecycle(cmd) if cmd.state == "started" => {
                            command_running = Some(cmd.command_uuid.clone())
                        }
                        Frame::CommandLifecycle(cmd)
                            if Commands::is_terminal(&cmd.state)
                                && command_running.as_deref() == Some(cmd.command_uuid.as_str()) =>
                        {
                            command_running = None
                        }
                        Frame::Result(_) if hidden_answer.is_none() => command_running = None,
                        _ => {}
                    }
                    if hidden_deadline.is_none() && !hidden.is_empty() {
                        hidden_deadline = Some(tokio::time::Instant::now() + HIDDEN_GOAL_WAIT);
                    }
                    if !hidden.is_empty() || late_answers > 0 {
                        let ours = match &frame {
                            Frame::System(system) => {
                                system.subtype == "init"
                                    && command_running.is_none()
                                    && (goal_hold.is_some() || !turn_open)
                            }
                            Frame::Assistant(answer) if command_running.is_none() => {
                                match normalize::goal_answer(answer) {
                                    Some(reading)
                                        if !matches!(reading, Some(zeron_proto::GoalReading::Set { .. })) =>
                                    {
                                        hidden_answer = Some(reading);
                                        true
                                    }
                                    _ => false,
                                }
                            }
                            Frame::Result(_) => hidden_answer.is_some(),
                            _ => false,
                        };
                        if ours && matches!(frame, Frame::System(_)) {
                            swallowed_init = true;
                        }
                        if !ours
                            && swallowed_init
                            && matches!(frame, Frame::Assistant(_) | Frame::User(_) | Frame::StreamEvent(_))
                        {
                            swallowed_init = false;
                            if !turn_open {
                                turn.note_wake();
                            }
                            turn_open = true;
                        }
                        if ours && matches!(frame, Frame::Result(_)) {
                            swallowed_init = false;
                            let reading = hidden_answer.take().flatten();
                            let was = if hidden.is_empty() {
                                late_answers = late_answers.saturating_sub(1);
                                None
                            } else {
                                hidden.pop_front()
                            };
                            hidden_deadline = (!hidden.is_empty())
                                .then(|| tokio::time::Instant::now() + HIDDEN_GOAL_WAIT);
                            if let Some(mut reading) = reading {
                                // Claude Code answers "No goal set" after a goal it met and after one it dropped with a failed turn.
                                if was != Some(HiddenGoal::Clear)
                                    && matches!(reading, zeron_proto::GoalReading::Status { .. })
                                    && std::mem::take(&mut goal_turn_failed)
                                    && matches!(
                                        reading,
                                        zeron_proto::GoalReading::Status { active: false, .. }
                                    )
                                {
                                    reading = zeron_proto::GoalReading::Dropped;
                                }
                                turn.note_goal(&reading);
                                if event_tx.send(Ok(AgentEvent::Goal { reading })).await.is_err() {
                                    break 'main;
                                }
                            }
                            if was == Some(HiddenGoal::Read)
                                && let Some(done) = goal_hold.take()
                            {
                                if !interrupted && commands_waiting(&commands, &pending_steers) {
                                    held_done = Some(done);
                                } else {
                                    if event_tx.send(Ok(done)).await.is_err() {
                                        break 'main;
                                    }
                                    turn_open = false;
                                    if interrupted {
                                        done_after_interrupt = true;
                                        break 'main;
                                    }
                                }
                            }
                            continue;
                        }
                        if ours {
                            continue;
                        }
                    }
                    if let Frame::ControlResponse(response) = &frame {
                        let response = &response.response;
                        if stopping.as_deref() == Some(response.request_id.as_str()) {
                            stop_settle_at = Some(tokio::time::Instant::now() + STOP_SETTLE);
                        }
                        let error = response.error_message();
                        if let Some((what, asked, _)) = pending_controls.remove(&response.request_id) {
                            if let Some(error) = &error {
                                config_unsure = true;
                                if refused.get(what) != Some(&asked) {
                                    refused.insert(what, asked);
                                    if event_tx.send(Ok(AgentEvent::Error {
                                        message: format!("Claude could not change its {what}: {error}"),
                                    })).await.is_err() { break 'main; }
                                }
                            } else {
                                refused.remove(what);
                            }
                        } else if let Some(error) = error {
                            tracing::warn!(
                                target: "zeron_harness::claude",
                                request = %response.request_id,
                                "control request failed: {error}"
                            );
                        }
                        continue;
                    }
                    let listed = shells.observe(&frame);
                    if listed {
                        turn.set_background_processes(shells.tasks());
                    }
                    if listed || matches!(frame, Frame::User(_)) {
                        for (id, path) in shells.output_files() {
                            turn.set_background_output(&id, crate::OutputSource::File(path));
                        }
                    }
                    if let Frame::System(system) = &frame {
                        if let Some(mode) = &system.permission_mode {
                            cli_mode = Some(mode.clone());
                        }
                        match system.subtype.as_str() {
                            "background_tasks_changed" => {
                                turn.set_background(system.tasks.as_ref().map_or(0, Vec::len));
                                turn.set_background_agents(shells.awaited_agents());
                            }
                            "task_started" if system.owned_by_subagent => {
                                turn.set_background_agents(shells.awaited_agents());
                            }
                            "init" => {
                                if !turn_open {
                                    turn.note_wake();
                                }
                                turn_open = true;
                            }
                            _ => {}
                        }
                    }
                    observe_tool_execution(&frame, &turn);
                    turn.set_awaits_subagent(!shells.open_spawns().is_empty());
                    if let Frame::ControlRequest(req) = frame {
                        handle_control_request(req, title_only, &config, &request_input, &stdin.tx);
                        continue;
                    }
                    if let Frame::PromptSuggestion(text) = frame {
                        if !text.is_empty()
                            && !turn_open
                            && held_done.is_none()
                            && pending_steers.is_empty()
                            && event_tx.send(Ok(AgentEvent::PromptSuggestion { text })).await.is_err()
                        {
                            break 'main;
                        }
                        continue;
                    }
                    // Only the CLI confirms that a prompt joined its
                    // conversation — its lifecycle or its replay, whichever
                    // comes first. Writing stdin must not split ongoing text.
                    // A confirmation covers its steer and every earlier one:
                    // superseded steers are never replayed themselves. A
                    // message a turn took up (started, or replayed) also
                    // supersedes a result held for it: that result was only
                    // the boundary, and the message's turn ends with its own.
                    let (confirmed, taken_up) = match &frame {
                        Frame::CommandLifecycle(cmd) => {
                            let started = commands.lifecycle(&cmd.command_uuid, &cmd.state);
                            let confirmed = started || Commands::is_terminal(&cmd.state);
                            (confirmed.then(|| cmd.command_uuid.clone()), started)
                        }
                        Frame::User(user) if user.parent_tool_use_id.is_none() => {
                            let replayed = user.uuid.clone().filter(|id| pending_steers.contains(id));
                            let taken_up = replayed.is_some();
                            (replayed, taken_up)
                        }
                        _ => (None, false),
                    };
                    if taken_up {
                        held_done = None;
                        active_since_stop = true;
                    }
                    if let Some(at) = confirmed
                        .and_then(|id| pending_steers.iter().position(|p| *p == id))
                    {
                        for _ in 0..=at {
                            pending_steers.pop_front();
                            let (prev, next) = norm.rotate_for_steer();
                            if event_tx.send(Ok(AgentEvent::Steered {
                                assistant_message_id: Some(prev), next_assistant_message_id: Some(next),
                            })).await.is_err() { break 'main; }
                        }
                    }
                    if matches!(frame, Frame::CommandLifecycle(_))
                        && !commands.waiting()
                        && let Some(done) = held_done.take()
                    {
                        if event_tx.send(Ok(done)).await.is_err() {
                            break 'main;
                        }
                        turn_open = false;
                    }
                    if matches!(frame, Frame::Result(_))
                        && !interrupted
                        && stopping.is_none()
                        && !active_since_stop
                        && stop_done_at.is_some_and(|at| at.elapsed() < STOP_SETTLE)
                    {
                        tracing::debug!(
                            target: "zeron_harness::claude",
                            "late result of a stopped turn dropped"
                        );
                        continue;
                    }
                    if let Frame::Result(res) = &frame {
                        turn.set_wake_pending(res.queued_turn_count.map(|n| n > 0));
                    }
                    let agents = norm.agents_known();
                    let events = norm.normalize(frame, interrupted || stopping.is_some());
                    if norm.agents_known() != agents {
                        turn.set_agent_ids(norm.agent_ids());
                    }
                    // The session is the CLI's now: nothing left to replay.
                    if norm.started() {
                        restore_fallback = false;
                        stdin.replay = None;
                    }
                    for ev in events {
                        let ev = match ev {
                            AgentEvent::MemoryFolder { path, .. } => AgentEvent::MemoryFolder {
                                path,
                                config: Some(claude_root.display().to_string()),
                            },
                            ev => ev,
                        };
                        let is_done = matches!(ev, AgentEvent::Done { .. });
                        match &ev {
                            AgentEvent::Goal { reading } => {
                                turn.note_goal(reading);
                                if matches!(
                                    reading,
                                    zeron_proto::GoalReading::Set { .. }
                                        | zeron_proto::GoalReading::Check { .. }
                                ) {
                                    goal_turn_failed = false;
                                }
                            }
                            AgentEvent::Done { status: DoneStatus::Errored, .. } if turn.goal() => {
                                goal_turn_failed = true;
                            }
                            _ => {}
                        }
                        // A message queued behind a turn that just ended
                        // starts another: that result is a steer boundary,
                        // not the end of the turn.
                        let boundary = commands_waiting(&commands, &pending_steers);
                        // New content is a new turn's: its result is its own.
                        if stop_done_at.is_some()
                            && match &ev {
                                AgentEvent::TextDelta { text }
                                | AgentEvent::ReasoningDelta { text } => !text.is_empty(),
                                AgentEvent::ToolCall { .. }
                                | AgentEvent::ToolResult { .. }
                                | AgentEvent::InputRequested { .. }
                                | AgentEvent::Subagent { .. } => true,
                                _ => false,
                            }
                        {
                            active_since_stop = true;
                        }
                        if is_done && !interrupted && stopping.is_none() && boundary {
                            held_done = Some(ev);
                            continue;
                        }
                        if is_done {
                            held_done = None;
                            if stopping.take().is_some() {
                                stopped_end = None;
                                stop_done_at = Some(tokio::time::Instant::now());
                                active_since_stop = false;
                            }
                            stop_settle_at = None;
                        }
                        if is_done
                            && !interrupted
                            && !title_only
                            && steering_open
                            && goal_hold.is_none()
                            && turn.goal()
                        {
                            if !stdin.line(wire::user_message_line("/goal")) {
                                break 'main;
                            }
                            hidden.push_back(HiddenGoal::Read);
                            hidden_deadline = Some(tokio::time::Instant::now() + HIDDEN_GOAL_WAIT);
                            goal_hold = Some(ev);
                            continue;
                        }
                        if event_tx.send(Ok(ev)).await.is_err() {
                            break 'main;
                        }
                        if is_done {
                            turn_open = false;
                            if interrupted {
                                done_after_interrupt = true;
                                break 'main;
                            }
                        }
                    }
                }
                None => {
                    if restore_fallback && !interrupted && !norm.started() {
                        stderr_tail.wait_closed().await;
                        if stderr_tail.snapshot().is_some_and(|tail| no_conversation(&tail)) {
                            restore_fallback = false;
                            relaunch = true;
                            continue;
                        }
                    }
                    break 'main;
                }
                Some(Err(e)) => {
                    let _ = event_tx.send(Err(HarnessError::Io(e))).await;
                    break 'main;
                }
            },

            stop = async {
                match stop_tasks.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if stop_tasks.is_some() && !interrupted => match stop {
                Some(id) => {
                    let task = norm.agent_task_for_spawn(&id).unwrap_or(id);
                    stop_seq += 1;
                    let line = wire::stop_task_request_line(&format!("zeron-stop-{stop_seq}"), &task);
                    stdin.line(line);
                }
                None => stop_tasks = None,
            },

            // The typed fork's records, as it writes them.
            _ = tokio::time::sleep_until(tail_at.unwrap_or_else(tokio::time::Instant::now)),
                if tail_at.is_some() => {
                let records = tail.as_mut().map_or_else(Vec::new, ForkTail::read);
                for ev in records.into_iter().flat_map(|record| norm.fork_record(record)) {
                    if event_tx.send(Ok(ev)).await.is_err() {
                        break 'main;
                    }
                }
            },

            steer = steering.recv(), if steering_open && !interrupted => match steer {
                Some(msg) => {
                    active_since_stop = true;
                    // A changed configuration applies before the prompt, on
                    // the same stdin the CLI reads in order.
                    // A message starting a turn also puts back a plan mode
                    // the CLI left when its last plan was approved.
                    // Only plan: `auto` reads back as `default` on models without it.
                    let mut switch_mode = !turn_open
                        && config.plan
                        && cli_mode.as_deref().is_some_and(|mode| mode != "plan");
                    if let Some(next) = msg.config {
                        reconfigures += 1;
                        let resend = std::mem::take(&mut config_unsure);
                        let deadline = tokio::time::Instant::now() + CONTROL_TIMEOUT;
                        switch_mode |= resend || permission_mode(&next) != permission_mode(&config);
                        if resend || model_arg(&next) != model_arg(&config) {
                            let id = format!("zeron_model_{reconfigures}");
                            let model = model_arg(&next);
                            let line = wire::set_model_request_line(&id, model.as_deref());
                            pending_controls.insert(id, ("model", Value::from(model), deadline));
                            if !stdin.line(line) { break 'main; }
                        }
                        if resend || flag_settings(&next) != flag_settings(&config) {
                            let id = format!("zeron_settings_{reconfigures}");
                            let settings = flag_settings(&next);
                            let line = wire::apply_flag_settings_line(&id, settings.clone());
                            pending_controls.insert(id, ("settings", settings, deadline));
                            if !stdin.line(line) { break 'main; }
                        }
                        config = *next;
                    }
                    if switch_mode {
                        mode_switches += 1;
                        let id = format!("zeron_mode_{mode_switches}");
                        let mode = permission_mode(&config);
                        let deadline = tokio::time::Instant::now() + CONTROL_TIMEOUT;
                        let line = wire::set_permission_mode_line(&id, mode);
                        pending_controls.insert(id, ("permission mode", Value::from(mode), deadline));
                        if !stdin.line(line) { break 'main; }
                    }
                    let id = uuid::Uuid::new_v4().to_string();
                    let images = load_image_blocks(&msg.attachments).await;
                    let line = wire::steer_message_line_with_images(
                        &apply_ultrathink(
                            config.reasoning,
                            &crate::skill_mentions_as_slash(&msg.prompt, &skills),
                        ),
                        &id,
                        &images,
                    );
                    pending_steers.push_back(id.clone());
                    commands.written(id);
                    turn_open = true;
                    if !stdin.line(line) { break 'main; }
                    // After the steer, so the step that ends here reads it. A
                    // script's call stays in front, and the steer waits for the
                    // script: it would go on with "launched" as the agent's answer.
                    if agent_message_sender(&msg.prompt).is_none() {
                        for spawn in shells.open_spawns() {
                            if normalize::is_script_call(spawn) { continue; }
                            let id = format!("zeron_background_{spawn}");
                            if !stdin.line(wire::background_call_request_line(&id, spawn)) {
                                break 'main;
                            }
                        }
                    }
                }
                None => {
                    steering_open = false;
                    stdin.send(StdinMsg::Close);
                }
            },

            command = turn.compact_requested(), if steering_open && !interrupted => {
                active_since_stop = true;
                let id = uuid::Uuid::new_v4().to_string();
                let line = wire::steer_message_line_with_images(&command, &id, &[]);
                pending_steers.push_back(id.clone());
                commands.written(id);
                turn_open = true;
                if !stdin.line(line) { break 'main; }
            },

            // End the in-flight turn, not the session: the CLI stays up, so
            // its background agents and shells keep running. Steers written
            // before the stop are cancelled with it (`cancel_queued`) — a
            // stopped turn must not continue into them.
            _ = turn.stop_requested(), if !interrupted => {
                stops_sent += 1;
                let id = format!("zeron_stop_{stops_sent}");
                pending_steers.clear();
                commands.cancel_waiting();
                stopping = Some(id.clone());
                stop_settle_at = None;
                stop_done_at = None;
                if !stdin.line(wire::stop_turn_request_line(&id)) {
                    break 'main;
                }
                // A turn end held for steer replays is that turn's real end:
                // its steers were just cancelled, so it ends stopped — once
                // the stop settles. A turn the CLI had already begun for
                // those steers reports first, and that report is the end.
                if let Some(mut done) = held_done.take().or_else(|| goal_hold.take()) {
                    if let AgentEvent::Done { status, .. } = &mut done {
                        *status = DoneStatus::Interrupted;
                    }
                    stopped_end = Some(done);
                }
            },

            _ = turn.goal_clear_requested(), if steering_open && !interrupted => {
                if !stdin.line(wire::user_message_line("/goal clear")) {
                    break 'main;
                }
                hidden.push_back(HiddenGoal::Clear);
                hidden_deadline = Some(tokio::time::Instant::now() + HIDDEN_GOAL_WAIT);
            },

            _ = tokio::time::sleep_until(hidden_deadline.unwrap_or_else(tokio::time::Instant::now)),
                if hidden_deadline.is_some() => {
                tracing::warn!(target: "zeron_harness::claude", "a hidden /goal went unanswered");
                hidden_deadline = None;
                late_answers += hidden.len();
                hidden.clear();
                if let Some(done) = goal_hold.take() {
                    if !interrupted && commands_waiting(&commands, &pending_steers) {
                        held_done = Some(done);
                    } else {
                        if event_tx.send(Ok(done)).await.is_err() {
                            break 'main;
                        }
                        turn_open = false;
                        if interrupted {
                            done_after_interrupt = true;
                            break 'main;
                        }
                    }
                }
            },

            // The person stopped one background shell: the CLI's own task
            // stop, which kills it and reports the roster without it.
            task = turn.background_stop_requested(), if !interrupted => {
                task_stops_sent += 1;
                let id = format!("zeron_stop_task_{task_stops_sent}");
                if !stdin.line(wire::stop_task_request_line(&id, &task)) {
                    break 'main;
                }
            },

            _ = tokio::time::sleep_until(stop_settle_at.unwrap_or_else(tokio::time::Instant::now)),
                if stop_settle_at.is_some() => {
                stop_settle_at = None;
                if stopping.take().is_some() {
                    let done = stopped_end.take().unwrap_or(AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        result: None,
                        error: None,
                        session_id: norm.session_id.clone(),
                    });
                    for ev in norm.settle_typed_fork(DoneStatus::Interrupted) {
                        if event_tx.send(Ok(ev)).await.is_err() {
                            break 'main;
                        }
                    }
                    if event_tx.send(Ok(done)).await.is_err() {
                        break 'main;
                    }
                    turn_open = false;
                    turn.set_running_tool(false);
                    stop_done_at = Some(tokio::time::Instant::now());
                    active_since_stop = false;
                }
            },

            _ = interrupt.cancelled(), if !interrupt_sent => {
                interrupt_sent = true;
                interrupted = true;
                #[cfg(unix)]
                if let Some(pid) = child.id() {
                    torn_down = crate::process::descendants(pid).await;
                }
                stdin.line(wire::interrupt_request_line("int_1"));
                // Between turns nothing answers the interrupt: the CLI ends when its input does.
                if !turn_open {
                    stdin.send(StdinMsg::Close);
                }
                if let Some(pid) = crate::process::signal_target(&child) {
                    let lock_dir = lock_dir.clone();
                    escalation = Some(tokio::spawn(async move {
                        tokio::time::sleep(interrupt_grace).await;
                        refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
                        send_signal(&pid, Signal::Term);
                        tokio::time::sleep(kill_grace).await;
                        refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
                        send_signal(&pid, Signal::Kill);
                    }));
                }
            },

            _ = tokio::time::sleep_until(
                last_frame_at + commands.held_settle().unwrap_or_default()
            ), if held_done.is_some() && commands.held_settle().is_some() => {
                commands.cancel_waiting();
                while pending_steers.pop_front().is_some() {
                    let (prev, next) = norm.rotate_for_steer();
                    if event_tx.send(Ok(AgentEvent::Steered {
                        assistant_message_id: Some(prev), next_assistant_message_id: Some(next),
                    })).await.is_err() { break 'main; }
                }
                let done = held_done.take().expect("guarded by if");
                if event_tx.send(Ok(done)).await.is_err() {
                    break 'main;
                }
                turn_open = false;
            },

            _ = tokio::time::sleep_until(control_deadline.unwrap_or_else(tokio::time::Instant::now)),
                if control_deadline.is_some() => {
                let now = tokio::time::Instant::now();
                pending_controls.retain(|id, (_, _, at)| {
                    let waiting = *at > now;
                    if !waiting {
                        tracing::warn!(target: "zeron_harness::claude", request = %id, "control request unanswered");
                    }
                    waiting
                });
                config_unsure = true;
            },

            _ = event_tx.closed() => break 'main,
        }
    }

    // A turn end still held when the CLI exited is the run's real end.
    let goal_read_held = held_done.is_none() && goal_hold.is_some();
    if let Some(done) = held_done.take().or_else(|| goal_hold.take())
        && !event_tx.is_closed()
        && event_tx.send(Ok(done)).await.is_ok()
    {
        turn_open = false;
        done_after_interrupt |= interrupted && goal_read_held;
    }

    if !event_tx.is_closed() {
        if interrupted && !done_after_interrupt {
            let _ = event_tx
                .send(Ok(AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: None,
                    session_id: norm.session_id.clone(),
                }))
                .await;
        } else if !interrupted && turn_open {
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                for pid in crate::process::descendants(pid).await {
                    if !torn_down.contains(&pid) {
                        torn_down.push(pid);
                    }
                }
            }
            let status = tokio::time::timeout(Duration::from_millis(200), child.wait())
                .await
                .ok()
                .and_then(Result::ok);
            stderr_tail.wait_closed().await;
            let error = norm
                .pending_error
                .take()
                .unwrap_or_else(|| crate::crash_message("claude", status, &stderr_tail));
            let _ = event_tx
                .send(Ok(AgentEvent::Done {
                    status: DoneStatus::Errored,
                    result: None,
                    error: Some(error),
                    session_id: norm.session_id.clone(),
                }))
                .await;
        }
    }

    if matches!(child.try_wait(), Ok(None)) {
        refresh_lock::settle(&lock_dir, refresh_lock::SETTLE_MAX).await;
    }
    stdin.close_for_teardown();
    child.shutdown_with(torn_down, kill_grace).await;
    turn.set_agent_pid(None);
    if let Some(handle) = escalation {
        handle.abort();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HiddenGoal {
    Read,
    Clear,
}

const HIDDEN_GOAL_WAIT: Duration = Duration::from_secs(30);

fn commands_waiting(
    commands: &Commands,
    pending_steers: &std::collections::VecDeque<String>,
) -> bool {
    if commands.reported {
        commands.waiting()
    } else {
        !pending_steers.is_empty()
    }
}

/// How far the CLI has taken each stdin user message we wrote, by the uuid
/// it was written with. A `result` frame ends the TURN only when no message
/// is still waiting to be taken up. A waiting one makes the result a steer
/// boundary — a message queued behind a turn that just finished — and that
/// message's own turn
/// ends with its own result. Deciding this from the CLI's own lifecycle
/// rather than from quiet time: a held result released by a quiet timer
/// marked the steered turn done mid-way through any long tool call.
#[derive(Default)]
struct Commands {
    open: std::collections::HashMap<String, CommandState>,
    reported: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CommandState {
    Written,
    Queued,
    Started,
}

impl Commands {
    const UNREPORTED_SETTLE: Duration = Duration::from_secs(5);
    const UNACKNOWLEDGED_SETTLE: Duration = Duration::from_secs(30);

    fn written(&mut self, id: String) {
        self.open.insert(id, CommandState::Written);
    }

    fn is_terminal(state: &str) -> bool {
        matches!(state, "completed" | "cancelled" | "canceled" | "failed")
    }

    fn lifecycle(&mut self, id: &str, state: &str) -> bool {
        self.reported = true;
        if Self::is_terminal(state) {
            self.open.remove(id);
            return false;
        }
        let next = match state {
            "started" => CommandState::Started,
            "queued" => CommandState::Queued,
            _ => return false,
        };
        if let Some(current) = self.open.get_mut(id)
            && *current != CommandState::Started
        {
            *current = next;
        }
        next == CommandState::Started
    }

    fn waiting(&self) -> bool {
        self.open.values().any(|s| *s != CommandState::Started)
    }

    fn cancel_waiting(&mut self) {
        self.open.retain(|_, s| *s == CommandState::Started);
    }

    fn held_settle(&self) -> Option<Duration> {
        if !self.reported {
            Some(Self::UNREPORTED_SETTLE)
        } else if self.open.values().any(|s| *s == CommandState::Queued) {
            None
        } else {
            Some(Self::UNACKNOWLEDGED_SETTLE)
        }
    }
}

type RequestInputFn = Box<
    dyn Fn(Vec<UserInputQuestion>) -> tokio::sync::oneshot::Receiver<Vec<UserInputAnswer>>
        + Send
        + Sync,
>;

/// How much the CLI may write ahead of the loop.
const BYTES_AHEAD: usize = 16 * 1024 * 1024;

/// The CLI's lines for the loop, in order, without its callbacks after a tool call: the loop waits
/// for whoever reads the run, and the CLI holds the tool's result until its callback is answered.
fn read_stdout<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    mut stdout: crate::lossy_lines::LossyLines<R>,
    turn: &crate::TurnControl,
    stdin_tx: &mpsc::UnboundedSender<StdinMsg>,
) -> mpsc::UnboundedReceiver<std::io::Result<(String, tokio::sync::OwnedSemaphorePermit)>> {
    let (tx, rx) = mpsc::unbounded_channel();
    let room = Arc::new(tokio::sync::Semaphore::new(BYTES_AHEAD));
    let turn = turn.clone();
    let stdin_tx = stdin_tx.clone();
    tokio::spawn(async move {
        loop {
            let read = tokio::select! {
                read = stdout.next_line() => read,
                () = tx.closed() => return,
            };
            let line = match read {
                Ok(Some(line)) => line,
                Ok(None) => return,
                Err(err) => {
                    let _ = tx.send(Err(err));
                    return;
                }
            };
            if line.contains(wire::AFTER_TOOL_HOOK)
                && let Ok(Frame::ControlRequest(req)) = wire::parse_frame(&line)
                && req.request.callback_id == wire::AFTER_TOOL_HOOK
            {
                answer_after_tool(req, &turn, &stdin_tx);
                continue;
            }
            let bytes = line.len().min(BYTES_AHEAD) as u32;
            let Ok(held) = room.clone().acquire_many_owned(bytes).await else {
                return;
            };
            if tx.send(Ok((line, held))).is_err() {
                return;
            }
        }
    });
    rx
}

/// Serve the `PostToolUse` hook a run registers in its `initialize`. The CLI holds the tool's result
/// until this answer.
fn answer_after_tool(
    req: ControlRequestFrame,
    turn: &crate::TurnControl,
    stdin_tx: &mpsc::UnboundedSender<StdinMsg>,
) {
    // A subagent's tool call carries its id; the note is for the agent of the chat it runs under.
    let in_subagent = req.request.input["agent_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty());
    let note = turn.note_after_tool.clone().filter(|_| !in_subagent);
    let stdin_tx = stdin_tx.clone();
    tokio::spawn(async move {
        let text = match note {
            Some(note) => tokio::task::spawn_blocking(move || note())
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let response = match text {
            Some(text) => serde_json::json!({
                "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": text }
            }),
            None => serde_json::json!({}),
        };
        let line = control_response_line(&req.request_id, response);
        let _ = stdin_tx.send(StdinMsg::Line(line));
    });
}

/// Serve one `can_use_tool` control request. The CLI blocks until SOME
/// response arrives, so every request must be answered. Under Full every
/// tool is auto-approved (the unattended behavior); under Ask/Auto a tool
/// request becomes a yes/no question for the user (see
/// [`approval_question`]), in a subtask so the frame loop keeps flowing, and
/// only a yes allows it. `AskUserQuestion` is intercepted in every mode —
/// surface the questions through the engine's input bridge (which owns the
/// `InputRequested`/`InputResolved` lifecycle), wait for the user's answers,
/// and hand them back keyed by question text, as the tool expects.
///
/// Any other request is answered with an error: the CLI waits for a reply to
/// every request it sends, and one left unanswered would stall the run.
fn handle_control_request(
    req: ControlRequestFrame,
    title_only: bool,
    config: &RunRequest,
    request_input: &Arc<RequestInputFn>,
    stdin_tx: &mpsc::UnboundedSender<StdinMsg>,
) {
    if req.request.subtype != "can_use_tool" {
        tracing::debug!(
            target: "zeron_harness::claude",
            "unhandled control_request subtype: {}", req.request.subtype
        );
        let line = control_error_line(
            &req.request_id,
            &format!("unsupported control request: {}", req.request.subtype),
        );
        let _ = stdin_tx.send(StdinMsg::Line(line));
        return;
    }
    if title_only {
        let line = control_response_line(
            &req.request_id,
            serde_json::json!({
                "behavior": "deny", "message": "Tools are disabled for title generation"
            }),
        );
        let _ = stdin_tx.send(StdinMsg::Line(line));
        return;
    }
    if req.request.tool_name != "AskUserQuestion" {
        let body = req.request;
        let allow = {
            let after_plan = access_permission_mode(config);
            let exit_plan = body.tool_name == "ExitPlanMode";
            move |input: Value| {
                if exit_plan {
                    wire::exit_plan_response(input, after_plan)
                } else {
                    allow_response(input)
                }
            }
        };
        let zeron_asks = zeron_proto::tools::own_tool(&body.tool_name)
            .is_some_and(|tool| crate::zeron_asks_itself(tool, config.computer_control));
        let question = approval_question(
            &body.tool_name,
            body.display_name.as_deref(),
            body.description.as_deref(),
            &body.input,
            config.access,
        )
        .filter(|_| !zeron_asks);
        let Some(question) = question else {
            let line = control_response_line(&req.request_id, allow(body.input));
            let _ = stdin_tx.send(StdinMsg::Line(line));
            return;
        };
        let answers = (request_input)(vec![question.clone()]);
        let stdin_tx = stdin_tx.clone();
        tokio::spawn(async move {
            let answers = answers.await.unwrap_or_default();
            let response = if approval::approved(&question, &answers) {
                allow(body.input)
            } else if let Some(change) = approval::change_request(&question, &answers) {
                deny_response(&format!(
                    "{APPROVAL_DENIED} They asked for this change instead: {change}"
                ))
            } else {
                deny_response(APPROVAL_DENIED)
            };
            let line = control_response_line(&req.request_id, response);
            let _ = stdin_tx.send(StdinMsg::Line(line));
        });
        return;
    }
    let request_input = Arc::clone(request_input);
    let stdin_tx = stdin_tx.clone();
    tokio::spawn(async move {
        let request_id = req.request_id;
        let input = req.request.input;
        let questions = parse_questions(&input);
        let answers = (request_input)(questions.clone()).await.unwrap_or_default();
        let response = if answers.is_empty() {
            serde_json::json!({ "behavior": "deny", "message": QUESTIONS_DISMISSED })
        } else {
            allow_response(updated_input_with_answers(&input, &questions, &answers))
        };
        let line = control_response_line(&request_id, response);
        let _ = stdin_tx.send(StdinMsg::Line(line));
    });
}

const QUESTIONS_DISMISSED: &str = "The user dismissed the questions without answering.";

/// Parse Claude's `AskUserQuestion` tool input into [`UserInputQuestion`]s
/// (tolerant of `header`/`title`, `question`/`prompt`, string or object
/// options, each one's description carried in `details`).
fn parse_questions(input: &Value) -> Vec<UserInputQuestion> {
    let raw = input.get("questions").and_then(Value::as_array);
    raw.map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|q| {
            let field =
                |keys: [&str; 2]| keys.iter().find_map(|k| q.get(*k).and_then(Value::as_str));
            let (options, details) = crate::question_options(q);
            UserInputQuestion {
                approval: false,
                note: None,
                id: uuid::Uuid::new_v4().to_string(),
                header: field(["header", "title"]).unwrap_or("Question").into(),
                question: field(["question", "prompt"]).unwrap_or("").into(),
                prefill: None,
                multiline: false,
                multi_select: ["multiSelect", "multi_select"]
                    .iter()
                    .find_map(|k| q.get(*k).and_then(Value::as_bool))
                    .unwrap_or(false),
                options,
                kind: None,
                action: None,
                details,
                allow_note: false,
                quick: false,
            }
        })
        .collect()
}

fn updated_input_with_answers(
    input: &Value,
    questions: &[UserInputQuestion],
    answers: &[UserInputAnswer],
) -> Value {
    let mut updated = match input {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let mut by_question = serde_json::Map::new();
    for q in questions {
        let labels: Vec<String> = answers
            .iter()
            .find(|a| a.question_id == q.id)
            .map(|a| a.labels.clone())
            .unwrap_or_default();
        let value = if q.multi_select {
            Value::Array(labels.into_iter().map(Value::String).collect())
        } else {
            Value::String(labels.into_iter().next().unwrap_or_default())
        };
        by_question.insert(q.question.clone(), value);
    }
    updated.insert("answers".into(), Value::Object(by_question));
    Value::Object(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn initialize_commands_split_builtins_from_skills() {
        let response = json!({ "response": { "commands": [
            { "name": "compact", "description": "Free up context", "argumentHint": "<focus>", "builtin": true },
            { "name": "maestro-work", "description": "Implement one unit (user)", "argumentHint": "" },
            { "name": "codex:review", "description": "(codex) Review" },
        ]}});
        let commands = parse_initialize_commands(&response);
        let kinds: Vec<(&str, SlashCommandKind)> =
            commands.iter().map(|c| (c.name.as_str(), c.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                ("compact", SlashCommandKind::BuiltIn),
                ("maestro-work", SlashCommandKind::Skill),
                ("codex:review", SlashCommandKind::Skill),
            ]
        );
        assert_eq!(commands[0].input_hint.as_deref(), Some("<focus>"));
        assert_eq!(commands[1].input_hint, None);
    }

    #[cfg(not(windows))]
    #[test]
    fn an_instance_runs_in_its_own_config_dir_with_its_env_and_args() {
        let exe = PathBuf::from("/bin/claude");
        let request = RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: String::new(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: serde_json::Map::new(),
            cwd: String::new(),
            sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            auto_approve: false,
            resume: None,
            attachments: Vec::new(),
            worktree: None,
            mcp: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        };
        let line = |harness: &ClaudeHarness| {
            let cmd = harness.launcher(&exe).command(&request);
            let std = cmd.as_std();
            let env: std::collections::BTreeMap<String, Option<String>> = std
                .get_envs()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.map(|v| v.to_string_lossy().into_owned()),
                    )
                })
                .collect();
            let args: Vec<String> = std
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            (env, args)
        };
        let (env, default_args) = line(&ClaudeHarness::new());
        assert!(!env.contains_key("CLAUDE_CONFIG_DIR"));

        let instance = ClaudeHarness::new().with_launch(crate::LaunchOverrides {
            executable: None,
            home: Some("/data/provider-homes/claude_work".into()),
            args: vec!["--add-dir".into(), "/shared".into()],
            env: [("ANTHROPIC_BASE_URL".into(), "https://proxy.example".into())].into(),
        });
        let (env, args) = line(&instance);
        assert_eq!(
            env["CLAUDE_CONFIG_DIR"].as_deref(),
            Some("/data/provider-homes/claude_work")
        );
        assert_eq!(
            env["ANTHROPIC_BASE_URL"].as_deref(),
            Some("https://proxy.example")
        );
        assert_eq!(args[..default_args.len()], default_args[..]);
        assert_eq!(args[default_args.len()..], ["--add-dir", "/shared"]);
        assert_eq!(
            instance.config_dir(),
            PathBuf::from("/data/provider-homes/claude_work")
        );
    }

    // The Windows `Command` wrapper has no `as_std` to read the built line back.
    #[cfg(not(windows))]
    #[test]
    fn context_window_pick_reaches_the_cli() {
        let harness = ClaudeHarness::new();
        let exe = PathBuf::from("/bin/claude");
        let build = |choice: Option<&str>| {
            let mut request = RunRequest {
                code_mode: false,
                zeron_mcp_only: false,
                prompt: String::new(),
                harness: None,
                model: Some("claude-fable-5-1".into()),
                reasoning: None,
                model_options: serde_json::Map::new(),
                cwd: String::new(),
                sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
                access: zeron_proto::AccessMode::FullAccess,
                plan: false,
                auto_approve: false,
                resume: None,
                attachments: Vec::new(),
                worktree: None,
                mcp: None,
                branch: None,
                forked_at: None,
                computer_control: false,
                disabled_tools: Vec::new(),
                env: Default::default(),
                extra_mcp: Vec::new(),
                system_instructions: None,
                disable_native_subagents: false,
            };
            if let Some(choice) = choice {
                request
                    .model_options
                    .insert("contextWindow".into(), json!(choice));
            }
            let cmd = harness.launcher(&exe).command(&request);
            let std = cmd.as_std();
            let args: Vec<String> = std
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let model = args
                .iter()
                .position(|a| a == "--model")
                .map(|i| args[i + 1].clone());
            let disabled_1m = std
                .get_envs()
                .any(|(k, v)| k == "CLAUDE_CODE_DISABLE_1M_CONTEXT" && v.is_some());
            assert!(
                std.get_envs()
                    .any(|(k, v)| k == "CLAUDE_CODE_AUTO_COMPACT_WINDOW" && v.is_none()),
                "an inherited window would override the chat's autoCompact pick"
            );
            (model, disabled_1m)
        };
        assert_eq!(
            build(Some("1m")),
            (Some("claude-fable-5-1[1m]".into()), false)
        );
        assert_eq!(build(Some("200k")), (Some("claude-fable-5-1".into()), true));
        assert_eq!(build(None), (Some("claude-fable-5-1".into()), false));
    }

    #[test]
    fn auto_compact_pick_launches_a_window_and_needs_a_new_process() {
        let request = |window: &str, compact: &str| {
            let mut options = serde_json::Map::new();
            options.insert("contextWindow".into(), json!(window));
            options.insert("autoCompact".into(), json!(compact));
            RunRequest {
                code_mode: false,
                zeron_mcp_only: false,
                prompt: String::new(),
                harness: None,
                model: Some("claude-opus-5-5".into()),
                reasoning: None,
                model_options: options,
                cwd: String::new(),
                sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
                access: zeron_proto::AccessMode::FullAccess,
                plan: false,
                auto_approve: false,
                resume: None,
                attachments: Vec::new(),
                worktree: None,
                mcp: None,
                branch: None,
                forked_at: None,
                computer_control: false,
                disabled_tools: Vec::new(),
                env: Default::default(),
                extra_mcp: Vec::new(),
                system_instructions: None,
                disable_native_subagents: false,
            }
        };
        let settings = |request: &RunRequest| {
            let args = ClaudeHarness::launch_args(request, None, false);
            args.iter()
                .position(|a| a == "--settings")
                .map(|i| serde_json::from_str::<Value>(&args[i + 1]).unwrap())
                .and_then(|s| s.get("autoCompactWindow").cloned())
        };
        assert_eq!(settings(&request("1m", "400k")), Some(json!(400_000)));
        assert_eq!(settings(&request("1m", "auto")), Some(json!(1_000_000)));
        assert_eq!(settings(&request("200k", "400k")), None);
        assert!(flag_settings(&request("1m", "400k")).get("autoCompactWindow").is_none());

        let harness = ClaudeHarness::new();
        assert!(!harness.reconfigures_in_place(&request("1m", "auto"), &request("1m", "300k")));
        assert!(harness.reconfigures_in_place(&request("1m", "300k"), &request("1m", "300k")));
        assert!(
            !harness.reconfigures_in_place(&request("200k", "auto"), &request("1m", "auto")),
            "the 200K switch already restarts"
        );
        let mut asks = request("1m", "800k");
        asks.model_options.insert("askAt".into(), json!("400k"));
        assert!(
            harness.same_runtime(&request("1m", "800k"), &asks),
            "Zeron's ask point never reaches the CLI"
        );
    }

    #[test]
    fn mcp_status_lists_the_users_servers_with_their_rules() {
        let status = json!({ "response": { "mcpServers": [
            { "name": "maestro", "status": "connected", "scope": "user" },
            { "name": "claude.ai Claude Docs", "status": "pending", "scope": "claudeai" },
            { "name": "zeron", "status": "connected", "scope": "dynamic" }
        ] } });
        let servers = mcp_servers_of(&status);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].rule, "mcp__maestro");
        assert_eq!(servers[1].rule, "mcp__claude_ai_Claude_Docs");
        assert_eq!(servers[1].source, "claudeai");
    }

    #[test]
    fn builtin_groups_never_offer_the_core_tools_twice() {
        let groups = catalog::builtin_tool_groups();
        let mut seen = std::collections::BTreeSet::new();
        for tool in groups.iter().flat_map(|g| &g.tools) {
            assert!(seen.insert(tool.clone()), "{tool} listed twice");
            assert!(!["Bash", "Read", "Edit", "Write", "ToolSearch"].contains(&tool.as_str()));
        }
    }

    #[test]
    fn disabled_tools_launch_as_disallowed_and_need_a_new_process() {
        let request = |tools: &[&str]| RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: String::new(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: serde_json::Map::new(),
            cwd: String::new(),
            sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            auto_approve: false,
            resume: None,
            attachments: Vec::new(),
            worktree: None,
            mcp: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: tools.iter().map(|t| t.to_string()).collect(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        };
        let disallowed = |request: &RunRequest| {
            let args = ClaudeHarness::launch_args(request, None, false);
            args.iter()
                .position(|a| a == "--disallowedTools")
                .map(|i| args[i + 1].clone())
        };
        assert_eq!(
            disallowed(&request(&["WebFetch", "mcp__xcode", "mcp__zeron__delegate_task"])),
            Some("WebFetch,mcp__xcode,mcp__zeron__delegate_task".into())
        );
        assert_eq!(disallowed(&request(&[])), None);
        let harness = ClaudeHarness::new();
        assert!(!harness.reconfigures_in_place(&request(&[]), &request(&["WebFetch"])));
        assert!(harness.reconfigures_in_place(&request(&["WebFetch"]), &request(&["WebFetch"])));
    }

    #[cfg(not(windows))]
    #[test]
    fn access_mode_selects_the_cli_flags() {
        use zeron_proto::AccessMode;
        let harness = ClaudeHarness::new();
        let exe = PathBuf::from("/bin/claude");
        let args = |mode: AccessMode| -> Vec<String> {
            let request = RunRequest {
                code_mode: false,
                zeron_mcp_only: false,
                prompt: String::new(),
                harness: None,
                model: None,
                reasoning: None,
                model_options: serde_json::Map::new(),
                cwd: String::new(),
                sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
                access: mode,
                plan: false,
                auto_approve: false,
                resume: None,
                attachments: Vec::new(),
                worktree: None,
                mcp: None,
                branch: None,
                forked_at: None,
                computer_control: false,
                disabled_tools: Vec::new(),
                env: Default::default(),
                extra_mcp: Vec::new(),
                system_instructions: None,
                disable_native_subagents: false,
            };
            harness
                .launcher(&exe)
                .command(&request)
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let mode_of = |args: &[String]| {
            args.iter()
                .position(|a| a == "--permission-mode")
                .map(|i| args[i + 1].clone())
        };
        let ask = args(AccessMode::Supervised);
        assert_eq!(mode_of(&ask).as_deref(), Some("default"));
        assert!(!ask.iter().any(|a| a == "--dangerously-skip-permissions"));
        let auto = args(AccessMode::AutoAcceptEdits);
        assert_eq!(mode_of(&auto).as_deref(), Some("acceptEdits"));
        assert!(!auto.iter().any(|a| a == "--dangerously-skip-permissions"));
        let review = args(AccessMode::AutoReview);
        assert_eq!(mode_of(&review).as_deref(), Some("auto"));
        let full = args(AccessMode::FullAccess);
        assert_eq!(mode_of(&full).as_deref(), Some("default"));
        assert!(!full.iter().any(|a| a == "--dangerously-skip-permissions"));
    }

    #[tokio::test]
    async fn a_tool_callback_is_answered_past_lines_nobody_has_taken() {
        use tokio::io::AsyncWriteExt as _;
        let (mut cli, stdout) = tokio::io::duplex(64);
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel();
        let mut lines = read_stdout(
            crate::lossy_lines::lossy_lines(stdout),
            &crate::TurnControl::default(),
            &stdin_tx,
        );
        let word = |n: usize| json!({ "type": "stream_event", "word": n }).to_string();
        let callback = json!({
            "type": "control_request",
            "request_id": "after-tool",
            "request": { "subtype": "hook_callback", "callback_id": wire::AFTER_TOOL_HOOK },
        });
        let answered = async {
            for n in 0..1000 {
                cli.write_all(format!("{}\n", word(n)).as_bytes())
                    .await
                    .unwrap();
            }
            cli.write_all(format!("{callback}\n{}", word(1000)).as_bytes())
                .await
                .unwrap();
            stdin_rx.recv().await
        };
        match tokio::time::timeout(Duration::from_secs(10), answered).await {
            Ok(Some(StdinMsg::Line(line))) => assert!(line.contains("after-tool"), "{line}"),
            _ => panic!("no answer"),
        }
        drop(cli);
        for n in 0..=1000 {
            assert_eq!(lines.recv().await.unwrap().unwrap().0, word(n));
        }
        assert!(lines.recv().await.is_none());
    }

    #[tokio::test]
    async fn zeron_computer_tools_skip_the_harness_prompt_in_every_mode() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use zeron_proto::AccessMode;
        let asked = Arc::new(AtomicUsize::new(0));
        let request_input: Arc<RequestInputFn> = {
            let asked = Arc::clone(&asked);
            Arc::new(Box::new(move |_questions| {
                asked.fetch_add(1, Ordering::SeqCst);
                let (tx, rx) = tokio::sync::oneshot::channel();
                let _ = tx.send(Vec::new());
                rx
            }))
        };
        let frame = |tool: &str| ControlRequestFrame {
            request_id: "r1".into(),
            request: wire::ControlRequestBody {
                subtype: "can_use_tool".into(),
                tool_name: tool.into(),
                input: json!({ "window_id": 7 }),
                ..Default::default()
            },
        };
        let answer = |tool: &str, mode: AccessMode, computer_control: bool| {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let mut config = access_tests::request(mode, false);
            config.computer_control = computer_control;
            handle_control_request(frame(tool), false, &config, &request_input, &tx);
            async move {
                match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                    Ok(Some(StdinMsg::Line(line))) => line,
                    _ => panic!("no control response"),
                }
            }
        };
        for mode in [
            AccessMode::Supervised,
            AccessMode::AutoAcceptEdits,
            AccessMode::FullAccess,
        ] {
            for tool in [
                "mcp__zeron__computer_click",
                "mcp__zeron__computer_browser_navigate",
                "mcp__zeron__computer_spaces",
            ] {
                let line = answer(tool, mode, true).await;
                assert!(
                    line.contains(r#""behavior":"allow""#),
                    "{mode:?} {tool}: {line}"
                );
                assert!(line.contains(r#""window_id":7"#), "{line}");
            }
            let line = answer("mcp__zeron__browser", mode, false).await;
            assert!(line.contains(r#""behavior":"allow""#), "{mode:?}: {line}");
        }
        let line = answer("mcp__zeron__report_progress", AccessMode::Supervised, false).await;
        assert!(line.contains(r#""behavior":"allow""#), "{line}");
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        for (tool, computer_control) in [
            ("Bash", true),
            ("mcp__zeron__list_threads", true),
            ("mcp__other__computer_click", true),
            ("mcp__zeron__computer_click", false),
        ] {
            for mode in [AccessMode::Supervised, AccessMode::AutoAcceptEdits] {
                let line = answer(tool, mode, computer_control).await;
                assert!(
                    line.contains(r#""behavior":"deny""#),
                    "{mode:?} {tool}: {line}"
                );
            }
        }
        assert_eq!(asked.load(Ordering::SeqCst), 8);
        let line = answer("Bash", AccessMode::FullAccess, true).await;
        assert!(line.contains(r#""behavior":"allow""#));
        assert_eq!(asked.load(Ordering::SeqCst), 8);
    }

    #[cfg(unix)]
    #[test]
    fn a_branch_forks_the_resumed_session_at_the_kept_reply() {
        let harness = ClaudeHarness::new();
        let exe = PathBuf::from("/usr/bin/true");
        let mut request = RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: "again".into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: serde_json::Map::new(),
            cwd: String::new(),
            sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            auto_approve: false,
            resume: Some("sess-a".into()),
            attachments: Vec::new(),
            worktree: None,
            mcp: None,
            branch: Some(zeron_proto::SessionBranch {
                keep: Some("uuid-reply-1".into()),
                drop: Some("uuid-prompt-2".into()),
            }),
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        };
        let args = |cmd: &Command| -> Vec<String> {
            cmd.as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let cmd = harness.launcher(&exe).command(&request);
        let argv = args(&cmd);
        for flag in [
            "--resume=sess-a",
            "--fork-session",
            "--resume-session-at=uuid-reply-1",
            "--resume-drops-turn=uuid-prompt-2",
            "--replay-user-messages",
        ] {
            assert!(
                argv.iter().any(|a| a == flag),
                "{flag} missing from {argv:?}"
            );
        }
        let env: Vec<(String, Option<String>)> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(
            env.contains(&(
                "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING".to_string(),
                Some("true".to_string())
            )),
            "{env:?}"
        );

        assert!(!argv.iter().any(|a| a == "--session-id"));
        assert!(
            !env.iter()
                .any(|(k, _)| k == "CLAUDE_CODE_RESUME_SOURCE_ALIVE")
        );

        // No branch: a plain resume, never a fork.
        request.branch = None;
        let argv = args(&harness.launcher(&exe).command(&request));
        assert!(argv.iter().any(|a| a == "--resume=sess-a"));
        assert!(
            !argv
                .iter()
                .any(|a| a.starts_with("--fork") || a.starts_with("--resume-"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_forked_chat_keeps_the_source_s_background_agents_off_its_books() {
        let harness = ClaudeHarness::new();
        let exe = PathBuf::from("/usr/bin/true");
        let at = "2026-09-22T17:30:00.000Z";
        let mut request = RunRequest {
            code_mode: false,
            zeron_mcp_only: false,
            prompt: "again".into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: serde_json::Map::new(),
            cwd: String::new(),
            sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            auto_approve: false,
            resume: Some("sess-source".into()),
            attachments: Vec::new(),
            worktree: None,
            mcp: None,
            branch: Some(zeron_proto::SessionBranch {
                keep: Some("uuid-reply-1".into()),
                drop: None,
            }),
            forked_at: Some(at.into()),
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        };
        let run = |request: &RunRequest| {
            let cmd = harness.launcher(&exe).command(request);
            let argv: Vec<String> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let alive = cmd
                .as_std()
                .get_envs()
                .find(|(k, _)| *k == "CLAUDE_CODE_RESUME_SOURCE_ALIVE")
                .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
            (argv, alive)
        };

        let (argv, alive) = run(&request);
        let minted = argv
            .iter()
            .position(|a| a == "--session-id")
            .map(|i| argv[i + 1].clone())
            .expect("a branch of a fork names its session up front");
        assert!(uuid::Uuid::parse_str(&minted).is_ok());
        assert_ne!(minted, "sess-source");
        assert!(argv.iter().any(|a| a == "--fork-session"));
        assert!(argv.iter().any(|a| a == "--resume=sess-source"));
        assert_eq!(alive, Some(format!("{minted}|{at}")));
        let (again, _) = run(&request);
        assert_ne!(again, argv, "every branch run mints a fresh session id");

        request.branch = None;
        request.resume = Some("sess-fork".into());
        let (argv, alive) = run(&request);
        assert!(!argv.iter().any(|a| a == "--session-id"));
        assert_eq!(alive, Some(format!("sess-fork|{at}")));

        request.resume = None;
        let (argv, alive) = run(&request);
        assert!(!argv.iter().any(|a| a == "--session-id"));
        assert_eq!(alive, None);
    }

    #[test]
    fn probe_timeout_says_what_the_cli_printed_without_its_secrets() {
        let message = probe_timeout_message(
            "initialize",
            Some("Invalid API key sk-ant-secret-value\nPlease run /login".into()),
        );
        assert!(
            message.starts_with("Claude initialize timed out after"),
            "{message}"
        );
        assert!(message.contains("Please run /login"), "{message}");
        assert!(!message.contains("secret-value"), "{message}");
        assert_eq!(
            probe_timeout_message("initialize", None),
            format!(
                "Claude initialize timed out after {}s",
                PROBE_TIMEOUT.as_secs()
            )
        );
    }

    #[test]
    fn parses_questions_tolerantly() {
        let input = json!({
            "questions": [
                {
                    "header": "Choice",
                    "question": "Pick one",
                    "options": ["A", {"label": "B", "description": "second"}],
                    "multiSelect": false
                },
                { "title": "Alt", "prompt": "Pick many", "multi_select": true }
            ]
        });
        let qs = parse_questions(&input);
        assert_eq!(qs.len(), 2);
        assert_eq!(qs[0].header, "Choice");
        assert_eq!(qs[0].options, vec!["A".to_string(), "B".to_string()]);
        assert!(!qs[0].multi_select);
        assert_eq!(qs[1].header, "Alt");
        assert_eq!(qs[1].question, "Pick many");
        assert!(qs[1].multi_select);
        assert_eq!(qs[0].details.len(), 2);
        assert_eq!(qs[0].details[0], Default::default());
        assert_eq!(qs[0].details[1].description.as_deref(), Some("second"));
        assert!(qs[1].details.is_empty());
    }

    #[test]
    fn answers_key_by_question_text() {
        let input =
            json!({"questions": [{"header": "H", "question": "Pick one", "options": ["A", "B"]}]});
        let qs = parse_questions(&input);
        let answers = vec![UserInputAnswer {
            question_id: qs[0].id.clone(),
            labels: vec!["B".into()],
            note: None,
        }];
        let updated = updated_input_with_answers(&input, &qs, &answers);
        assert_eq!(updated["answers"]["Pick one"], json!("B"));
        assert!(updated["questions"].is_array());
    }

    #[test]
    fn runs_turn_off_the_clis_own_session_titles() {
        let request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
        let harness = ClaudeHarness::new();
        for one_shot in [None, Some("title")] {
            let mut launcher = harness.launcher(std::path::Path::new("claude"));
            launcher.one_shot = one_shot;
            let mut cmd = launcher.command(&request);
            let value = cmd
                .as_std_mut()
                .get_envs()
                .find(|(key, _)| *key == "CLAUDE_CODE_DISABLE_TERMINAL_TITLE")
                .and_then(|(_, value)| value.map(|v| v.to_os_string()));
            assert_eq!(
                value.as_deref(),
                Some(std::ffi::OsStr::new("1")),
                "one_shot {one_shot:?}"
            );
        }
    }

    #[test]
    fn zeron_mcp_only_launches_strict_without_connectors() {
        let request = |only: bool| RunRequest {
            zeron_mcp_only: only,
            ..access_tests::request(zeron_proto::AccessMode::FullAccess, false)
        };
        let harness = ClaudeHarness::new();
        let exe = PathBuf::from("/bin/claude");
        for only in [false, true] {
            let mut cmd = harness.launcher(&exe).command(&request(only));
            let std = cmd.as_std_mut();
            let strict = std.get_args().any(|arg| arg == "--strict-mcp-config");
            let connectors = std
                .get_envs()
                .find(|(key, _)| *key == "ENABLE_CLAUDEAI_MCP_SERVERS")
                .and_then(|(_, value)| value.map(|v| v.to_os_string()));
            assert_eq!(strict, only && !managed_mcp_config(), "only {only}");
            assert_eq!(
                connectors.as_deref(),
                only.then_some(std::ffi::OsStr::new("false")),
                "only {only}"
            );
        }
        assert!(harness.reconfigures_in_place(&request(true), &request(true)));
        assert!(!harness.reconfigures_in_place(&request(false), &request(true)));
        assert!(harness.configured_mcp_servers(&request(true)).is_empty());
    }

    #[test]
    fn runs_ask_the_cli_to_forward_subagent_text() {
        let request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
        let harness = ClaudeHarness::new();
        let mut cmd = harness
            .launcher(std::path::Path::new("claude"))
            .command(&request);
        let value = cmd
            .as_std_mut()
            .get_envs()
            .find(|(key, _)| *key == "CLAUDE_CODE_FORWARD_SUBAGENT_TEXT")
            .and_then(|(_, value)| value.map(|v| v.to_os_string()));
        assert_eq!(value.as_deref(), Some(std::ffi::OsStr::new("1")));
    }

    #[test]
    fn code_mode_launches_on_a_new_session_or_one_started_in_it() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects").join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("marked.jsonl"),
            concat!(
                r#"{"type":"mode","mode":"normal","sessionId":"marked"}"#,
                "\n",
                r#"{"type":"repl-mode","replMode":true,"sessionId":"marked"}"#,
                "\n",
                r#"{"type":"user","message":{"role":"user","content":"hi"}}"#,
                "\n",
            ),
        )
        .unwrap();
        std::fs::write(
            project.join("plain.jsonl"),
            concat!(
                r#"{"type":"user","message":{"role":"user","content":"hi"}}"#,
                "\n"
            ),
        )
        .unwrap();
        let harness = ClaudeHarness::new();
        let launch =
            |resume: Option<&str>, switch: bool, headless: bool, one_shot: Option<&'static str>| {
                let mut request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
                request.env.insert(
                    "CLAUDE_CONFIG_DIR".into(),
                    root.path().display().to_string(),
                );
                request.resume = resume.map(str::to_owned);
                request.code_mode = switch;
                let mut launcher = harness.launcher(std::path::Path::new("claude"));
                launcher.hook = Some("hook".into());
                launcher.code_mode_headless = headless;
                launcher.one_shot = one_shot;
                let cmd = launcher.command(&request);
                let args: Vec<String> = cmd
                    .as_std()
                    .get_args()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                let settings: Vec<Value> = args
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| *a == "--settings")
                    .map(|(i, _)| serde_json::from_str(&args[i + 1]).unwrap())
                    .collect();
                let entrypoint = cmd
                    .as_std()
                    .get_envs()
                    .find(|(key, _)| *key == "CLAUDE_CODE_ENTRYPOINT")
                    .map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()));
                (settings, entrypoint)
            };
        let code_mode = |(settings, entrypoint): (Vec<Value>, Option<Option<String>>)| {
            assert_eq!(settings.len(), 1, "{settings:?}");
            assert!(settings[0].get("hooks").is_some(), "{settings:?}");
            assert_eq!(
                settings[0].get("env"),
                Some(&json!({ "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "1" }))
            );
            assert_eq!(entrypoint, Some(None));
        };
        let ordinary = |(settings, entrypoint): (Vec<Value>, Option<Option<String>>)| {
            assert_eq!(settings.len(), 1, "{settings:?}");
            assert!(settings[0].get("env").is_none(), "{settings:?}");
            assert_eq!(entrypoint, Some(Some("zeron".to_owned())));
        };

        code_mode(launch(None, true, true, None));
        ordinary(launch(None, true, false, None));
        ordinary(launch(None, false, true, None));
        code_mode(launch(Some("marked"), false, false, None));
        ordinary(launch(Some("plain"), true, true, None));
        ordinary(launch(Some("marked"), true, true, Some("title")));
        ordinary(launch(None, true, true, Some("title")));

        let version = |patch| Some(semver::Version::new(2, 1, patch));
        assert!(!runs_code_mode_headless(None));
        assert!(!runs_code_mode_headless(version(330).as_ref()));
        assert!(runs_code_mode_headless(version(331).as_ref()));
    }

    #[test]
    fn a_chats_run_is_told_when_to_say_it_waits_and_nothing_else_is() {
        let harness = ClaudeHarness::new();
        let launched = |request: &RunRequest| -> Vec<String> {
            harness
                .launcher(std::path::Path::new("claude"))
                .command(request)
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let appended = |mcp: Option<zeron_proto::McpServer>, instructions: Option<&str>| {
            let mut request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
            request.mcp = mcp;
            request.system_instructions = instructions.map(str::to_owned);
            let args = launched(&request);
            args.iter()
                .position(|a| a == "--append-system-prompt")
                .map(|i| args[i + 1].clone())
        };
        let server = |env: &[(&str, &str)]| zeron_proto::McpServer {
            name: "zeron".into(),
            command: "/opt/zeron/zeron".into(),
            args: vec!["mcp".into(), "--chat".into(), "c1".into()],
            env: env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            http: None,
        };
        let chat = (zeron_proto::McpServer::CHAT_ID_ENV, "c1");
        let waits = (zeron_proto::McpServer::WAITS_ON_BACKGROUND_ENV, "1");
        assert_eq!(
            appended(Some(server(&[chat, waits])), None).as_deref(),
            Some(zeron_proto::McpServer::WAIT_ON_BACKGROUND_NOTE)
        );
        assert_eq!(
            appended(Some(server(&[chat, waits])), Some("guide")).as_deref(),
            Some("guide")
        );
        assert_eq!(appended(None, Some("guide")).as_deref(), Some("guide"));
        assert_eq!(appended(Some(server(&[chat])), None), None);
        assert_eq!(appended(Some(server(&[waits])), None), None);
        assert_eq!(appended(Some(server(&[])), None), None);
        assert_eq!(appended(None, None), None);

        let mut cli = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
        cli.zeron_mcp_only = true;
        cli.system_instructions = Some("use zeron tool".into());
        cli.disable_native_subagents = true;
        let args = launched(&cli);
        let after = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .map(|i| args[i + 1].as_str())
        };
        assert_eq!(after("--append-system-prompt"), Some("use zeron tool"));
        assert_eq!(after("--disallowedTools"), Some("Agent,Task,Workflow"));
        if !managed_mcp_config() {
            assert_eq!(after("--mcp-config"), Some("{\"mcpServers\":{}}"));
            assert!(args.iter().any(|a| a == "--strict-mcp-config"));
        }
    }

    #[test]
    fn the_hook_rides_the_settings_with_or_without_zeron_server() {
        let harness = ClaudeHarness::new();
        let hook = "'/opt/zeron/zeron' 'hook' '--chat' 'c1' '--port' '4242'";
        let zeron = zeron_proto::McpServer {
            name: "zeron".into(),
            command: "/opt/zeron/zeron".into(),
            ..Default::default()
        };
        for mcp in [None, Some(zeron)] {
            let mut request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
            request.mcp = mcp;
            let mut launcher = harness.launcher(std::path::Path::new("claude"));
            launcher.hook = Some(hook.into());
            let cmd = launcher.command(&request);
            let args: Vec<String> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let at = args.iter().position(|a| a == "--settings").unwrap();
            let settings: Value = serde_json::from_str(&args[at + 1]).unwrap();
            for event in ["PreCompact", "SessionStart"] {
                assert_eq!(
                    settings["hooks"][event][0]["hooks"][0]["command"], hook,
                    "{event} with mcp {:?}",
                    request.mcp.is_some()
                );
            }
            assert!(
                settings["hooks"].get("PostToolUse").is_none(),
                "no process per tool call"
            );
        }
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use serde_json::json;
    use zeron_proto::AccessMode;

    pub(super) fn request(permission_mode: AccessMode, plan: bool) -> RunRequest {
        RunRequest {
            mcp: None,
            prompt: "hi".into(),
            harness: None,
            model: None,
            reasoning: None,
            model_options: serde_json::Map::new(),
            cwd: "/work".into(),
            sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
            auto_approve: false,
            access: permission_mode,
            plan,
            code_mode: false,
            zeron_mcp_only: false,
            attachments: Vec::new(),
            worktree: None,
            branch: None,
            resume: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        }
    }

    #[test]
    fn plan_mode_launches_over_the_access_mode() {
        let mode_of = |request: &RunRequest| {
            let args = ClaudeHarness::launch_args(request, None, false);
            args.iter()
                .position(|a| a == "--permission-mode")
                .map(|i| args[i + 1].clone())
        };
        for mode in AccessMode::ALL {
            assert_eq!(mode_of(&request(mode, true)).as_deref(), Some("plan"));
        }
        assert_eq!(
            access_permission_mode(&request(AccessMode::AutoAcceptEdits, true)),
            "acceptEdits"
        );
        assert_eq!(
            access_permission_mode(&request(AccessMode::Supervised, true)),
            "default"
        );
    }

    #[test]
    fn plan_changes_reconfigure_the_live_process() {
        let harness = ClaudeHarness::new();
        let ask = request(AccessMode::Supervised, false);
        let planning = request(AccessMode::Supervised, true);
        assert!(!harness.same_runtime(&planning, &ask));
        assert!(harness.reconfigures_in_place(&planning, &ask));
        // A stricter CLI mode relaunches: a refused switch must not leave
        // the next prompt running with less asked.
        assert!(!harness.reconfigures_in_place(&ask, &planning));
        assert!(!harness.reconfigures_in_place(&ask, &request(AccessMode::FullAccess, false)));
        assert!(harness.supports_plan());
    }

    #[test]
    fn tool_calls_ask_unless_the_mode_is_full_and_plans_always_ask() {
        let bash = json!({"command": "cargo test", "description": "Run tests"});
        let edit = json!({"file_path": "/work/src/lib.rs", "old_string": "a"});
        let notebook = json!({"notebook_path": "/work/a.ipynb"});
        let ask = |tool: &str, input: &Value, mode: AccessMode| {
            approval_question(tool, None, None, input, mode).map(|q| q.question)
        };
        for tool in ["Bash", "Edit", "WebFetch", "mcp__x__y"] {
            assert_eq!(ask(tool, &bash, AccessMode::FullAccess), None, "{tool}");
        }
        assert!(ask("ExitPlanMode", &bash, AccessMode::FullAccess).is_some());
        assert_eq!(
            ask("Bash", &bash, AccessMode::AutoAcceptEdits).as_deref(),
            Some("Claude wants to run `cargo test`. Allow it?")
        );
        assert_eq!(
            ask("Write", &edit, AccessMode::Supervised).as_deref(),
            Some("Claude wants to modify /work/src/lib.rs. Allow it?")
        );
        assert_eq!(
            ask("NotebookEdit", &notebook, AccessMode::Supervised).as_deref(),
            Some("Claude wants to modify /work/a.ipynb. Allow it?")
        );
        let mcp = approval_question(
            "mcp__linear__search",
            Some("search (linear)"),
            Some("Find the bug"),
            &json!({}),
            AccessMode::Supervised,
        )
        .unwrap();
        assert_eq!(mcp.header, "Approve tool");
        assert_eq!(
            mcp.question,
            "Claude wants to use search (linear) (Find the bug). Allow it?"
        );
        let plan = approval_question(
            "ExitPlanMode",
            None,
            None,
            &json!({"plan": "p"}),
            AccessMode::AutoAcceptEdits,
        )
        .unwrap();
        assert_eq!(
            plan.question,
            "Claude wants to start implementing its plan. Allow it?"
        );
        assert_eq!(plan.options, vec![approval::ALLOW, approval::DENY]);
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::*;

    #[test]
    fn an_npm_shim_resolves_to_the_native_cli_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("claude.cmd");
        std::fs::write(&shim, b"@echo off").unwrap();
        assert_eq!(native_beside_npm_shim(&shim), None);
        let bin = dir
            .path()
            .join("node_modules/@anthropic-ai/claude-code/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("claude.exe"), b"MZ").unwrap();
        assert_eq!(native_beside_npm_shim(&shim), Some(bin.join("claude.exe")));
        assert_eq!(native_beside_npm_shim(&dir.path().join("claude.exe")), None);
        assert_eq!(native_beside_npm_shim(&dir.path().join("claude")), None);
    }

    #[test]
    fn a_runs_own_config_dir_wins() {
        let mut env = std::collections::BTreeMap::new();
        env.insert("HOME".to_owned(), "/home/cloud".to_owned());
        assert_eq!(config_root(&env), PathBuf::from("/home/cloud/.claude"));
        env.insert("CLAUDE_CONFIG_DIR".to_owned(), "/cfg".to_owned());
        assert_eq!(config_root(&env), PathBuf::from("/cfg"));
        let instance = crate::LaunchOverrides {
            home: Some(PathBuf::from("/instance")),
            ..Default::default()
        };
        assert_eq!(
            config_root(&launch_env(&instance, &Default::default())),
            PathBuf::from("/instance")
        );
        assert_eq!(
            config_root(&launch_env(&instance, &env)),
            PathBuf::from("/cfg")
        );
        assert_eq!(
            user_settings(&instance, &Default::default()),
            PathBuf::from("/instance/settings.json")
        );
        assert_eq!(
            user_settings(&instance, &env),
            PathBuf::from("/cfg/settings.json")
        );
    }

    #[test]
    fn idle_stops_need_a_cli_that_reports_its_background_work() {
        let v = |text: &str| semver::Version::parse(text).unwrap();
        assert!(reports_background(Some(&v("2.1.312"))));
        assert!(reports_background(Some(&v("2.1.322"))));
        assert!(reports_background(Some(&v("2.2.0"))));
        assert!(!reports_background(Some(&v("2.1.311"))));
        assert!(!reports_background(None));
    }

    #[test]
    fn plugin_servers_load_beside_zeron_server_but_never_on_a_one_shot() {
        let mut request = access_tests::request(zeron_proto::AccessMode::FullAccess, false);
        request.extra_mcp = vec![zeron_proto::McpServer {
            name: "plugin-focus".into(),
            command: "/data/plugins/server".into(),
            args: vec![],
            env: Default::default(),
            http: None,
        }];
        let configs = |launcher: &Launcher, request: &RunRequest| -> Vec<String> {
            let cmd = launcher.command(request);
            let args: Vec<String> = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            args.windows(2)
                .filter(|pair| pair[0] == "--mcp-config")
                .map(|pair| pair[1].clone())
                .collect()
        };
        let harness = ClaudeHarness::new();
        let mut launcher = harness.launcher(std::path::Path::new("claude"));
        let alone = configs(&launcher, &request);
        assert_eq!(alone.len(), 1);
        assert!(alone[0].contains("plugin-focus"));
        request.mcp = Some(zeron_proto::McpServer {
            name: "zeron".into(),
            command: "/opt/zeron/zeron".into(),
            args: vec!["mcp".into()],
            env: Default::default(),
            http: None,
        });
        let both = configs(&launcher, &request);
        assert_eq!(both.len(), 1);
        assert!(both[0].contains("/opt/zeron/zeron") && both[0].contains("plugin-focus"));
        if let Some(zeron) = request.mcp.as_mut() {
            zeron.env.insert(
                zeron_proto::McpServer::TOKEN_ENV.into(),
                "secret-token".into(),
            );
        }
        let tokened = configs(&launcher, &request);
        assert_eq!(tokened.len(), 1);
        assert!(!tokened[0].contains("secret-token") && !tokened[0].starts_with('{'));
        launcher.one_shot = Some("title");
        let one_shot = configs(&launcher, &request);
        assert_eq!(one_shot, ["{\"mcpServers\":{}}"]);
    }
    #[test]
    fn mcp_servers_config_arg_adds_plugin_servers_beside_zeron() {
        let zeron = zeron_proto::McpServer {
            name: "zeron".into(),
            command: "/opt/zeron/zeron".into(),
            args: vec!["mcp".into()],
            env: Default::default(),
            http: None,
        };
        let extra = zeron_proto::McpServer {
            name: "plugin-focus".into(),
            command: "/data/plugins/.loaded/focus/0123/bin/server".into(),
            args: vec!["--stdio".into()],
            env: [("FOCUS".to_owned(), "1".to_owned())].into_iter().collect(),
            http: None,
        };
        assert_eq!(mcp_servers_config_arg(None, &[]), None);
        let both: Value = serde_json::from_str(
            &mcp_servers_config_arg(Some(&zeron), std::slice::from_ref(&extra)).unwrap(),
        )
        .unwrap();
        assert_eq!(both["mcpServers"]["zeron"]["command"], "/opt/zeron/zeron");
        let plugin = &both["mcpServers"]["plugin-focus"];
        assert_eq!(
            plugin["command"],
            "/data/plugins/.loaded/focus/0123/bin/server"
        );
        assert_eq!(plugin["args"], serde_json::json!(["--stdio"]));
        assert_eq!(plugin["env"]["FOCUS"], "1");
        let only: Value =
            serde_json::from_str(&mcp_servers_config_arg(None, &[extra]).unwrap()).unwrap();
        assert!(only["mcpServers"].get("zeron").is_none());
        assert!(only["mcpServers"].get("plugin-focus").is_some());
    }

    #[test]
    fn code_mode_repl_tool_execution_is_tracked_across_inner_sleeps() {
        let turn = crate::TurnControl::default();
        let feed = |line: &str| observe_tool_execution(&wire::parse_frame(line).unwrap(), &turn);

        // Parent message ending in tool_use starts the tool-execution phase
        // even when no `tool_use` block was emitted (Code Mode `REPL`).
        feed(r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_delta","delta":{"stop_reason":"tool_use"}}}"#);
        assert!(turn.running_tool());

        // Subagent stream events must not clear the parent's flag.
        feed(r#"{"type":"stream_event","parent_tool_use_id":"toolu_sub","event":{"type":"message_start"}}"#);
        assert!(turn.running_tool());

        // Next parent API request clears it.
        feed(r#"{"type":"system","subtype":"status","status":"requesting"}"#);
        assert!(!turn.running_tool());

        // Also clears on parent message_start or result when status is absent.
        feed(r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_delta","delta":{"stop_reason":"tool_use"}}}"#);
        assert!(turn.running_tool());
        feed(r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start"}}"#);
        assert!(!turn.running_tool());

        feed(r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_delta","delta":{"stop_reason":"tool_use"}}}"#);
        assert!(turn.running_tool());
        feed(r#"{"type":"result","subtype":"success"}"#);
        assert!(!turn.running_tool());

        // Subagent tool_use delta must not mark the parent as running a tool.
        feed(r#"{"type":"stream_event","parent_tool_use_id":"toolu_sub","event":{"type":"message_delta","delta":{"stop_reason":"tool_use"}}}"#);
        assert!(!turn.running_tool());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uncached_catalog_probes_cli_without_populating_caches() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let count_file = dir.path().join("calls.txt");
        let script = dir.path().join("fake-claude");
        let body = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"2.1.0\"\n  exit 0\nfi\necho 1 >> '{}'\nread -r _line\nprintf '%s\\n' '{{\"type\":\"control_response\",\"response\":{{\"request_id\":\"zeron-command-probe\",\"subtype\":\"success\",\"response\":{{\"models\":[{{\"value\":\"claude-opus-5-5\",\"displayName\":\"Opus 5.5\"}}]}}}}}}'\n",
            count_file.display()
        );
        std::fs::write(&script, body).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let harness = ClaudeHarness::new().with_executable(&script);
        let first = harness.model_catalog_uncached().await.unwrap();
        assert_eq!(first.source, "live");
        assert!(first.models.iter().any(|m| m.id == "claude-opus-5-5"));
        let second = harness.model_catalog_uncached().await.unwrap();
        assert_eq!(second.source, "live");
        let calls = std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count();
        assert_eq!(
            calls, 2,
            "uncached discovery must run live probe every time without populating in-memory caches"
        );
    }

    #[tokio::test]
    async fn load_image_blocks_bounds_huge_non_image_and_special_files() {
        let dir = tempfile::tempdir().unwrap();

        let png = dir.path().join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\npayload").unwrap();

        let huge = dir.path().join("dump.bin");
        let file = std::fs::File::create(&huge).unwrap();
        file.set_len(2 * 1024 * 1024 * 1024).unwrap();
        drop(file);

        let huge_png = dir.path().join("huge.png");
        let file = std::fs::File::create(&huge_png).unwrap();
        file.set_len(MAX_INLINE_IMAGE_BYTES + 1).unwrap();
        drop(file);

        let empty_png = dir.path().join("empty.png");
        std::fs::write(&empty_png, b"").unwrap();

        let mut paths = vec![
            huge.display().to_string(),
            huge_png.display().to_string(),
            empty_png.display().to_string(),
            png.display().to_string(),
        ];

        #[cfg(unix)]
        {
            let zero = dir.path().join("zero.png");
            std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
            paths.push(zero.display().to_string());
        }

        let blocks = load_image_blocks(&paths).await;
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].media_type, "image/png");
    }
}

/// Track Claude's parent-feed tool execution phase on [`TurnControl`].
/// Claude Code Mode suppresses the outer `REPL` `tool_use` frame on
/// `stream-json` and emits only inner `host-row` calls, so `open_tools`
/// drops to 0 while the script sleeps between calls.
fn observe_tool_execution(frame: &Frame, turn: &crate::TurnControl) {
    match frame {
        Frame::StreamEvent(ev) if ev.parent_tool_use_id.is_none() => match ev.event.kind.as_str() {
            "message_delta" if ev.event.delta.stop_reason.as_deref() == Some("tool_use") => {
                turn.set_running_tool(true);
            }
            "message_start" => {
                turn.set_running_tool(false);
            }
            _ => {}
        },
        Frame::System(system)
            if system.subtype == "status" && system.status.as_deref() == Some("requesting") =>
        {
            turn.set_running_tool(false);
        }
        Frame::Result(_) => {
            turn.set_running_tool(false);
        }
        _ => {}
    }
}
