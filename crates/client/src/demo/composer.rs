use std::sync::Arc;

use chrono::{Duration, Utc};
use serde_json::Value;
use zeron_doc::{DocError, MessagePart, MessageRole, SessionDoc, SubagentStatus};
use zeron_proto::invocation::Skill;
use zeron_proto::prediction::ComposerPrediction;
use zeron_proto::{
    AgentProfile, BackgroundTask, BackgroundTaskKind, Chat, ChatConfig, CompactPlan, HarnessId,
    ProviderInstance, ReasoningLevel, Session, SessionStats, SessionStatus, SlashCommand,
    SlashCommandKind, ToolCall,
};
use zeron_rpc::methods;

use super::transcripts::{PHONE, entry, text, tool};
use crate::client::ClientInner;
use crate::error::ClientError;
use crate::session::SessionCore;

const DEMO_SHELL: &str = "shell-mobile-tests";

pub(super) fn prediction(chat_id: &str) -> Option<ComposerPrediction> {
    (chat_id == "chat-home").then(|| ComposerPrediction {
        entry_id: "demo-prediction".into(),
        text: "Run the iOS layout tests on the simulator".into(),
    })
}

pub(super) fn seed_meta(chat_id: &str, doc: &SessionDoc, now: i64) -> Result<(), DocError> {
    if chat_id != "chat-home" {
        return Ok(());
    }
    doc.update_context_usage(Some(184_312), Some(200_000))?;
    for entry in subagent_turn(now) {
        doc.push_message(&entry)?;
    }
    doc.record_session_stats(&SessionStats {
        turns: 14,
        steps: 212,
        llm_ms: 1_284_000,
        tool_ms: 402_000,
        ttft_ms: 26_600,
        ttft_count: 14,
        output_tokens: 61_400,
        usage_llm_ms: 1_284_000,
        input_tokens: 38_200,
        cache_read_tokens: 2_914_000,
        cache_write_tokens: 186_300,
        cache_ttl_secs: Some(3600),
        cache_touched_at: Some(now - 8 * 60_000),
        cost_micros: 4_870_000,
        cost_estimated: true,
        ..Default::default()
    })
}

pub(super) fn invocation_catalog(
    method: &str,
    params: &Value,
) -> Option<crate::error::Result<Value>> {
    let command = |name: &str, description: &str, input_hint: Option<&str>| SlashCommand {
        name: name.into(),
        description: description.into(),
        input_hint: input_hint.map(Into::into),
        kind: SlashCommandKind::BuiltIn,
    };
    let skill = |root: &str, name: &str, description: &str| Skill {
        name: name.into(),
        path: format!("/Users/demo/{root}/skills/{name}/SKILL.md"),
        description: description.into(),
        enabled: true,
        command: None,
    };
    let harness = params["harness"].as_str().unwrap_or_default();
    let reply = match (method, harness) {
        (zeron_rpc::methods::LIST_COMMANDS, "antigravity") => {
            return Some(Err(ClientError::HostError(
                "command discovery timeout".into(),
            )));
        }
        (zeron_rpc::methods::LIST_COMMANDS, "codex") => serde_json::to_value(vec![
            command(
                "init",
                "Create an AGENTS.md file with instructions for Codex",
                None,
            ),
            command("review", "Review my current changes and find issues", None),
            command("diff", "Show git diff (including untracked files)", None),
            command("mention", "Mention a file", None),
            command(
                "status",
                "Show current session configuration and token usage",
                None,
            ),
            command(
                "approvals",
                "Choose what Codex can do without approval",
                None,
            ),
            command("new", "Start a new chat during a conversation", None),
            command("quit", "Exit Codex", None),
        ]),
        (zeron_rpc::methods::LIST_COMMANDS, "opencode") => serde_json::to_value(vec![
            command("init", "Create or update AGENTS.md", None),
            command("undo", "Undo the last message and its file changes", None),
            command("redo", "Redo a previously undone message", None),
            command("share", "Share the current session", None),
            command("models", "List available models", None),
            command("help", "Show the help dialog", None),
        ]),
        (zeron_rpc::methods::LIST_COMMANDS, "pi") => serde_json::to_value(vec![
            command("session", "Show session info and stats", None),
            command("tree", "Navigate the session tree", None),
            command("fork", "Fork from a previous message", None),
            command("export", "Export the session to HTML", Some("path")),
            command("hotkeys", "Show all keyboard shortcuts", None),
        ]),
        (zeron_rpc::methods::LIST_COMMANDS, "acp") => serde_json::to_value(vec![
            command("memory", "Manage memory", Some("show|add|refresh")),
            command("tools", "List available tools", None),
            command("mcp", "List configured MCP servers and tools", None),
            command("stats", "Check session stats", None),
        ]),
        (zeron_rpc::methods::LIST_COMMANDS, "cursor") => {
            serde_json::to_value(Vec::<SlashCommand>::new())
        }
        (zeron_rpc::methods::LIST_COMMANDS, _) => serde_json::to_value(vec![
            command(
                "clear",
                "Clear conversation history and free up context",
                None,
            ),
            command(
                "context",
                "Visualize current context usage as a colored grid",
                None,
            ),
            command("config", "Open config panel", None),
            command("model", "Set the AI model for Claude Code", Some("model")),
            command("usage", "Show plan usage limits", None),
            command("mcp", "Manage MCP servers", None),
            command("review", "Review a pull request", Some("pr")),
            command(
                "init",
                "Initialize a CLAUDE.md file with codebase documentation",
                None,
            ),
            command(
                "cost",
                "Show the total cost and duration of the current session",
                None,
            ),
        ]),
        (zeron_rpc::methods::LIST_SKILLS, "pi" | "cursor") => {
            serde_json::to_value(None::<Vec<Skill>>)
        }
        (zeron_rpc::methods::LIST_SKILLS, "codex") => serde_json::to_value(Some(vec![
            skill(
                ".codex",
                "gh-fix-ci",
                "Debug and fix failing GitHub Actions checks",
            ),
            skill(
                ".codex",
                "playwright",
                "Drive a real browser from the terminal",
            ),
        ])),
        (zeron_rpc::methods::LIST_SKILLS, "opencode") => {
            serde_json::to_value(Some(Vec::<Skill>::new()))
        }
        (zeron_rpc::methods::LIST_SKILLS, _) => serde_json::to_value(Some(vec![
            skill(
                ".claude",
                "frontend-design",
                "Create distinctive, production-grade frontend interfaces",
            ),
            skill(
                ".claude",
                "release-notes",
                "Draft release notes from merged changes",
            ),
            skill(".claude", "pdf", "Read, create and edit PDF files"),
        ])),
        (zeron_rpc::methods::HARNESS_COMPACTION, harness) => Ok(serde_json::json!({
            "compaction": if harness == "cursor" { "none" } else { "native" },
            "branching": true,
        })),
        _ => return None,
    };
    Some(reply.map_err(|e| ClientError::HostError(e.to_string())))
}

