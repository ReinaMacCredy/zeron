//! Zeron's `advisor` tool, for harnesses without a native advisor (Claude
//! Code has its own). The advisor reads the calling chat's whole transcript
//! and answers in one tool-less turn on the model Settings names.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use zeron_doc::{MessagePart, MessageRole, SessionMessageEntry};
use zeron_proto::{HarnessId, Model, ReasoningLevel, ToolCall, ToolDiff};

use crate::EngineError;
use crate::registry::HarnessRegistry;
use crate::titles::{OneShot, run_one_shot};

/// Under Codex's `tool_timeout_sec` (62 min) and Claude's MCP_TOOL_TIMEOUT (30 min).
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// An agent update holds the lease; the calling turn waits this long, not until the update ends.
const LEASE_WAIT: Duration = Duration::from_secs(2 * 60);
/// About 120k-160k tokens: room for the answer in a 200k window, the smallest the advisors have.
const TRANSCRIPT_BUDGET: usize = 480_000;
/// Codex keeps about this much of a command's output in its own context.
const TOOL_OUTPUT_CAP: usize = 16_000;

/// Each tool call's output and diff as the run journal keeps them, by part id.
pub(crate) type JournaledTools = HashMap<String, (Option<String>, Option<ToolDiff>)>;

/// What Claude Code tells its agent about its own advisor, word for word but
/// for the parameter line.
pub(crate) const GUIDANCE: &str = "# Advisor Tool

You have access to an `advisor` tool backed by a stronger reviewer model. Its only parameter, `question`, is optional -- when you call advisor(), your entire conversation history is automatically forwarded, so use `question` only to say what you are unsure of. They see the task, every tool call you've made, every result you've seen.