pub(super) fn continue_in_new_thread(
    client: &Arc<ClientInner>,
    params: &Value,
) -> crate::error::Result<Value> {
    let source_id = params["sourceChatId"].as_str().unwrap_or_default();
    let source = client
        .workspace
        .chat(source_id)
        .ok_or_else(|| ClientError::NotFound(source_id.to_owned()))?;
    let mut config = source.config.clone();
    if let (Some(config), Ok(harness), Some(model)) = (
        config.as_mut(),
        serde_json::from_value::<HarnessId>(params["harness"].clone()),
        params["model"].as_str(),
    ) {
        if config.harness != harness {
            config.reasoning = None;
            config.model_options.clear();
        }
        config.harness = harness;
        config.model = Some(model.to_owned());
    }
    let space = params["targetSpaceId"].as_str().and_then(|id| {
        client
            .workspace
            .snapshot()
            .projects
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p.id.clone(), p.path.clone()))
    });
    let seed = source.title.clone().unwrap_or_else(|| "chat".into());
    let chat = Chat {
        id: params["chatId"].as_str().unwrap_or_default().to_owned(),
        title: Some(format!("{seed} (cont.)")),
        config,
        last_message_preview: None,
        last_reply_preview: None,
        last_message_at: None,
        created_at: chrono::Utc::now(),
        harness_session_id: None,
        last_seen_at: None,
        sidechat_source_chat_id: None,
        created_by_chat_id: None,
        child_kind: None,
        forked_from_chat_id: None,
        delegation: None,
        settle: None,
        work_tree: None,
        unsettled_at: None,
        ..match space {
            Some((space_id, path)) => Chat {
                space_id: Some(space_id),
                cwd: Some(path),
                branch: None,
                checkout_id: None,
                ..source
            },
            None => source,
        }
    };
    client.registry_write(|doc| doc.upsert_chat(&chat))?;
    Ok(serde_json::to_value(chat).unwrap_or_default())
}