Call advisor BEFORE substantive work -- before writing, before committing to an interpretation, before building on an assumption. If the task requires orientation first (finding files, fetching a source, seeing what's there), do that, then call advisor. Orientation is not substantive work. Writing, editing, and declaring an answer are.

Also call advisor:
- When you believe the task is complete. BEFORE this call, make your deliverable durable: write the file, save the result, commit the change. The advisor call takes time; if the session ends during it, a durable result persists and an unwritten one doesn't.
- When stuck -- errors recurring, approach not converging, results that don't fit.
- When considering a change of approach.

On tasks longer than a few steps, call advisor at least once before committing to an approach and once before declaring done. On short reactive tasks where the next action is dictated by tool output you just read, you don't need to keep calling -- the advisor adds most of its value on the first call, before the approach crystallizes.

Give the advice serious weight. If you follow a step and it fails empirically, or you have primary-source evidence that contradicts a specific claim (the file says X, the paper states Y), adapt. A passing self-test is not evidence the advice is wrong -- it's evidence your test doesn't check what the advice is checking.

If you've already retrieved data pointing one way and the advisor points another: don't silently switch. Surface the conflict in one more advisor call -- \"I found X, you suggest Y, which constraint breaks the tie?\" The advisor saw your evidence but may have underweighted it; a reconcile call is cheaper than committing to the wrong branch.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Advice {
    pub advice: String,
    pub harness: HarnessId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

pub(crate) fn transcript(entries: &[Arc<SessionMessageEntry>], journal: &JournaledTools) -> String {
    let blocks: Vec<String> = entries
        .iter()
        .flat_map(|entry| render(entry, journal))
        .map(|block| clip_middle(&block, TRANSCRIPT_BUDGET / 4))
        .collect();
    fit(blocks, TRANSCRIPT_BUDGET)
}

/// Tools whose inputs and outputs Zeron keeps out of every transcript: what
/// was typed on the computer or in a terminal, and a delegated prompt.
fn withheld(call: &ToolCall) -> bool {
    zeron_proto::delegation::is_delegating_command(call)
        || matches!(call, ToolCall::Mcp { server, tool, .. }
            if server == "zeron" && zeron_proto::delegation::is_withheld_cli_tool_name(tool))
}

pub(crate) fn tool_ids<'a>(entries: impl IntoIterator<Item = &'a SessionMessageEntry>) -> HashSet<&'a str> {
    entries
        .into_iter()
        .flat_map(|entry| &entry.parts)
        .filter_map(|part| match part {
            MessagePart::Tool { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

/// Secrets out, the way a command's kept output is redacted.
fn redacted(call: &ToolCall, text: &str) -> Option<String> {
    match call {
        ToolCall::Exec { command } => zeron_doc::redact_exec_output(command, text),
        _ => {
            Some(zeron_proto::redact::redact_command_output(text)).filter(|t| !t.trim().is_empty())
        }
    }
}

/// A tool part's call, output and diff, the last two cut to `cap` bytes each; none for other parts.
pub(crate) fn tool_block(part: &MessagePart, journal: &JournaledTools, cap: usize) -> Option<String> {
    let MessagePart::Tool {
        id,
        call,
        is_error,
        resolved,
        output,
        output_bytes,
        exit_code,
        subagent_tail,
        privacy_suppressed,
        ..
    } = part
    else {
        return None;
    };
    let journaled = journal
        .get(id)
        .filter(|_| !*privacy_suppressed && !withheld(call));
    let (output, diff) = match journaled {
        Some((kept, diff)) => (kept.as_ref().or(output.as_ref()), diff.as_ref()),
        None => (output.as_ref(), None),
    };
    let mut tool = format!(
        "[tool call] {}",
        zeron_proto::redact::redact_command_output(
            &serde_json::to_string(call).unwrap_or_default()
        )
    );
    let status = match (exit_code, is_error) {
        (Some(code), _) => format!(", exit {code}"),
        (None, true) => ", failed".into(),
        (None, false) => String::new(),
    };
    match output.and_then(|o| redacted(call, o.trim())) {
        Some(text) => {
            let text = clip_middle(&text, cap);
            tool.push_str(&format!("\n[tool output{status}] {text}"));
        }
        _ if !resolved => tool.push_str("\n[still running]"),
        _ if diff.is_some() => {}
        _ => tool.push_str(&match output_bytes {
            Some(bytes) => format!("\n[tool output{status}: not kept, {bytes} bytes]"),
            None => format!("\n[tool output{status}: not kept]"),
        }),
    }
    if let Some(diff) = diff {
        let unified = similar::TextDiff::from_lines(
            diff.old_text.as_deref().unwrap_or_default(),
            diff.new_text.as_str(),
        )
        .unified_diff()
        .context_radius(3)
        .to_string();
        let unified = zeron_proto::redact::redact_command_output(&unified);
        tool.push_str(&format!(
            "\n[diff of {}] {}",
            diff.path,
            clip_middle(&unified, cap)
        ));
    }
    if let Some(tail) = subagent_tail.as_deref().filter(|t| !t.trim().is_empty()) {
        tool.push_str(&format!("\n[subagent's latest words] {}", tail.trim()));
    }
    Some(tool)
}

/// An entry's parts, one block each, the first under the entry's role.
fn render(entry: &SessionMessageEntry, journal: &JournaledTools) -> Vec<String> {
    let mut blocks = Vec::new();
    for part in &entry.parts {
        let line = match part {
            MessagePart::Tool {
                call,
                resolved: false,
                ..
            } if call.is_advisor() => "[advisor call: the one you are answering now]".into(),
            MessagePart::Text { text, .. } if !text.trim().is_empty() => text.trim().to_owned(),
            MessagePart::Reasoning { text, .. } if !text.trim().is_empty() => {
                format!("[thinking] {}", text.trim())
            }
            MessagePart::Image { name, .. } => format!("[image: {name}]"),
            MessagePart::Visual { title, .. } => format!("[visual: {title}]"),
            MessagePart::Page { html_render, .. } => format!("[page: {}]", html_render.title),
            MessagePart::Compaction { .. } => "[the chat's context was compacted here]".into(),
            MessagePart::Switch { from, to, .. } => format!("[model switched from {from} to {to}]"),
            MessagePart::Error { message, .. } => format!("[error] {message}"),
            MessagePart::Input {
                questions, answers, ..
            } => format!(
                "[question to the person] {}\n[answer] {}",
                serde_json::to_string(questions).unwrap_or_default(),
                answers
                    .as_ref()
                    .map_or("(none yet)".into(), |a| serde_json::to_string(a)
                        .unwrap_or_default()),
            ),
            MessagePart::Tool { .. } => match tool_block(part, journal, TOOL_OUTPUT_CAP) {
                Some(block) => block,
                None => continue,
            },
            _ => continue,
        };
        blocks.push(line);
    }
    if let Some(first) = blocks.first_mut() {
        let role = match entry.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
        };
        *first = format!("### {role}\n{first}");
    }
    blocks
}

/// The first part (the task) and as many of the newest parts as fit.
fn fit(blocks: Vec<String>, budget: usize) -> String {
    let total: usize = blocks.iter().map(|b| b.len() + 2).sum();
    if total <= budget || blocks.len() < 2 {
        return blocks.join("\n\n");
    }
    let mut left = budget.saturating_sub(blocks[0].len());
    let mut tail = Vec::new();
    for block in blocks[1..].iter().rev() {
        if block.len() + 2 > left {
            break;
        }
        left -= block.len() + 2;
        tail.push(block.as_str());
    }
    tail.reverse();
    let omitted = blocks.len() - 1 - tail.len();
    let mut out = blocks[0].clone();
    out.push_str(&format!(
        "\n\n[{omitted} parts left out here to fit the advisor's context]"
    ));
    for block in tail {
        out.push_str("\n\n");
        out.push_str(block);
    }
    out
}

pub(crate) fn clip_middle(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let head = text.floor_char_boundary(max / 2);
    let tail = text.ceil_char_boundary(text.len() - max / 2);
    format!(
        "{}\n[{} bytes left out]\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

fn prompt(transcript: &str, question: Option<&str>, cwd: Option<&str>) -> String {
    let asked = match question.map(str::trim).filter(|q| !q.is_empty()) {
        Some(question) => format!(
            "The agent's question (JSON string):\n{}",
            serde_json::to_string(question).unwrap_or_default()
        ),
        None => "The agent asked no question: review the run.".into(),
    };
    let folder = match cwd {
        Some(cwd) => format!(
            "The agent works in this folder (JSON string): {}",
            serde_json::to_string(cwd).unwrap_or_default()
        ),
        None => "The agent's folder is not known.".into(),
    };
    format!(
        "{asked}\n\n{folder}\n\nThe chat's transcript, oldest first (JSON string):\n{}",
        serde_json::to_string(transcript).unwrap_or_default()
    )
}

/// The strongest model a catalog offers: Fable, then Opus, then the harness's default.
fn strongest(models: &[Model]) -> Option<String> {
    let named = |tier: &str| {
        models.iter().find(|m| {
            format!("{} {}", m.id, m.label)
                .to_lowercase()
                .contains(tier)
        })
    };
    named("fable")
        .or_else(|| named("opus"))
        .or_else(|| models.iter().find(|m| m.default))
        .or(models.first())
        .map(|m| m.id.clone())
}

fn reasoning(models: &[Model], model: Option<&str>) -> Option<ReasoningLevel> {
    let levels = &models
        .iter()
        .find(|m| Some(m.id.as_str()) == model)?
        .reasoning_levels;
    [ReasoningLevel::High, ReasoningLevel::Medium]
        .into_iter()
        .find(|level| levels.contains(level))
}

pub(crate) async fn consult(
    registry: &HarnessRegistry,
    caller: HarnessId,
    cwd: Option<&str>,
    transcript: &str,
    question: Option<&str>,
) -> Result<Advice, EngineError> {
    let settings = registry.advisor_settings();
    let enabled = registry.enabled_set();
    let chosen = settings
        .harness
        .filter(|id| zeron_harness::one_shot_by_default(*id));
    let harness_id = chosen
        .or_else(|| {
            [HarnessId::ClaudeCode, caller]
                .into_iter()
                .find(|id| zeron_harness::one_shot_by_default(*id) && enabled.contains(id))
        })
        .ok_or_else(|| {
            EngineError::Other(
                "No agent on this device can answer as the advisor: choose one in Settings > Tools"
                    .into(),
            )
        })?;
    let harness = registry
        .resolve(harness_id)
        .map_err(|e| EngineError::Other(format!("The advisor's agent is unavailable: {e}")))?;
    let lease = Arc::new(lease_within(registry, harness_id, LEASE_WAIT).await?);
    let models = tokio::time::timeout(
        Duration::from_secs(20),
        crate::registry::models_with_lease(harness.clone(), lease.clone()),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let model = settings
        .model
        .filter(|_| chosen.is_some())
        .or_else(|| strongest(&models));
    let reply = run_one_shot(
        registry,
        harness.as_ref(),
        lease,
        OneShot {
            harness: harness_id,
            model: model.clone(),
            prompt: prompt(transcript, question, cwd),
            instructions: zeron_harness::ADVISOR_INSTRUCTIONS,
            reasoning: reasoning(&models, model.as_deref()),
            attempt_timeout: ATTEMPT_TIMEOUT,
            retry_delays_ms: &[],
        },
        |raw| raw.trim().to_owned(),
    )
    .await?;
    Ok(Advice {
        advice: reply.text,
        harness: harness_id,
        model: reply.model.or(model),
    })
}

async fn lease_within(
    registry: &HarnessRegistry,
    harness: HarnessId,
    wait: Duration,
) -> Result<tokio::sync::OwnedRwLockReadGuard<()>, EngineError> {
    tokio::time::timeout(wait, registry.execution_lease(harness))
        .await
        .map_err(|_| {
            EngineError::Other(
                "The advisor is unavailable while its agent updates; try again when the update ends"
                    .into(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_advisor_gives_up_on_an_agent_stuck_updating() {
        let registry = HarnessRegistry::new();
        registry.begin_update(HarnessId::Codex);
        let err = lease_within(&registry, HarnessId::Codex, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("while its agent updates"), "{err}");
        assert!(
            lease_within(&registry, HarnessId::ClaudeCode, Duration::from_millis(50))
                .await
                .is_ok()
        );
    }

    fn entry(role: &str, parts: serde_json::Value) -> Arc<SessionMessageEntry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "id": format!("e-{role}"), "role": role, "parts": parts, "createdAt": 0, "deviceId": "d"
            }))
            .unwrap(),
        )
    }

    #[test]
    fn the_advisor_reads_kept_tools_but_never_withheld_ones_and_cuts_by_part() {
        let typed =
            serde_json::json!({ "kind": "mcp", "server": "zeron", "tool": "computer_type_text" });
        let entries = vec![
            entry(
                "user",
                serde_json::json!([{ "kind": "text", "id": "t", "text": "fix calc.py" }]),
            ),
            entry(
                "assistant",
                serde_json::json!([
                    { "kind": "tool", "id": "read", "call": { "kind": "readFile", "path": "calc.py" }, "resolved": true },
                    { "kind": "tool", "id": "typed", "call": typed, "resolved": true },
                    { "kind": "text", "id": "big0", "text": "x".repeat(TRANSCRIPT_BUDGET / 4) },
                    { "kind": "text", "id": "big1", "text": "x".repeat(TRANSCRIPT_BUDGET / 4) },
                    { "kind": "text", "id": "big2", "text": "x".repeat(TRANSCRIPT_BUDGET / 4) },
                    { "kind": "text", "id": "big3", "text": "x".repeat(TRANSCRIPT_BUDGET / 4) },
                    { "kind": "text", "id": "late", "text": "the newest words" },
                    { "kind": "tool", "id": "ask", "call": { "kind": "mcp", "server": "zeron", "tool": "advisor" }, "resolved": false }
                ]),
            ),
        ];
        let journal = JournaledTools::from([
            (
                "read".to_owned(),
                (Some("def add(a, b): return a - b".to_owned()), None),
            ),
            ("typed".to_owned(), (Some("hunter2".to_owned()), None)),
        ]);
        let small = transcript(&entries[..1], &journal);
        assert!(small.starts_with("### user\nfix calc.py"));
        let whole = transcript(&entries, &journal);
        assert!(whole.starts_with("### user\nfix calc.py"), "the task stays");
        assert!(whole.contains("the newest words"), "the newest part stays");
        assert!(whole.contains("parts left out"), "{}", &whole[..200]);
        assert!(whole.len() <= TRANSCRIPT_BUDGET + 200, "{}", whole.len());
        assert!(whole.contains("[advisor call: the one you are answering now]"));
        assert!(!whole.contains("hunter2"), "what was typed stays out");
        let without_big = transcript(
            &[
                entries[0].clone(),
                entry(
                    "assistant",
                    serde_json::json!([
                        { "kind": "tool", "id": "read", "call": { "kind": "readFile", "path": "calc.py" }, "resolved": true },
                        { "kind": "tool", "id": "typed", "call": typed, "resolved": true }
                    ]),
                ),
            ],
            &journal,
        );
        assert!(
            without_big.contains("return a - b"),
            "a read's content reaches the advisor"
        );
        assert!(!without_big.contains("hunter2"));
    }
}