pub(super) fn create_sidechat(
    client: &Arc<ClientInner>,
    params: &Value,
) -> crate::error::Result<Value> {
    let source_id = params["sourceChatId"].as_str().unwrap_or_default();
    let source = client
        .workspace
        .chat(source_id)
        .ok_or_else(|| ClientError::NotFound(source_id.to_owned()))?;
    if source.sidechat_source_chat_id.is_some() {
        return Err(ClientError::HostError(
            "nested sidechats are not supported".into(),
        ));
    }
    let seed = source.title.clone().unwrap_or_else(|| "chat".into());
    let chat = Chat {
        id: params["chatId"].as_str().unwrap_or_default().to_owned(),
        title: Some(format!("Sidechat: {seed}")),
        sidechat_source_chat_id: Some(source_id.to_owned()),
        last_message_preview: None,
        last_reply_preview: None,
        last_message_at: None,
        created_at: chrono::Utc::now(),
        harness_session_id: None,
        last_seen_at: None,
        created_by_chat_id: None,
        child_kind: None,
        forked_from_chat_id: None,
        delegation: None,
        settle: None,
        work_tree: None,
        unsettled_at: None,
        ..source
    };
    client.registry_write(|doc| doc.upsert_chat(&chat))?;
    Ok(serde_json::to_value(chat).unwrap_or_default())
}

fn spawn(id: &str, task: &str, model: &str, status: SubagentStatus) -> MessagePart {
    let mut part = tool(
        id,
        ToolCall::Unknown {
            name: format!("Agent: {task}"),
            input: Some(serde_json::json!({ "description": task, "model": model })),
        },
        false,
        None,
    );
    if let MessagePart::Tool {
        subagent_ref,
        subagent_status,
        ..
    } = &mut part
    {
        *subagent_ref = Some(format!("chat-home--sub--{id}"));
        *subagent_status = Some(status);
    }
    part
}

fn subagent_turn(now: i64) -> Vec<zeron_doc::SessionMessageEntry> {
    let host = super::fixtures::MAC;
    vec![
        entry(
            "m-agents-ask",
            MessageRole::User,
            PHONE,
            now - 260_000,
            vec![text(
                "t0",
                "Audit the composer pickers and the sheet layout in parallel.",
            )],
        ),
        entry(
            "m-agents-1",
            MessageRole::Assistant,
            host,
            now - 252_000,
            vec![spawn(
                "spawn-layout",
                "Check the sheet layout",
                "gpt-5.5",
                SubagentStatus::Done,
            )],
        ),
        entry(
            "m-agents-2",
            MessageRole::Assistant,
            host,
            now - 72_000,
            vec![
                spawn(
                    "spawn-pickers",
                    "Audit the composer pickers",
                    "sonnet-5",
                    SubagentStatus::Running,
                ),
                spawn(
                    "spawn-drafts",
                    "Trace the draft restore path",
                    "sonnet-5",
                    SubagentStatus::Running,
                ),
                spawn(
                    "spawn-keyboard",
                    "Reproduce the composer jump when the keyboard rises over a four-line draft",
                    "gpt-5.5",
                    SubagentStatus::Failed,
                ),
            ],
        ),
    ]
}

pub(super) fn subagent_transcript(doc_id: &str) -> Vec<zeron_doc::SessionMessageEntry> {
    if doc_id != "chat-home--sub--spawn-pickers" {
        return Vec::new();
    }
    vec![entry(
        "m-pickers-nested",
        MessageRole::Assistant,
        super::fixtures::MAC,
        chrono::Utc::now().timestamp_millis() - 40_000,
        vec![spawn(
            "spawn-picker-hits",
            "Measure the picker hit areas",
            "haiku",
            SubagentStatus::Running,
        )],
    )]
}

pub(super) fn background_session(chat_id: &str) -> Option<Session> {
    if chat_id == "chat-blog" {
        return Some(Session {
            blocked_on_wait: false,
            goal: None,
            goal_clear_owed: false,
            last_completed_turn: None,
            chat_id: chat_id.into(),
            device_id: super::fixtures::STUDIO.into(),
            status: SessionStatus::Idle,
            held_by_subagents: false,
            compacting: false,
            compact_hold: None,
            background_tasks: Vec::new(),
            started_at: None,
            updated_at: Utc::now(),
            running_subagents: 0,
            running_subagent_models: Vec::new(),
            compact_plan: Some(CompactPlan::Agent),
            last_turn_outcome: None,
            terminal_activity: None,
            waiting: None,
        });
    }
    (chat_id == "chat-home").then(|| Session {
        blocked_on_wait: false,
        goal: None,
        goal_clear_owed: false,
        last_completed_turn: None,
        chat_id: chat_id.into(),
        device_id: super::fixtures::MAC.into(),
        status: SessionStatus::Working,
        held_by_subagents: true,
        compacting: false,
        compact_hold: None,
        background_tasks: vec![BackgroundTask {
            id: DEMO_SHELL.into(),
            kind: BackgroundTaskKind::Shell,
            command: "cargo test -p zeron-mobile".into(),
            description: Some("Run the mobile tests".into()),
            started_at: Utc::now() - Duration::seconds(41),
            output_path: Some("/tmp/zeron-demo/shell-mobile-tests.log".into()),
        }],
        started_at: None,
        updated_at: Utc::now(),
        running_subagents: 3,
        running_subagent_models: Vec::new(),
        compact_plan: Some(CompactPlan::Idle {
            at: (Utc::now() + Duration::minutes(38)).timestamp_millis(),
        }),
        last_turn_outcome: None,
        terminal_activity: None,
        waiting: None,
    })
}

pub(super) fn shell_output(task_id: &str) -> Vec<String> {
    if task_id != DEMO_SHELL {
        return Vec::new();
    }
    [
        "   Compiling zeron-client v0.1.0",
        "   Compiling zeron-mobile v0.1.0",
        "    Finished `test` profile [unoptimized + debuginfo] target(s) in 38.2s",
        "     Running unittests src/lib.rs (target/debug/deps/zeron_mobile-5f1c)",
        "running 214 tests",
        "test client_ffi::composer::tests::roster_labels ... ok",
        "test client_ffi::composer::tests::stop_routes_by_kind ... ok",
    ]
    .map(str::to_owned)
    .to_vec()
}

pub(super) fn stop_background_task(
    core: &SessionCore,
    params: &Value,
) -> crate::error::Result<Value> {
    let task_id = params["taskId"].as_str().unwrap_or_default();
    if !core.write(|doc| doc.update_subagent_chip(task_id, None, Some("stopped"), None))? {
        core.drop_background_task(task_id);
    }
    Ok(serde_json::json!({}))
}

const REVIEWER: &str = "ios-reviewer";
const FAILING_INSTANCE: &str = "codex_work";
pub(super) const ACP_INSTANCE: &str = "acp_gemini_cli";
pub(super) const ACP_ICON: &str = "/demo/registry-icons/gemini.svg";

pub(super) fn icon(path: &str) -> Option<Vec<u8>> {
    (path == ACP_ICON).then(|| {
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="currentColor" d="M12 2c.6 5.4 4.6 9.4 10 10-5.4.6-9.4 4.6-10 10-.6-5.4-4.6-9.4-10-10 5.4-.6 9.4-4.6 10-10z"/></svg>"#.to_vec()
    })
}

fn reviewer_tools() -> Vec<String> {
    vec!["WebFetch".into(), "NotebookEdit".into()]
}

pub(super) fn profiles() -> Vec<AgentProfile> {
    vec![
        AgentProfile {
            id: REVIEWER.into(),
            name: "iOS reviewer".into(),
            harness: HarnessId::ClaudeCode,
            model: Some("claude-sonnet-5".into()),
            reasoning: Some(ReasoningLevel::High),
            access: None,
            model_options: Default::default(),
            notes: "UIKit layout and accessibility review".into(),
            instructions: String::new(),
            disabled_tools: reviewer_tools(),
            by_agent: false,
        },
        AgentProfile {
            id: "planner".into(),
            name: "Planner".into(),
            harness: HarnessId::Codex,
            model: None,
            reasoning: Some(ReasoningLevel::Max),
            access: Some(zeron_proto::AccessMode::Supervised),
            model_options: Default::default(),
            notes: String::new(),
            instructions: "Plan first; do not edit files.".into(),
            disabled_tools: Vec::new(),
            by_agent: false,
        },
    ]
}

/// chat-home's effort has moved off the reviewer profile's, so its menu shows Edited.
pub(super) fn with_profile(chat_id: &str, mut config: ChatConfig) -> ChatConfig {
    if chat_id == "chat-home" {
        config.profile_id = Some(REVIEWER.into());
        config.disabled_tools = reviewer_tools();
    }
    if chat_id == "chat-old-1" {
        config.profile_id = Some(super::fixtures::BOT_REVIEWER.into());
    }
    config
}

pub(super) fn instances() -> Vec<ProviderInstance> {
    let instance = |id: &str, driver, label: &str, accent: &str| ProviderInstance {
        id: id.into(),
        driver,
        label: label.into(),
        accent: Some(accent.into()),
        config: Default::default(),
    };
    vec![
        instance(
            "claude_personal",
            HarnessId::ClaudeCode,
            "Claude · Personal",
            "#46a758",
        ),
        instance(
            FAILING_INSTANCE,
            HarnessId::Codex,
            "Codex · Work",
            "#3e9cf0",
        ),
    ]
}

pub(super) fn instance_models(method: &str, params: &Value) -> Option<crate::error::Result<Value>> {
    if method != methods::LIST_MODELS {
        return None;
    }
    let instance = params["instanceId"].as_str()?;
    if instance == FAILING_INSTANCE {
        return Some(Err(ClientError::HostError(
            "model discovery timeout: timed out after 20s".into(),
        )));
    }
    let harness = params["harness"].as_str().unwrap_or_default();
    Some(Ok(serde_json::to_value(crate::catalog::fallback_models(
        harness,
    ))
    .unwrap_or_default()))
}



