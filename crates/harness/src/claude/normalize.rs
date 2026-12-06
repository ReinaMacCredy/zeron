//! Frame → [`AgentEvent`] normalization (init dedupe, subagent tagging, tool
//! decoding, error-code mapping).

use serde_json::Value;
use zeron_proto::{
    AgentEvent, AnchorRole, DoneStatus, GoalReading, HarnessId, TodoItem, TodoStatus, ToolCall,
    ToolDiff,
};

use super::wire::{BackgroundTaskFrame, ContentBlock, Frame, MessageFrame, ResultFrame};

/// Human-readable text for the CLI's assistant-level error codes. These arrive
/// as a terse `error` field on an `assistant` frame — usually with NO text
/// content and NOT as a `result` error — so a usage-limited or otherwise failed
/// turn looks like the agent simply never replied unless we surface it.
fn assistant_error_text(code: &str) -> String {
    match code {
        "authentication_failed" => "Authentication failed — sign in to Claude again.".into(),
        "oauth_org_not_allowed" => "This organization isn't allowed to use Claude here.".into(),
        "billing_error" => "Billing error — check your Claude plan or payment method.".into(),
        "rate_limit" => "Claude usage limit reached — try again after the limit resets.".into(),
        "overloaded" => "Claude is overloaded right now — try again shortly.".into(),
        "invalid_request" => "The request was rejected as invalid.".into(),
        "model_not_found" => "The selected model isn't available.".into(),
        "server_error" => "Claude had a server error — try again.".into(),
        "max_output_tokens" => "The reply hit the maximum output length.".into(),
        "unknown" => "Claude returned an unspecified error.".into(),
        other => format!("Claude error: {other}"),
    }
}

/// The CLI renders a failed API call as a `success` result whose `result`
/// text starts with `API Error:` — the only place the real reason (and any
/// request id) ever appears; the assistant frame carries just the code.
const API_ERROR_PREFIX: &str = "API Error:";

/// Wording for an `API Error:` result. A safeguards block gets a leading
/// line that names it and says what to do: the terse code alone left the
/// user retrying "resume" against the same flagged session four times
/// (2026-09-19), and the classifier fires on the model's streamed output,
/// so resuming the same session reproduces the block.
fn api_error_text(raw: &str) -> String {
    if !raw.contains("safeguards flagged") {
        return raw.to_owned();
    }
    let category = raw
        .split_once("Details: `[")
        .and_then(|(_, rest)| rest.split_once("]`"))
        .map(|(category, _)| format!(" (category: {category})"))
        .unwrap_or_default();
    format!(
        "Blocked by Claude's safeguards{category}. Resuming this thread replays the same \
         session and gets blocked again — start a new thread or switch model, then rephrase.\n\n{raw}"
    )
}

/// Which claude.ai usage window a `rate_limit_event` refers to.
fn rate_window_label(kind: &str) -> &'static str {
    match kind {
        "five_hour" => "5-hour",
        "seven_day" | "seven_day_overage_included" => "weekly",
        "seven_day_opus" => "weekly (Opus)",
        "seven_day_sonnet" => "weekly (Sonnet)",
        "overage" => "overage",
        _ => "usage",
    }
}

/// Fallback wording for a `result` error whose `errors` array is empty, so the
/// turn never ends with a blank (and therefore invisible) error.
fn result_error_text(subtype: &str) -> &'static str {
    match subtype {
        "error_max_turns" => "The run hit the maximum number of turns.",
        "error_max_budget_usd" => "The run hit its cost budget.",
        "error_max_structured_output_retries" => "The run exhausted its structured-output retries.",
        _ => "The run ended with an error.",
    }
}

/// The CLI seeds `result.errors` with internal `[ede_diagnostic]` breadcrumbs
/// for its error_during_execution telemetry ("turn aborted (…) stop_reason=…",
/// "result_type=… last_content_type=… stop_reason=…"). They're diagnostics
/// about the CLI's own turn accounting, not user-relevant errors — surfacing
/// them verbatim put raw `[ede_diagnostic] result_type=user …` boxes in the
/// transcript. They're debug-logged and dropped instead.
fn is_internal_diagnostic(message: &str) -> bool {
    message.contains("[ede_diagnostic]")
}

const CONTEXT_FULL: &str =
    "The conversation no longer fits the model's context window. Run /compact or start a new chat.";

/// Wording for the `terminal_reason`s that mean the turn failed. Others
/// (`completed`, the aborts, anything newer) are not failures by themselves.
fn terminal_reason_text(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "api_error" => "Claude gave up after repeated API errors.",
        "prompt_too_long" => CONTEXT_FULL,
        // Also how a full context window ends; a rate limit says 429.
        "blocking_limit" => CONTEXT_FULL,
        "malformed_tool_use_exhausted" => "Claude gave up after repeated malformed tool calls.",
        "budget_exhausted" => "Claude stopped: the turn's token budget ran out.",
        "structured_output_retry_exhausted" => {
            "Claude could not produce the requested structured output."
        }
        "tool_deferred_unavailable" => {
            "Claude could not resume a deferred tool call: the tool is no longer available."
        }
        "turn_setup_failed" => "Claude could not start the turn.",
        "rapid_refill_breaker" => {
            "Claude stopped: the context refilled too quickly after compaction."
        }
        "image_error" => "Claude stopped: an image in the conversation could not be processed.",
        "model_error" => "Claude stopped: the model returned an error.",
        _ => return None,
    })
}

/// An abort the CLI files as an ordinary end: a stop, or a `now` steer.
fn aborted(f: &ResultFrame) -> bool {
    matches!(
        f.terminal_reason.as_deref(),
        Some("aborted_streaming" | "aborted_tools")
    )
}

/// A `success` result that is really a failed API call: an invalid key, a
/// rate limit, an overloaded API, a full context window. The CLI's own
/// `result` text says what happened ("Invalid API key · Fix external API
/// key"); a status we recognize gets plainer wording in front of it.
fn api_failure(f: &ResultFrame) -> Option<String> {
    let reason = f.terminal_reason.as_deref().unwrap_or("");
    let status = f.api_error_status;
    if !f.is_error
        && !has_api_error_text(f)
        && !matches!(status, Some(429 | 529))
        && terminal_reason_text(reason).is_none()
    {
        return None;
    }
    // The CLI's text carries the specifics (a reset time, the API's own
    // message). Bounded: some are a raw API error body.
    let detail = f
        .result
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| {
            let mut r = r.to_owned();
            if r.len() > 500 {
                let mut end = 500;
                while !r.is_char_boundary(end) {
                    end -= 1;
                }
                r.truncate(end);
                r.push('…');
            }
            api_error_text(&r)
        });
    let too_long = detail
        .as_deref()
        .is_some_and(|d| d.to_ascii_lowercase().contains("prompt is too long"));
    let headline = match status {
        Some(429) => Some("Claude rate limit reached — try again after it resets."),
        Some(529) => Some("Claude is overloaded right now — try again shortly."),
        _ if too_long => Some(CONTEXT_FULL),
        _ => terminal_reason_text(reason).filter(|_| reason != "api_error" || detail.is_none()),
    };
    Some(match (headline, detail) {
        (Some(headline), Some(detail)) if headline != CONTEXT_FULL => {
            format!("{headline} {detail}")
        }
        (Some(headline), _) => headline.to_owned(),
        (None, Some(detail)) => detail,
        (None, None) => "Claude's API request failed.".to_owned(),
    })
}

fn has_api_error_text(f: &ResultFrame) -> bool {
    f.result
        .as_deref()
        .is_some_and(|text| text.starts_with(API_ERROR_PREFIX))
}

fn str_field(input: &Value, key: &str) -> String {
    input.get(key).and_then(Value::as_str).unwrap_or("").into()
}

fn opt_str_field(input: &Value, key: &str) -> Option<String> {
    input.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Decode a Claude `tool_use` block (name + input) into a typed [`ToolCall`].
pub(crate) fn decode_tool_use(name: &str, input: &Value) -> ToolCall {
    match name {
        "Bash" => ToolCall::Exec {
            command: str_field(input, "command"),
        },
        "Read" => ToolCall::ReadFile {
            path: str_field(input, "file_path"),
        },
        "Write" => ToolCall::WriteFile {
            path: str_field(input, "file_path"),
            content: opt_str_field(input, "content"),
        },
        "Edit" => ToolCall::EditFile {
            path: str_field(input, "file_path"),
            old_string: opt_str_field(input, "old_string"),
            new_string: opt_str_field(input, "new_string"),
        },
        "Grep" => ToolCall::Search {
            pattern: str_field(input, "pattern"),
            path: opt_str_field(input, "path"),
        },
        "Glob" => ToolCall::Glob {
            pattern: str_field(input, "pattern"),
        },
        "WebFetch" => ToolCall::WebFetch {
            url: str_field(input, "url"),
            prompt: opt_str_field(input, "prompt"),
        },
        "WebSearch" => ToolCall::WebSearch {
            query: str_field(input, "query"),
        },
        "TodoWrite" => ToolCall::Todo {
            items: input
                .get("todos")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    TodoItem::new(
                        str_field(t, "content"),
                        TodoStatus::parse(t.get("status").and_then(Value::as_str).unwrap_or("")),
                    )
                })
                .collect(),
        },
        // The subagent spawn: name the chip — and the tab it opens — after
        // the TASK, not the bare tool ("Agent" alone says nothing in a tab
        // strip; the tool's `description` is where the work is named).
        "Agent" | "Task" => {
            let description = str_field(input, "description");
            ToolCall::Unknown {
                name: if description.is_empty() {
                    "Agent".into()
                } else {
                    format!("Agent: {description}")
                },
                input: (!input.is_null()).then(|| input.clone()),
            }
        }
        // MCP tools arrive as `mcp__<server>__<tool>`.
        _ => match name.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
            Some((server, tool)) => ToolCall::Mcp {
                server: server.into(),
                tool: tool.into(),
                input: (!input.is_null()).then(|| input.clone()),
            },
            None => ToolCall::Unknown {
                name: name.into(),
                input: (!input.is_null()).then(|| input.clone()),
            },
        },
    }
}

/// A Write/Edit result's file change as a [`ToolDiff`]. Verified live
/// (claude 2.1.278): Write carries `content` + `originalFile` (null on
/// create), Edit carries `originalFile` + `oldString`/`newString`
/// (`replaceAll` when every occurrence went); both keep `filePath`. A tool
/// error rides as a plain string, and Read's object has no `filePath` at the
/// top level — neither is a change.
fn file_diff(result: &Value) -> Option<ToolDiff> {
    let path = opt_str_field(result, "filePath").filter(|p| !p.is_empty())?;
    let original = opt_str_field(result, "originalFile");
    let new_text = match opt_str_field(result, "content") {
        Some(content) => content,
        None => {
            let old = opt_str_field(result, "oldString")?;
            let new = opt_str_field(result, "newString")?;
            let original = original.as_deref()?;
            if result.get("replaceAll").and_then(Value::as_bool) == Some(true) {
                original.replace(&old, &new)
            } else {
                original.replacen(&old, &new, 1)
            }
        }
    };
    Some(super::super::acp::normalize::capped_diff(
        path,
        original.as_deref(),
        &new_text,
    ))
}

/// A forked skill's chip once it runs: a spawn named after the skill
/// (`Agent: /review`), like an Agent call is after its description.
fn forked_skill_call(input: Value) -> ToolCall {
    let name = match input
        .get("skill")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(skill) => format!("Agent: /{skill}"),
        None => "Agent".into(),
    };
    ToolCall::Unknown {
        name,
        input: (!input.is_null()).then_some(input),
    }
}

fn new_message_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Wrap an event as subagent-attributed traffic.
fn tag(parent: &str, event: AgentEvent) -> AgentEvent {
    AgentEvent::Subagent {
        parent_tool_use_id: parent.to_owned(),
        event: Box::new(event),
    }
}

fn advisor_result(id: String, is_error: bool) -> AgentEvent {
    AgentEvent::ToolResult {
        id,
        is_error,
        output: None,
        diff: None,
        exit_code: None,
        image_payloads: Vec::new(),
        preview_paths: Vec::new(),
    }
}

/// A subagent's assistant message, attributed. The 2.1.x wire streams NO
/// tagged partial deltas (live-verified): a subagent's text and thinking
/// arrive only as full blocks on its tagged assistant frames — emit them, in
/// block order with the tool calls, or subagent transcripts are
/// tool-chips-only.
fn subagent_message(
    paths: &mut std::collections::HashMap<String, String>,
    parent: &str,
    f: &MessageFrame,
) -> Vec<AgentEvent> {
    let mut out: Vec<AgentEvent> = f
        .message
        .blocks()
        .filter_map(|b: ContentBlock| match b.kind.as_str() {
            "text" if !b.text.is_empty() => Some(tag(
                parent,
                AgentEvent::TextDelta {
                    text: format!("{}\n\n", b.text.trim_end()),
                },
            )),
            "thinking" if !b.thinking.trim().is_empty() => Some(tag(
                parent,
                AgentEvent::ReasoningDelta {
                    text: format!("{}\n\n", b.thinking.trim_end()),
                },
            )),
            "tool_use" => {
                let call = decode_tool_use(&b.name, &b.input);
                remember_tool_file(paths, &b.id, &call);
                Some(tag(
                    parent,
                    AgentEvent::ToolCall {
                        id: b.id.clone(),
                        call,
                    },
                ))
            }
            _ => None,
        })
        .collect();
    if let Some(code) = &f.error {
        out.push(tag(
            parent,
            AgentEvent::Error {
                message: assistant_error_text(code),
            },
        ));
    }
    out
}

fn remember_tool_file(
    paths: &mut std::collections::HashMap<String, String>,
    id: &str,
    call: &ToolCall,
) {
    if id.is_empty() {
        return;
    }
    let path = match call {
        ToolCall::ReadFile { path }
        | ToolCall::WriteFile { path, .. }
        | ToolCall::EditFile { path, .. } => path.as_str(),
        _ => return,
    };
    let name = file_basename(path);
    if name.is_empty() {
        return;
    }
    paths.insert(id.to_owned(), name.to_owned());
}

fn empty_tool_result(id: impl Into<String>, is_error: bool) -> AgentEvent {
    AgentEvent::ToolResult {
        id: id.into(),
        is_error,
        output: None,
        diff: None,
        preview_paths: Vec::new(),
        image_payloads: Vec::new(),
        exit_code: None,
    }
}

/// Records `f`'s Bash calls, so their results carry the command's output.
fn note_commands(f: &MessageFrame, commands: &mut std::collections::HashMap<String, bool>) {
    for b in f.message.blocks() {
        if b.kind == "tool_use" && b.name == "Bash" {
            let background = b
                .input
                .get("run_in_background")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            commands.insert(b.id, background);
        }
    }
}

/// A `tool_result` block as its event. A Bash call's carries its output (the
/// end of it, [`zeron_proto::command_output_cap`]) and exit code: Claude Code
/// leads a failed command's text with `Exit code N`; one that succeeded says
/// nothing, so it exited 0 — unless it went to the background, which says
/// only that it started. Every other tool's output stays off the event,
/// except `script`, a Zeron computer call's first line.
fn tool_result(
    b: &ContentBlock,
    commands: &mut std::collections::HashMap<String, bool>,
    script: Option<String>,
    diff: Option<zeron_proto::ToolDiff>,
) -> AgentEvent {
    let is_error = b.is_error.unwrap_or(false);
    let (output, exit_code) = match commands.remove(&b.tool_use_id) {
        Some(background) => {
            let text = result_text(&b.content);
            let (code, rest) = match text
                .strip_prefix("Exit code ")
                .map(|r| r.split_once('\n').unwrap_or((r, "")))
                // (`Exit code 137 [killed]` for one stopped alone.)
                .and_then(|(n, rest)| {
                    Some((n.split_whitespace().next()?.parse::<i32>().ok()?, rest))
                }) {
                Some((code, rest)) => (Some(code), rest),
                None => (None, text.as_str()),
            };
            let exit = code.or((!is_error && !background).then_some(0));
            (zeron_proto::command_output_cap(rest), exit)
        }
        None => (None, None),
    };
    AgentEvent::ToolResult {
        id: b.tool_use_id.clone(),
        is_error,
        output: script.or(output),
        diff,
        preview_paths: Vec::new(),
        image_payloads: Vec::new(),
        exit_code,
    }
}

/// A `tool_result`'s text: its string, or its text blocks joined.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// An id the CLI minted, safe in a path.
fn path_safe(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// CLI-synthesized text that rides a user frame but is NOT conversation:
/// `<system-reminder>` context injections and the interruption marker the CLI
/// stamps into the transcript when a turn (or a subagent) is stopped.
///
/// On a TAGGED frame the distinction is load-bearing, not cosmetic. A tagged
/// user message means "the parent steered its subagent", which announces more
/// work and is therefore the one event allowed to resurrect a settled spawn
/// chip. The CLI emits `[Request interrupted by user]` on the child feed
/// immediately AFTER the subagent's `done{interrupted}` — read as a steer it
/// un-settled a chip that nothing would ever settle again, and the spinner ran
/// forever (2026-08-21: "orchestrator killed them but spinner doesn't stop").
/// It announces the opposite of more work.
///
/// Prefix-matched: the CLI ships at least two spellings of the marker
/// (`…by user]` and `…by user for tool use]`).
///
/// Also the CLI's image note, which rides a user frame after a tool result
/// that already carries the pixels: `[Image: source: <path>]` and
/// `[Image: original WxH, displayed at WxH. …]`. On a tagged frame it must
/// not read as a steer.
fn is_synthetic_user_text(text: &str) -> bool {
    let text = text.trim();
    if text.starts_with("<system-reminder>")
        || text.starts_with("[Request interrupted")
        || text.starts_with(SKILL_BASE_DIR)
        || text.starts_with(STOP_HOOK_FEEDBACK)
    {
        return true;
    }
    is_image_note(text)
}

const SKILL_BASE_DIR: &str = "Base directory for this skill: ";

const STOP_HOOK_FEEDBACK: &str = "Stop hook feedback:";

const GOAL_CLEAR_WORDS: [&str; 6] = ["clear", "stop", "off", "reset", "none", "cancel"];

pub(crate) fn goal_answer(f: &MessageFrame) -> Option<Option<GoalReading>> {
    let run = f
        .local_command_run
        .as_ref()
        .filter(|run| run.command.as_str() == Some("goal") && f.parent_tool_use_id.is_none())?;
    let text = result_text(&f.message.content);
    let text = text.trim();
    let args = run.args.as_str().unwrap_or_default().trim();
    Some(if let Some(set) = text.strip_prefix("Goal set: ") {
        Some(GoalReading::Set {
            condition: if args.is_empty() { set.trim() } else { args }.to_owned(),
        })
    } else if text.starts_with("Goal cleared") {
        Some(GoalReading::Cleared)
    } else if let Some(rest) = text.strip_prefix("Goal active: ") {
        Some(goal_standing(rest, false))
    } else if let Some(rest) = text.strip_prefix("Goal paused: ") {
        Some(goal_standing(rest, true))
    } else if text.starts_with("No goal set") {
        Some(
            if GOAL_CLEAR_WORDS.contains(&args.to_lowercase().as_str()) {
                GoalReading::Cleared
            } else {
                GoalReading::Status {
                    active: false,
                    condition: None,
                    turns: None,
                    last_reason: None,
                }
            },
        )
    } else {
        None
    })
}

fn goal_standing(rest: &str, paused: bool) -> GoalReading {
    const LAST: &str = "\nLast check: ";
    const SEND: &str = "\nSend a message to continue";
    const WHY: &str = "\nClaude's reason: ";
    let (rest, why) = match rest.rfind(WHY).filter(|_| paused) {
        Some(at) => (&rest[..at], Some(&rest[at + WHY.len()..])),
        None => (rest, None),
    };
    let rest = match rest.rfind(SEND).filter(|_| paused) {
        Some(at) => &rest[..at],
        None => rest,
    };
    let (head, last) = match rest.find(LAST) {
        Some(at) => (&rest[..at], Some(&rest[at + LAST.len()..])),
        None => (rest, None),
    };
    let head = head.trim();
    let counted = head
        .strip_suffix(')')
        .and_then(|head| head.rsplit_once(" ("))
        .and_then(|(condition, count)| Some((condition, goal_turns(count)?)));
    let (condition, turns) = match counted {
        Some((condition, turns)) => (condition, Some(turns)),
        None => (head, None),
    };
    GoalReading::Status {
        active: true,
        condition: Some(condition.trim().to_owned()).filter(|c| !c.is_empty()),
        turns,
        last_reason: why
            .or(last)
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned),
    }
}

fn goal_turns(count: &str) -> Option<u32> {
    if count == "not yet evaluated" {
        return Some(0);
    }
    let (n, unit) = count.split_once(' ')?;
    matches!(unit, "turn" | "turns").then_some(())?;
    n.parse().ok()
}

fn goal_check(f: &MessageFrame) -> Option<GoalReading> {
    if !f.is_synthetic || f.parent_tool_use_id.is_some() {
        return None;
    }
    let text = result_text(&f.message.content);
    let feedback = text
        .strip_prefix(STOP_HOOK_FEEDBACK)?
        .trim_start_matches('\n');
    feedback.starts_with('[').then(|| GoalReading::Check {
        feedback: feedback.to_owned(),
    })
}

fn send_message(b: &ContentBlock) -> Option<(&str, &str)> {
    if b.name != "SendMessage" {
        return None;
    }
    let to = ["to", "recipient"]
        .iter()
        .find_map(|k| b.input.get(*k))
        .and_then(Value::as_str)?;
    let text = ["message", "content"]
        .iter()
        .find_map(|k| b.input.get(*k))
        .and_then(Value::as_str)
        .filter(|m| !m.trim().is_empty())?;
    Some((to, text))
}

/// The opening prompt an `Agent`/`Task` tool_use block hands its subagent;
/// `None` for any other tool or an empty prompt.
fn spawn_prompt(b: &ContentBlock) -> Option<&str> {
    matches!(b.name.as_str(), "Agent" | "Task")
        .then(|| b.input.get("prompt"))
        .flatten()
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
}

/// The CLI's image note exactly: one line, `[Image: source: <path>]` (the
/// path may be followed by `, original WxH, displayed at WxH. …`), or
/// `[Image: original WxH, displayed at WxH. …]`. A steer that only starts
/// and ends like one (`[Image: original mockup attached]\nmatch it [urgent]`)
/// is not it.
fn is_image_note(text: &str) -> bool {
    if text.contains('\n') {
        return false;
    }
    let Some(rest) = text
        .strip_prefix("[Image: ")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    if let Some(path) = rest.strip_prefix("source: ") {
        return !path.trim().is_empty() && !path.contains(['[', ']']);
    }
    rest.strip_prefix("original ").is_some_and(sizes_note)
}

/// `WxH, displayed at WxH` and whatever the CLI says after it.
fn sizes_note(text: &str) -> bool {
    fn dimensions(text: &str) -> Option<&str> {
        let (width, rest) = text.split_once('x')?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (!width.is_empty() && width.bytes().all(|b| b.is_ascii_digit()) && digits > 0)
            .then(|| &rest[digits..])
    }
    dimensions(text)
        .and_then(|rest| rest.strip_prefix(", displayed at "))
        .and_then(dimensions)
        .is_some_and(|rest| !rest.contains(['[', ']']))
}

/// Images kept from one tool result. Matches the chip preview cap.
const MAX_TOOL_RESULT_IMAGES: usize = 4;

fn is_base64_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')
}

/// Copy `data` when it looks like base64 within the image size cap.
/// Whitespace is removed. Anything else is dropped before it is stored.
fn compact_base64(data: &str) -> Option<String> {
    let limit = zeron_proto::IMAGE_MAX_BYTES.div_ceil(3) * 4;
    let mut count = 0usize;
    for byte in data.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if !is_base64_byte(byte) {
            return None;
        }
        count += 1;
        if count > limit {
            return None;
        }
    }
    if count == 0 {
        return None;
    }
    if count == data.len() {
        return Some(data.to_owned());
    }
    Some(
        data.bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .map(char::from)
            .collect(),
    )
}

fn push_tool_image(out: &mut Vec<zeron_proto::ToolResultImage>, name: &str, data: &str) {
    if out.len() >= MAX_TOOL_RESULT_IMAGES {
        return;
    }
    let Some(data_base64) = compact_base64(data) else {
        return;
    };
    out.push(zeron_proto::ToolResultImage {
        name: name.to_owned(),
        data_base64,
    });
}

/// Image blocks inside a tool result's `content` array.
fn images_in_content(content: Option<&Value>, name: &str) -> Vec<zeron_proto::ToolResultImage> {
    let mut out = Vec::new();
    let Some(blocks) = content.and_then(Value::as_array) else {
        return out;
    };
    for block in blocks {
        if out.len() >= MAX_TOOL_RESULT_IMAGES {
            break;
        }
        if block.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        if let Some(kind) = block.pointer("/source/type").and_then(Value::as_str)
            && kind != "base64"
        {
            continue;
        }
        let Some(data) = block
            .pointer("/source/data")
            .and_then(Value::as_str)
            .or_else(|| block.get("data").and_then(Value::as_str))
        else {
            continue;
        };
        push_tool_image(&mut out, name, data);
    }
    out
}

/// `toolUseResult` image, used only when the content blocks had none.
fn image_from_tool_use_result(
    value: Option<&Value>,
    name: &str,
) -> Option<zeron_proto::ToolResultImage> {
    let value = value?;
    if value.get("type").and_then(Value::as_str) != Some("image") {
        return None;
    }
    let data = value.pointer("/file/base64").and_then(Value::as_str)?;
    let data_base64 = compact_base64(data)?;
    Some(zeron_proto::ToolResultImage {
        name: name.to_owned(),
        data_base64,
    })
}

fn file_basename(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("image.png")
}

/// What `--resume <id>` would find in Claude's native history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transcript {
    /// A transcript with conversation in it.
    Conversation,
    /// A transcript read through to its end without a single user or
    /// assistant line. The CLI refuses to resume it ("No conversation
    /// found") and exits.
    Empty,
    /// The history could not be looked at, or holds no file for the session
    /// — the CLI may keep it under another config root (a wrapper setting
    /// its own `CLAUDE_CONFIG_DIR`): leave it to the CLI, whose "No
    /// conversation found" relaunches the run fresh when it truly is gone.
    Unknown,
}

/// A `/skill` typed as the prompt that runs in a fork (`context: fork`). No
/// tool call announces it: its `task_started` has no tool id, and the CLI
/// holds its transcript back, then replays it tagged `forked-command-<name>`
/// after its `task_notification`, "together and in order after the forked
/// skill finishes" (https://code.claude.com/docs/en/headless.md#follow-subagent-messages;
/// live-verified 2.1.310).
struct TypedFork {
    /// Its chip, `forked-command-<name>-<task>`: the CLI reuses its own id
    /// on every run of the command.
    chip: String,
    /// Its task id, which its notification carries.
    task: String,
    /// The prompt its tab opened with, until the replay echoes it.
    echo: Option<String>,
    /// What its notification said, kept for the turn's end.
    status: Option<DoneStatus>,
    /// Its session, whose history holds its transcript while it runs.
    session: String,
    /// Uuids of the records shown from that transcript.
    seen: std::collections::HashSet<String>,
    /// `None` until its replay begins, then whether the replay repeated a
    /// record `seen`.
    replayed: Option<bool>,
}

/// Per-run normalization state.
///
/// `saw_init` dedupes `system:init` — the CLI re-emits it every time the model
/// is re-invoked WITHIN one session (a background-subagent wake turn, a
/// scheduled wakeup), not just at start (live-verified against 2.1.228: a
/// background subagent finishing produces a second init with the SAME session
/// id, then a second `result`). Downstream, `SessionStarted` is the fold's run
/// boundary (it resets accumulated parts), so one run ⇒ one `SessionStarted`;
/// the wake turn's own frames flow through and the engine's parked-session
/// resume turns them into the done→Working→done wake.
pub(crate) struct Normalizer {
    saw_init: bool,
    last_model: Option<String>,
    /// Background-agent ids (`task_started.task_id`) → the spawning Agent
    /// tool_use id. `SendMessage` steers address the AGENT id; this map
    /// re-keys them onto the spawn chip's feed (the wire never echoes the
    /// steer on the child feed — live-verified 2.1.228).
    agent_tasks: std::collections::HashMap<String, String>,
    /// A resumed agent (`SendMessage` to a settled background agent) starts
    /// a second `task_started` for the SAME task id, keyed on the
    /// SendMessage call; its frames and completion then carry that id. It
    /// maps back to the original spawn so the resumed run settles its chip.
    spawn_aliases: std::collections::HashMap<String, String>,
    agent_names: std::collections::HashMap<String, String>,
    // Only a resumed task's `task_started` names the spawn these were sent to.
    unaddressed_sends: std::collections::HashMap<String, String>,
    live_tasks: Vec<zeron_proto::BackgroundTask>,
    nested_agent_tasks: std::collections::HashSet<String>,
    /// Parent-feed `Skill` calls, tool_use id → input, until their task
    /// starts (a `context: fork` skill runs as a subagent under its Skill
    /// call's id, and its `task_started` re-decodes the chip as a spawn) or
    /// their result shows they ran inline.
    skill_calls: std::collections::HashMap<String, Value>,
    /// tool_use ids of Agent/Task spawn calls, recorded from their own
    /// assistant frames (plus `task_started`'s agent-task pairing). Gates
    /// `task_notification`: background SHELL tasks settle through the same
    /// subtype carrying their Bash call's id, and tagging that Done as
    /// subagent traffic stamped a spawn ref onto an ordinary Run chip —
    /// which then opened as an empty, never-created subagent doc (user
    /// report 2026-08-20).
    agent_spawn_tools: std::collections::HashSet<String>,
    /// Spawn tool_use id → the opening prompt this normalizer already seeded
    /// onto its feed. A FOREGROUND spawn (`run_in_background: false`) echoes
    /// that prompt back as a tagged user text frame (live-verified 2.1.278;
    /// a background spawn does not), which read as a steer and doubled the
    /// subagent's opening entry (user report 2026-09-19). Consumed on match.
    seeded_prompts: std::collections::HashMap<String, String>,
    computer_scripts: std::collections::HashSet<String>,
    /// The advisor call still awaiting its answer, per feed (`None` = the
    /// parent, `Some(spawn id)` = a subagent). The advisor is a SERVER tool:
    /// its call is a `server_tool_use` block and its answer an
    /// `advisor_tool_result` block, both on assistant frames — never a
    /// user-frame `tool_result`. A call the model abandons (a pending client
    /// tool's result landed first and it re-issued the call — live-observed
    /// 3 calls, 1 answer) gets no answer frame at all, so the previous call
    /// settles when the next opens and any survivor settles at turn end.
    pending_advisor: std::collections::HashMap<Option<String>, String>,
    /// The CLI names a loaded skill's directory in a later frame with no tool id.
    pending_skill: std::collections::HashMap<Option<String>, (String, Value)>,
    /// tool_use id → file basename for Read/Write/Edit, so an image result
    /// can be labeled with the file the tool named. Removed when the result
    /// arrives.
    tool_paths: std::collections::HashMap<String, String>,
    /// Bash calls not yet answered, tool_use id → whether it runs in the
    /// background: their results carry the command's output and exit code.
    command_calls: std::collections::HashMap<String, bool>,
    /// The typed fork of the turn under way (a turn runs one at most). Its
    /// replay feeds its chip only until the turn ends: a `forked-command-*`
    /// id after that stays the CLI's own, which no chip carries.
    typed_fork: Option<TypedFork>,
    /// Typed forks' transcripts are read off disk (see `fork_tail`) until a
    /// replay repeats none of the records read.
    fork_transcripts: bool,
    /// Rotates at each assistant-frame close and at each steer; SessionStarted
    /// carries the first value so folds can attribute deltas from the start.
    assistant_message_id: String,
    /// Last session id seen (init or result) — used for synthetic Dones.
    pub session_id: Option<String>,
    rejected_windows: std::collections::BTreeMap<String, Option<i64>>,
    rate_limited: bool,
    goal_break: bool,
    text_tail: bool,
    /// The main channel's assistant-level error, held until the `result`
    /// frame: when that carries the CLI's `API Error:` text it supersedes the
    /// code mapping, otherwise the mapping surfaces then. Every observed
    /// assistant error was followed by a result frame (journals 2026-09-19);
    /// the run loop drains a survivor into its synthetic Done.
    pub pending_error: Option<String>,
    /// This turn already showed its failure as an `Error` part (an
    /// assistant-level error code, a blocking rate limit): the result's own
    /// wording of the same failure is not repeated.
    turn_error_shown: bool,
    /// A blocking `rate_limit_event` not shown yet. The CLI follows it with
    /// an assistant error frame whose own text names the model and the reset
    /// ("You've hit your Fable limit · resets Dec 5…"); that frame shows the
    /// limit once, and this wording stands in only when it brings no text.
    pending_limit: Option<String>,
    /// This turn already showed its usage limit.
    limit_shown: bool,
    /// This turn already said it is retrying the API.
    retry_noticed: bool,
}

impl Normalizer {
    pub fn new() -> Self {
        Self {
            saw_init: false,
            last_model: None,
            agent_tasks: std::collections::HashMap::new(),
            spawn_aliases: std::collections::HashMap::new(),
            agent_names: std::collections::HashMap::new(),
            unaddressed_sends: std::collections::HashMap::new(),
            live_tasks: Vec::new(),
            nested_agent_tasks: std::collections::HashSet::new(),
            skill_calls: std::collections::HashMap::new(),
            agent_spawn_tools: std::collections::HashSet::new(),
            seeded_prompts: std::collections::HashMap::new(),
            computer_scripts: std::collections::HashSet::new(),
            pending_advisor: std::collections::HashMap::new(),
            pending_skill: std::collections::HashMap::new(),
            tool_paths: std::collections::HashMap::new(),
            command_calls: std::collections::HashMap::new(),
            typed_fork: None,
            fork_transcripts: true,
            assistant_message_id: new_message_id(),
            session_id: None,
            rejected_windows: std::collections::BTreeMap::new(),
            rate_limited: false,
            goal_break: false,
            text_tail: false,
            pending_error: None,
            turn_error_shown: false,
            pending_limit: None,
            limit_shown: false,
            retry_noticed: false,
        }
    }

    /// Tool results on a user frame. A Bash call's carries its output tail
    /// and exit code ([`tool_result`]). Image bytes ride the result's content
    /// blocks (or `toolUseResult` when those blocks have none) and stay off
    /// the journal: only `image_payloads` carries them, and the engine strips
    /// that before publish.
    fn tool_result_events(
        &mut self,
        frame: &MessageFrame,
        clear_inline_skills: bool,
    ) -> Vec<AgentEvent> {
        let results: Vec<ContentBlock> = frame
            .message
            .blocks()
            .filter(|b: &ContentBlock| b.kind == "tool_result")
            .collect();
        if clear_inline_skills {
            for block in &results {
                self.skill_calls.remove(&block.tool_use_id);
            }
        }
        let mut events: Vec<AgentEvent> = results
            .iter()
            .map(|block| tool_result(block, &mut self.command_calls, None, None))
            .collect();
        self.attach_result_images(frame, &results, &mut events);
        events
    }

    /// Puts each result's image bytes on its event: the result's content
    /// blocks, or the frame's `toolUseResult` when it holds the one result
    /// and those blocks had none.
    fn attach_result_images(
        &mut self,
        frame: &MessageFrame,
        results: &[ContentBlock],
        events: &mut [AgentEvent],
    ) {
        let mut images: Vec<(String, Vec<zeron_proto::ToolResultImage>)> = results
            .iter()
            .map(|block| {
                let name = self
                    .tool_paths
                    .remove(&block.tool_use_id)
                    .unwrap_or_else(|| "image.png".into());
                let found = images_in_content(Some(&block.content), &name);
                (name, found)
            })
            .collect();
        if let [(name, found)] = images.as_mut_slice()
            && found.is_empty()
            && let Some(image) = image_from_tool_use_result(frame.tool_use_result.as_ref(), name)
        {
            found.push(image);
        }
        for (event, (_, found)) in events.iter_mut().zip(images) {
            if let AgentEvent::ToolResult { image_payloads, .. } = event {
                *image_payloads = found;
            }
        }
    }

    /// The CLI reported its session (`system:init`).
    pub fn started(&self) -> bool {
        self.saw_init
    }

    fn usage_limit_event(&self) -> AgentEvent {
        let resets_at = self
            .rejected_windows
            .values()
            .try_fold(None, |latest: Option<i64>, reset| {
                reset.map(|secs| latest.max(Some(secs.saturating_mul(1000))))
            })
            .flatten();
        AgentEvent::UsageLimit { resets_at }
    }

    /// The CLI's task id for a subagent spawn: what `stop_task` addresses.
    pub fn agent_task_for_spawn(&self, spawn: &str) -> Option<String> {
        self.agent_tasks
            .iter()
            .find(|(_, tool)| tool.as_str() == spawn)
            .map(|(task, _)| task.clone())
    }

    pub fn agent_ids(&self) -> std::collections::HashMap<String, String> {
        self.agent_tasks
            .iter()
            .map(|(task, spawn)| (spawn.clone(), task.clone()))
            .collect()
    }

    pub fn agents_known(&self) -> usize {
        self.agent_tasks.len()
    }

    /// The transcript a tagged frame feeds: the typed fork's chip, for any
    /// `forked-command-*` id while it runs (the name after the prefix "can
    /// differ from the one you typed"); the spawn a resumed agent maps back
    /// to; else the id itself.
    fn spawn_of(&self, tool_use_id: &str) -> String {
        match &self.typed_fork {
            Some(fork) if tool_use_id.starts_with("forked-command-") => fork.chip.clone(),
            _ => self
                .spawn_aliases
                .get(tool_use_id)
                .cloned()
                .unwrap_or_else(|| tool_use_id.to_owned()),
        }
    }

    fn steer_target(&self, to: &str) -> Option<&String> {
        self.agent_tasks
            .get(to)
            .or_else(|| self.agent_names.get(to))
    }

    fn note_skill_call(&mut self, parent: Option<&str>, b: &ContentBlock) {
        if b.kind == "tool_use" && b.name == "Skill" {
            self.pending_skill
                .insert(parent.map(str::to_owned), (b.id.clone(), b.input.clone()));
        }
    }

    fn skill_loaded(&mut self, parent: Option<&str>, text: &str) -> Option<AgentEvent> {
        let dir = text.strip_prefix(SKILL_BASE_DIR)?.lines().next()?.trim();
        let (id, mut input) = self.pending_skill.remove(&parent.map(str::to_owned))?;
        if dir.is_empty() || !input.is_object() {
            return None;
        }
        input["path"] = format!("{dir}/SKILL.md").into();
        let event = AgentEvent::ToolCall {
            id,
            call: decode_tool_use("Skill", &input),
        };
        Some(match parent {
            Some(parent) => tag(parent, event),
            None => event,
        })
    }

    fn advisor_events(&mut self, parent: Option<&str>, b: &ContentBlock) -> Vec<AgentEvent> {
        let feed = parent.map(str::to_owned);
        let wrap = |event: AgentEvent| match parent {
            Some(parent) => tag(parent, event),
            None => event,
        };
        match b.kind.as_str() {
            "server_tool_use" if b.name == "advisor" => {
                let mut out = Vec::new();
                if let Some(abandoned) = self.pending_advisor.insert(feed, b.id.clone()) {
                    out.push(wrap(advisor_result(abandoned, false)));
                }
                out.push(wrap(AgentEvent::ToolCall {
                    id: b.id.clone(),
                    call: ToolCall::Unknown {
                        name: zeron_proto::ADVISOR_TOOL_NAME.into(),
                        input: None,
                    },
                }));
                out
            }
            "advisor_tool_result" => {
                if self.pending_advisor.get(&feed) == Some(&b.tool_use_id) {
                    self.pending_advisor.remove(&feed);
                }
                // Only the redacted success shape has been observed; an
                // error-shaped answer is assumed to say so in its type.
                let is_error = b
                    .content
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.contains("error"));
                vec![wrap(advisor_result(b.tool_use_id.clone(), is_error))]
            }
            _ => Vec::new(),
        }
    }

    fn settle_pending_advisors(&mut self) -> Vec<AgentEvent> {
        let mut pending: Vec<(Option<String>, String)> = self.pending_advisor.drain().collect();
        pending.sort();
        pending
            .into_iter()
            .map(|(feed, id)| match feed {
                Some(parent) => tag(&parent, advisor_result(id, false)),
                None => advisor_result(id, false),
            })
            .collect()
    }

    /// Restore only spawn identity from Claude's native history. The CLI
    /// does not replay task_started when --resume starts a new process.
    /// Session ids are global; search project directories rather than
    /// duplicating the CLI's cwd encoding (including long-path hashing).
    /// Long sessions' histories run to hundreds of MB: the scan runs off the
    /// runtime and only parses lines that can name a spawn or its agent.
    /// The same scan says whether there is a conversation to resume at all.
    pub async fn for_resume(config_root: &std::path::Path, session_id: &str) -> (Self, Transcript) {
        let config_root = config_root.to_owned();
        let session_id = session_id.to_owned();
        tokio::task::spawn_blocking(move || Self::restore_spawns(&config_root, &session_id))
            .await
            .unwrap_or_else(|_| (Self::new(), Transcript::Unknown))
    }

    fn restore_spawns(config_root: &std::path::Path, session_id: &str) -> (Self, Transcript) {
        use std::io::BufRead as _;
        let mut norm = Self::new();
        let Some(file) = session_file(config_root, session_id) else {
            return (norm, Transcript::Unknown);
        };
        let mut transcript = Transcript::Empty;
        // Only a transcript read whole, every line understood, is Empty: a
        // read error or a line that might have been conversation leaves the
        // call to the CLI.
        let mut doubtful = false;
        let mut reader = std::io::BufReader::with_capacity(1 << 16, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Err(_) => {
                    doubtful = true;
                    break;
                }
                Ok(_) => {}
            }
            // Torn lines and older/newer unknown shapes are harmless.
            let Ok(text) = std::str::from_utf8(&line) else {
                doubtful = true;
                continue;
            };
            // Most of a transcript is bookkeeping (queue operations, request
            // records, attachments); one user or assistant record is enough.
            if transcript == Transcript::Empty
                && (text.contains("\"type\":\"user\"") || text.contains("\"type\":\"assistant\""))
            {
                match serde_json::from_str::<Value>(text) {
                    Ok(record) => {
                        if matches!(
                            record.get("type").and_then(Value::as_str),
                            Some("user" | "assistant")
                        ) {
                            transcript = Transcript::Conversation;
                        }
                    }
                    Err(_) => doubtful = true,
                }
            }
            if !(text.contains("\"Agent\"")
                || text.contains("\"Task\"")
                || text.contains("agentId"))
            {
                continue;
            }
            let Ok(record) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            // A subagent's own nested spawns are not chips on this chat.
            if record.get("isSidechain").and_then(Value::as_bool) == Some(true)
                || !record.get("parent_tool_use_id").is_none_or(Value::is_null)
            {
                continue;
            }
            let Some(blocks) = record.pointer("/message/content").and_then(Value::as_array) else {
                continue;
            };
            match record.get("type").and_then(Value::as_str) {
                Some("assistant") => {
                    for block in blocks {
                        if block.get("type").and_then(Value::as_str) == Some("tool_use")
                            && matches!(
                                block.get("name").and_then(Value::as_str),
                                Some("Agent" | "Task")
                            )
                            && let Some(id) = block
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|id| !id.is_empty())
                        {
                            norm.agent_spawn_tools.insert(id.to_owned());
                        }
                    }
                }
                Some("user") => {
                    if let Some(agent) = record
                        .pointer("/toolUseResult/agentId")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        && let Some(spawn) = blocks
                            .iter()
                            .filter(|b| {
                                b.get("type").and_then(Value::as_str) == Some("tool_result")
                            })
                            .filter_map(|b| b.get("tool_use_id").and_then(Value::as_str))
                            .find(|id| norm.agent_spawn_tools.contains(*id))
                    {
                        norm.agent_tasks
                            .entry(agent.to_owned())
                            .or_insert_with(|| spawn.to_owned());
                    }
                }
                _ => {}
            }
        }
        if doubtful && transcript == Transcript::Empty {
            transcript = Transcript::Unknown;
        }
        (norm, transcript)
    }

    /// Rotate the assistant message id for a steer boundary; returns
    /// (previous, next) for the `Steered` event.
    pub fn rotate_for_steer(&mut self) -> (String, String) {
        let prev = std::mem::replace(&mut self.assistant_message_id, new_message_id());
        (prev, self.assistant_message_id.clone())
    }

    /// The turn is ending: its typed fork settles with the status its
    /// notification brought, else the turn's, once (a late notification
    /// finds no spawn). No tool result ever answers the chip, so it is
    /// resolved here too.
    pub(crate) fn settle_typed_fork(&mut self, turn: DoneStatus) -> Vec<AgentEvent> {
        let Some(fork) = self.typed_fork.take() else {
            return Vec::new();
        };
        self.agent_tasks.remove(&fork.task);
        self.agent_spawn_tools.remove(&fork.chip);
        // Nothing promises the replay reuses the file's uuids: when it
        // repeated none, every record showed twice, so this run's later
        // forks wait for their replay.
        if !fork.seen.is_empty() && fork.replayed == Some(false) {
            tracing::warn!(
                target: "zeron_harness::claude",
                chip = %fork.chip,
                "the typed fork's replay repeated no record read off disk; no longer reading forks' transcripts"
            );
            self.fork_transcripts = false;
        }
        let status = fork.status.unwrap_or(turn);
        vec![
            tag(
                &fork.chip,
                AgentEvent::Done {
                    status,
                    result: None,
                    error: None,
                    session_id: None,
                },
            ),
            empty_tool_result(&fork.chip, status == DoneStatus::Errored),
        ]
    }

    /// The typed fork whose transcript the driver reads off disk, as
    /// `(chip, session, task)`, until its replay begins.
    pub(crate) fn fork_to_follow(&self) -> Option<(&str, &str, &str)> {
        self.typed_fork
            .as_ref()
            .filter(|fork| {
                self.fork_transcripts
                    && fork.replayed.is_none()
                    && path_safe(&fork.session)
                    && path_safe(&fork.task)
            })
            .map(|fork| {
                (
                    fork.chip.as_str(),
                    fork.session.as_str(),
                    fork.task.as_str(),
                )
            })
    }

    /// One record of the typed fork's transcript on disk: its messages and
    /// tool results, as its replay shows them. Its prompt (the tab opened
    /// with it) and the bookkeeping around them (attachments, API request
    /// records) are not conversation. Once the replay has begun, it brings
    /// the rest.
    pub(crate) fn fork_record(&mut self, record: Value) -> Vec<AgentEvent> {
        let Some(chip) = self
            .typed_fork
            .as_ref()
            .filter(|fork| fork.replayed.is_none())
            .map(|fork| fork.chip.clone())
        else {
            return Vec::new();
        };
        let assistant = match record.get("type").and_then(Value::as_str) {
            Some("assistant") => true,
            Some("user") => false,
            _ => return Vec::new(),
        };
        let Ok(f) = serde_json::from_value::<MessageFrame>(record) else {
            return Vec::new();
        };
        let events = if assistant {
            note_commands(&f, &mut self.command_calls);
            subagent_message(&mut self.tool_paths, &chip, &f)
        } else {
            // Disk replay shows tool results only, the same as before. Image
            // bytes on those results are kept; a scale note is not a message.
            self.tool_result_events(&f, false)
                .into_iter()
                .map(|event| tag(&chip, event))
                .collect()
        };
        if !events.is_empty()
            && let Some(uuid) = f.uuid
            && let Some(fork) = self.typed_fork.as_mut()
        {
            fork.seen.insert(uuid);
        }
        events
    }

    /// A frame of the typed fork's replay, which brings the rest of its
    /// transcript. A record already read off disk shows nothing: the replay
    /// repeats each one under its uuid (live-verified 2.1.310).
    fn fork_repeat(&mut self, parent: &str, uuid: Option<&str>) -> bool {
        let Some(fork) = self.typed_fork.as_mut().filter(|fork| fork.chip == parent) else {
            return false;
        };
        let repeat = uuid.is_some_and(|uuid| fork.seen.contains(uuid));
        fork.replayed = Some(fork.replayed == Some(true) || repeat);
        repeat
    }

    /// Normalize one stdout frame into 0+ unified events. `interrupted` folds
    /// a post-interrupt `result` into `Done { status: Interrupted }`.
    pub fn normalize(&mut self, frame: Frame, interrupted: bool) -> Vec<AgentEvent> {
        match frame {
            Frame::System(f) => {
                // A background subagent's completion arrives as an UNTAGGED
                // `task_notification` carrying the spawning tool's id — the
                // wire's only terminal signal for it (live-verified 2.1.228:
                // no tagged frame follows; the subagent's stream just stops).
                // Surface it as the subagent's tagged Done so the chip flips
                // done/failed and the transcript freezes.
                if matches!(f.subtype.as_str(), "task_notification" | "task_progress") {
                    // A resumed task's notification may carry SendMessage's
                    // id, or omit the tool id entirely. Its task id is stable.
                    let parent = f
                        .task_id
                        .as_deref()
                        .and_then(|task| self.agent_tasks.get(task).map(String::as_str))
                        .or_else(|| f.tool_use_id.as_deref().filter(|t| !t.is_empty()));
                    let Some(parent) = parent else {
                        return Vec::new();
                    };
                    let parent = &self.spawn_of(parent);
                    // Only a KNOWN spawn settles as a subagent. Background
                    // SHELL tasks (`Bash` with `run_in_background`) settle
                    // through this same subtype carrying the Bash call's id —
                    // tagging that Done would bind a subagent ref onto an
                    // ordinary Run chip. Spawn ids are learned from live
                    // calls/task starts or restored from the native history.
                    if !self.agent_spawn_tools.contains(parent) {
                        return Vec::new();
                    }
                    // `total_tokens` is the latest message's context size, not a cumulative sum.
                    let mut out: Vec<AgentEvent> = f
                        .usage
                        .as_ref()
                        .and_then(|usage| usage.get("total_tokens")?.as_u64())
                        .map(|tokens| {
                            tag(
                                parent,
                                AgentEvent::ContextUsage {
                                    tokens: Some(tokens),
                                    window: None,
                                },
                            )
                        })
                        .into_iter()
                        .collect();
                    if f.subtype == "task_progress" {
                        return out;
                    }
                    let status = match f.status.as_deref().unwrap_or("") {
                        "completed" | "complete" | "succeeded" | "success" => DoneStatus::Completed,
                        "failed" | "errored" | "error" => DoneStatus::Errored,
                        "killed" | "cancelled" | "canceled" | "stopped" | "interrupted" => {
                            DoneStatus::Interrupted
                        }
                        // Non-terminal notification shapes: nothing to close.
                        _ => return out,
                    };
                    // A typed fork's transcript is still to come: settled
                    // now, its tab would drop the replay as stragglers.
                    if let Some(fork) = self.typed_fork.as_mut().filter(|fork| fork.chip == *parent)
                    {
                        fork.status = Some(status);
                        return out;
                    }
                    out.push(tag(
                        parent,
                        AgentEvent::Done {
                            status,
                            result: None,
                            error: None,
                            session_id: None,
                        },
                    ));
                    return out;
                }
                // An AGENT task starting (subagent_type present — subagent-
                // owned shell tasks carry the same subtype without it):
                // record agentId → spawn id for SendMessage steer re-keying.
                if f.subtype == "task_started" {
                    let mut out = Vec::new();
                    if f.subagent_type.is_some()
                        && let (Some(task), Some(tool)) = (
                            f.task_id.as_deref().filter(|t| !t.is_empty()),
                            f.tool_use_id.as_deref().filter(|t| !t.is_empty()),
                        )
                    {
                        match self.agent_tasks.get(task) {
                            Some(spawn) if spawn != tool => {
                                let spawn = spawn.clone();
                                if let Some(text) = self.unaddressed_sends.remove(tool) {
                                    out.push(tag(&spawn, AgentEvent::UserMessage { text }));
                                }
                                self.spawn_aliases.insert(tool.to_owned(), spawn);
                            }
                            _ => {
                                self.agent_tasks.insert(task.to_owned(), tool.to_owned());
                                self.agent_spawn_tools.insert(tool.to_owned());
                            }
                        }
                        // A `context: fork` skill runs as a subagent under its
                        // Skill call's id, and this start precedes all of its
                        // traffic (live-verified 2.1.310). Re-decoded as a spawn,
                        // the chip gives that traffic a card and a tab to feed.
                        out.extend(self.skill_calls.remove(tool).map(|input| {
                            AgentEvent::ToolCall {
                                id: tool.to_owned(),
                                call: forked_skill_call(input),
                            }
                        }));
                    }
                    // A `/skill` typed as the prompt starts its fork with no tool
                    // id, named after the command (see [`TypedFork`]). Its chip,
                    // opened with the skill's prompt, gives the fork a row and a
                    // tab while the CLI holds its transcript back.
                    if f.subagent_type.is_some()
                        && f.tool_use_id.as_deref().is_none_or(str::is_empty)
                        && let Some(task) = f.task_id.as_deref().filter(|t| !t.is_empty())
                        && let Some(name) = f
                            .description
                            .as_deref()
                            .and_then(|d| d.split_whitespace().next())
                            .and_then(|command| command.strip_prefix('/'))
                            .filter(|name| !name.is_empty())
                    {
                        // A turn runs one at most. Should another start before
                        // the first settled, the first ends here, not run on as
                        // a chip nothing settles.
                        out.extend(self.settle_typed_fork(DoneStatus::Interrupted));
                        let chip = format!("forked-command-{name}-{task}");
                        self.agent_tasks.insert(task.to_owned(), chip.clone());
                        self.agent_spawn_tools.insert(chip.clone());
                        let prompt = f
                            .prompt
                            .as_ref()
                            .and_then(Value::as_str)
                            .filter(|p| !p.trim().is_empty());
                        out.push(AgentEvent::ToolCall {
                            id: chip.clone(),
                            call: forked_skill_call(serde_json::json!({ "skill": name })),
                        });
                        out.extend(prompt.map(|text| {
                            tag(
                                &chip,
                                AgentEvent::UserMessage {
                                    text: text.to_owned(),
                                },
                            )
                        }));
                        self.typed_fork = Some(TypedFork {
                            chip,
                            task: task.to_owned(),
                            echo: prompt.map(str::to_owned),
                            status: None,
                            session: f.session_id.clone(),
                            seen: std::collections::HashSet::new(),
                            replayed: None,
                        });
                    }
                    // The CLI lists a task before its task_started names the depth.
                    if let Some(task) = f.task_id.filter(|_| f.spawn_depth.is_some_and(|d| d > 1)) {
                        let listed = self.live_tasks.len();
                        self.live_tasks.retain(|t| t.id != task);
                        self.nested_agent_tasks.insert(task);
                        if self.live_tasks.len() != listed {
                            out.push(AgentEvent::BackgroundTasks {
                                tasks: self.live_tasks.clone(),
                            });
                        }
                    }
                    return out;
                }
                // The CLI retrying a failed API call waits between attempts
                // with nothing on the wire: keep the turn visibly alive, and
                // once the retries add up, say why it is slow — once.
                if f.subtype == "api_retry" {
                    let attempt = f.attempt.unwrap_or(1);
                    tracing::info!(
                        target: "zeron_harness::claude",
                        attempt,
                        max = ?f.max_retries,
                        status = ?f.error_status,
                        delay_ms = ?f.retry_delay_ms,
                        "Claude API retry"
                    );
                    let mut out = vec![AgentEvent::ReasoningDelta {
                        text: String::new(),
                    }];
                    if attempt >= 3 && !self.retry_noticed {
                        self.retry_noticed = true;
                        let why = match (f.error_status, f.error.as_ref().and_then(Value::as_str)) {
                            (Some(429), _) | (_, Some("rate_limit")) => {
                                "is rate limited".to_owned()
                            }
                            (Some(529), _) | (_, Some("overloaded")) => "is overloaded".to_owned(),
                            (Some(status), _) => format!("returned an error ({status})"),
                            (None, _) => "could not be reached".to_owned(),
                        };
                        let of = f
                            .max_retries
                            .map(|m| format!(" of {m}"))
                            .unwrap_or_default();
                        out.push(AgentEvent::Error {
                            message: format!(
                                "The Claude API {why} — still retrying (attempt {attempt}{of})."
                            ),
                        });
                    }
                    return out;
                }
                // The CLI's own compaction boundary. Must precede the init
                // gate below, which swallows every other system subtype.
                if f.subtype == "compact_boundary" {
                    let meta = f.compact_metadata.unwrap_or_default();
                    return vec![AgentEvent::Compacted {
                        pre_tokens: meta.pre_tokens,
                        post_tokens: meta.post_tokens,
                    }];
                }
                // Shells come from the driver's process list (`super::background`).
                if f.subtype == "background_tasks_changed" {
                    let now = chrono::Utc::now();
                    let tasks = f
                        .tasks
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|t| serde_json::from_value::<BackgroundTaskFrame>(t).ok())
                        .filter(|t| {
                            !t.task_id.is_empty()
                                && t.task_type != "local_bash"
                                && !self.nested_agent_tasks.contains(&t.task_id)
                        })
                        .map(|t| zeron_proto::BackgroundTask {
                            kind: match t.task_type.as_str() {
                                "local_agent" | "remote_agent" => {
                                    zeron_proto::BackgroundTaskKind::Agent
                                }
                                _ => zeron_proto::BackgroundTaskKind::Other,
                            },
                            command: t.description,
                            id: t.task_id,
                            started_at: now,
                            ..Default::default()
                        })
                        .collect::<Vec<_>>();
                    self.live_tasks = tasks.clone();
                    return vec![AgentEvent::BackgroundTasks { tasks }];
                }
                if f.subtype == "notification"
                    && f.key.as_deref() == Some("stop-hook-block-cap")
                    && f.text
                        .as_ref()
                        .and_then(Value::as_str)
                        .is_some_and(|text| text.starts_with("A hook blocked the turn from ending"))
                {
                    return vec![AgentEvent::Goal {
                        reading: GoalReading::Cap,
                    }];
                }
                if f.subtype == "status" {
                    return vec![AgentEvent::Compacting {
                        active: f.status.as_deref() == Some("compacting"),
                    }];
                }
                if f.subtype != "init" || self.saw_init {
                    return Vec::new();
                }
                self.saw_init = true;
                self.session_id = Some(f.session_id.clone());
                let memory = AgentEvent::MemoryFolder {
                    path: f
                        .memory_paths
                        .as_ref()
                        .and_then(|paths| paths.get("auto"))
                        .and_then(Value::as_str)
                        .filter(|path| !path.trim().is_empty())
                        .map(str::to_owned),
                    config: None,
                };
                let started = AgentEvent::SessionStarted {
                    harness: HarnessId::ClaudeCode,
                    model: f.model,
                    tools: f.tools,
                    cwd: f.cwd,
                    session_id: f.session_id,
                    assistant_message_id: self.assistant_message_id.clone(),
                };
                vec![started, memory]
            }

            // Frames with `parent_tool_use_id` set belong to a SUBAGENT's
            // nested transcript: a background subagent runs concurrently with
            // the parent's own stream, so folding them into the parent feed
            // would split a contiguous text block around phantom tool calls
            // (and a subagent's message boundaries must never rotate the
            // parent's assistant message id). They are wrapped in
            // `AgentEvent::Subagent` instead — the engine routes them to the
            // subagent's own doc.
            Frame::StreamEvent(f) => {
                if f.event.kind != "content_block_delta" {
                    return Vec::new();
                }
                if let Some(parent) = f.parent_tool_use_id.as_deref().map(|p| self.spawn_of(p)) {
                    let parent = &parent;
                    return match f.event.delta.kind.as_str() {
                        "text_delta" => vec![tag(
                            parent,
                            AgentEvent::TextDelta {
                                text: f.event.delta.text,
                            },
                        )],
                        "thinking_delta" if !f.event.delta.thinking.is_empty() => vec![tag(
                            parent,
                            AgentEvent::ReasoningDelta {
                                text: f.event.delta.thinking,
                            },
                        )],
                        // Subagent liveness heartbeats have no consumer; the
                        // parent turn is already done (eager-done policy).
                        _ => Vec::new(),
                    };
                }
                match f.event.delta.kind.as_str() {
                    "text_delta" => {
                        let parted = std::mem::take(&mut self.goal_break) && self.text_tail;
                        self.text_tail = true;
                        vec![AgentEvent::TextDelta {
                            text: if parted {
                                format!("\n\n{}", f.event.delta.text)
                            } else {
                                f.event.delta.text
                            },
                        }]
                    }
                    "thinking_delta" => {
                        self.text_tail &= f.event.delta.thinking.is_empty();
                        vec![AgentEvent::ReasoningDelta {
                            text: f.event.delta.thinking,
                        }]
                    }
                    // A big tool input (a 90-line Write) streams as a long run
                    // of input_json_delta frames with nothing else — minutes of
                    // apparent silence that reads as a stalled run. Surface
                    // them as empty reasoning deltas: the engine treats those
                    // as pure liveness heartbeats (never journaled/rendered).
                    "input_json_delta" => {
                        self.text_tail = false;
                        vec![AgentEvent::ReasoningDelta {
                            text: String::new(),
                        }]
                    }
                    _ => Vec::new(),
                }
            }

            Frame::Assistant(f) => {
                note_commands(&f, &mut self.command_calls);
                if let Some(parent) = f.parent_tool_use_id.as_deref().map(|p| self.spawn_of(p)) {
                    let parent = &parent;
                    if self.fork_repeat(parent, f.uuid.as_deref()) {
                        return Vec::new();
                    }
                    let mut out = subagent_message(&mut self.tool_paths, parent, &f);
                    for b in f.message.blocks() {
                        out.extend(self.advisor_events(Some(parent), &b));
                        self.note_skill_call(Some(parent), &b);
                    }
                    return out;
                }
                // Record spawn tool ids up front: `task_notification` keys on
                // them; a task may finish before a `task_started` arrives. A
                // Skill call waits for its task start: only a forked skill
                // gets one.
                for b in f.message.blocks() {
                    self.note_skill_call(None, &b);
                    if b.kind != "tool_use" {
                        continue;
                    }
                    self.text_tail = false;
                    match b.name.as_str() {
                        "mcp__zeron__computer" => {
                            self.computer_scripts.insert(b.id.clone());
                        }
                        "Agent" | "Task" => {
                            self.agent_spawn_tools.insert(b.id.clone());
                            if let Some(prompt) = spawn_prompt(&b) {
                                self.seeded_prompts.insert(b.id.clone(), prompt.to_owned());
                            }
                            if let Some(name) = b
                                .input
                                .get("name")
                                .and_then(Value::as_str)
                                .filter(|n| !n.is_empty())
                            {
                                self.agent_names.insert(name.to_owned(), b.id.clone());
                            }
                        }
                        "SendMessage" => {
                            if let Some((to, text)) = send_message(&b)
                                && self.steer_target(to).is_none()
                            {
                                self.unaddressed_sends.insert(b.id.clone(), text.to_owned());
                            }
                        }
                        "Skill" => {
                            self.skill_calls.insert(b.id.clone(), b.input.clone());
                        }
                        _ => {}
                    }
                }
                // Every main-channel assistant message is a cut point; the
                // engine keeps the latest one per reply entry.
                let anchor =
                    f.uuid
                        .as_deref()
                        .filter(|u| !u.is_empty())
                        .map(|uuid| AgentEvent::Anchor {
                            role: AnchorRole::Assistant,
                            id: uuid.to_owned(),
                            entry_id: None,
                        });
                let mut out: Vec<AgentEvent> = anchor.into_iter().collect();
                out.extend(
                    f.message
                        .blocks()
                        .filter(|b: &ContentBlock| b.kind == "tool_use")
                        .flat_map(|b| {
                            let decoded = decode_tool_use(&b.name, &b.input);
                            remember_tool_file(&mut self.tool_paths, &b.id, &decoded);
                            let call = AgentEvent::ToolCall {
                                id: b.id.clone(),
                                call: decoded,
                            };
                            // A spawn's `prompt` is the subagent's opening user
                            // message — a background spawn never echoes it on
                            // the child feed (child user frames carry tool
                            // results and steers only), so seed it here and
                            // the subagent transcript starts the way every
                            // chat does. A foreground spawn's echo is dropped
                            // against `seeded_prompts` in the user-frame arm.
                            let opening = spawn_prompt(&b).map(|prompt| {
                                tag(
                                    &b.id,
                                    AgentEvent::UserMessage {
                                        text: prompt.to_owned(),
                                    },
                                )
                            });
                            // A SendMessage steer never echoes on the child feed
                            // (live-verified) — surface it from the parent's own
                            // call, re-keyed onto the spawn it addresses.
                            let steer = send_message(&b).and_then(|(to, text)| {
                                Some(tag(
                                    self.steer_target(to)?,
                                    AgentEvent::UserMessage {
                                        text: text.to_owned(),
                                    },
                                ))
                            });
                            std::iter::once(call).chain(opening).chain(steer)
                        }),
                );
                for b in f.message.blocks() {
                    out.extend(self.advisor_events(None, &b));
                }
                self.last_model = f.message.model.clone().or(self.last_model.take());
                if let Some(usage) = &f.message.usage {
                    let fields = [
                        "input_tokens",
                        "cache_read_input_tokens",
                        "cache_creation_input_tokens",
                    ];
                    if fields
                        .iter()
                        .any(|key| usage.get(*key).and_then(Value::as_u64).is_some())
                    {
                        let tokens = fields
                            .iter()
                            .filter_map(|key| usage.get(*key).and_then(Value::as_u64))
                            .fold(0u64, u64::saturating_add);
                        out.push(AgentEvent::ContextUsage {
                            tokens: Some(tokens),
                            window: None,
                        });
                    }
                }
                // A failed turn (usage limit, billing, auth, overloaded, …)
                // carries a terse `error` code here — often with empty content
                // and no `result` error — so it must surface; held for the
                // result frame, which may carry the fuller `API Error:` text.
                if let Some(code) = &f.error {
                    self.rate_limited |= code == "rate_limit";
                    let message = if code == "rate_limit" {
                        // The CLI's own text says which model ran out and
                        // when it resets; the window wording is the fallback.
                        let pending = self.pending_limit.take();
                        self.limit_shown = true;
                        let text = f
                            .message
                            .blocks()
                            .filter(|b| b.kind == "text")
                            .map(|b| b.text.trim().to_owned())
                            .filter(|t| !t.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !text.is_empty() {
                            text
                        } else {
                            pending.unwrap_or_else(|| assistant_error_text(code))
                        }
                    } else {
                        assistant_error_text(code)
                    };
                    self.pending_error = Some(message);
                }
                // The enclosing assistant frame closes the streamed message
                // item; rotate so post-boundary deltas get a fresh id.
                if let Some(Some(reading)) = goal_answer(&f) {
                    out.push(AgentEvent::Goal { reading });
                }
                let (prev, _next) = self.rotate_for_steer();
                out.push(AgentEvent::AssistantMessageCompleted {
                    assistant_message_id: prev,
                });
                out
            }

            Frame::User(f) => {
                let feed = f.parent_tool_use_id.as_deref().map(|p| self.spawn_of(p));
                if let Some(parent) = feed.as_deref()
                    && self.fork_repeat(parent, f.uuid.as_deref())
                {
                    return Vec::new();
                }
                // One structured result per frame: it names the frame's one
                // tool_result block, so a multi-result frame gets none.
                let results: Vec<ContentBlock> = f
                    .message
                    .blocks()
                    .filter(|b: &ContentBlock| b.kind == "tool_result")
                    .collect();
                let diff = (results.len() == 1)
                    .then(|| f.tool_use_result.as_ref().and_then(file_diff))
                    .flatten();
                if f.parent_tool_use_id.is_none() {
                    // A skill whose result came back without a task start ran
                    // inline: it never forks now.
                    for b in &results {
                        self.skill_calls.remove(&b.tool_use_id);
                    }
                }
                let skill_paths: Vec<AgentEvent> = f
                    .message
                    .blocks()
                    .filter(|b: &ContentBlock| b.kind == "text")
                    .filter_map(|b| self.skill_loaded(feed.as_deref(), b.text.trim_start()))
                    .collect();
                let scripts: Vec<Option<String>> = results
                    .iter()
                    .map(|b| {
                        self.computer_scripts
                            .remove(&b.tool_use_id)
                            .then(|| result_text(&b.content))
                            .and_then(|text| {
                                text.lines()
                                    .find(|line| !line.trim().is_empty())
                                    .map(str::to_owned)
                            })
                    })
                    .collect();
                let mut tool_results: Vec<AgentEvent> = results
                    .iter()
                    .zip(scripts)
                    .map(|(b, script)| {
                        tool_result(b, &mut self.command_calls, script, diff.clone())
                    })
                    .collect();
                self.attach_result_images(&f, &results, &mut tool_results);
                if let Some(parent) = &feed {
                    let loaded_inline = !skill_paths.is_empty();
                    // A subagent's tool results echo on the main channel too;
                    // they belong to its transcript, attributed like its calls.
                    let mut out: Vec<AgentEvent> = tool_results
                        .into_iter()
                        .map(|event| tag(parent, event))
                        .chain(skill_paths)
                        .collect();
                    // A meta frame's text is bookkeeping (the image scale note
                    // is one). It must not read as a steer.
                    if f.is_meta {
                        return out;
                    }
                    // A tagged user frame's TEXT blocks are the parent
                    // steering its subagent (SendMessage-style follow-ups —
                    // tool results ride their own blocks, filtered above).
                    // Synthetic harness injections are not conversation, and
                    // must not read as a steer — see [`is_synthetic_user_text`].
                    // A foreground spawn's echo of the prompt already seeded
                    // from its tool_use block is not a steer either, nor is a
                    // typed fork's replay of the prompt its tab opened with.
                    let mut echo = self
                        .typed_fork
                        .as_mut()
                        .filter(|fork| fork.chip == *parent)
                        .map(|fork| &mut fork.echo);
                    for b in f.message.blocks() {
                        // A forked skill's tab opens with its skill's text; an inline load's is bookkeeping.
                        let forked_skill =
                            !loaded_inline && b.text.trim_start().starts_with(SKILL_BASE_DIR);
                        if b.kind != "text"
                            || b.text.trim().is_empty()
                            || (is_synthetic_user_text(&b.text) && !forked_skill)
                        {
                            continue;
                        }
                        if self
                            .seeded_prompts
                            .get(parent)
                            .is_some_and(|p| *p == b.text)
                        {
                            self.seeded_prompts.remove(parent);
                            continue;
                        }
                        if echo
                            .as_mut()
                            .and_then(|echo| echo.take_if(|p| p.trim() == b.text.trim()))
                            .is_some()
                        {
                            continue;
                        }
                        out.push(tag(parent, AgentEvent::UserMessage { text: b.text }));
                    }
                    return out;
                }
                // A replayed prompt (`--replay-user-messages`) names the
                // checkpoint before it; tool-result frames carry no text and
                // no anchor of their own.
                let anchor = f
                    .uuid
                    .as_deref()
                    .filter(|u| !u.is_empty())
                    .filter(|_| {
                        // The driver sends prompts as a plain string, and
                        // the echo keeps that shape; steers and SDK callers
                        // use text blocks.
                        let plain = f.message.content.as_str().map(str::trim);
                        plain.is_some_and(|t| !t.is_empty() && !is_synthetic_user_text(t))
                            || f.message.blocks().any(|b: ContentBlock| {
                                b.kind == "text"
                                    && !b.text.trim().is_empty()
                                    && !is_synthetic_user_text(&b.text)
                            })
                    })
                    .map(|uuid| AgentEvent::Anchor {
                        role: AnchorRole::User,
                        id: uuid.to_owned(),
                        entry_id: None,
                    });
                let goal = goal_check(&f).map(|reading| AgentEvent::Goal { reading });
                self.goal_break |= goal.is_some();
                anchor
                    .into_iter()
                    .chain(tool_results)
                    .chain(skill_paths)
                    .chain(goal)
                    .collect()
            }

            // A claude.ai plan window was hit. A hard `rejected` blocks the
            // turn — make it visible; allowed/allowed_warning stay quiet, and
            // so does a reject the account's overage carries past.
            Frame::RateLimit(f) => {
                let kind = f
                    .rate_limit_info
                    .rate_limit_type
                    .clone()
                    .unwrap_or_default();
                if !f.rate_limit_info.blocks() {
                    self.rejected_windows.remove(&kind);
                    return Vec::new();
                }
                let window = rate_window_label(&kind);
                self.rejected_windows
                    .insert(kind, f.rate_limit_info.resets_at);
                self.rate_limited = true;
                if !self.limit_shown {
                    // Held for the assistant error frame that follows (see
                    // `pending_limit`); the result shows it if none does.
                    self.pending_limit = Some(format!(
                        "Claude {window} limit reached — the turn was blocked. Try again after it resets."
                    ));
                }
                vec![self.usage_limit_event()]
            }

            Frame::Result(f) => {
                self.goal_break = false;
                self.text_tail = false;
                self.limit_shown = false;
                let limit = self
                    .pending_limit
                    .take()
                    .map(|message| AgentEvent::Error { message });
                let held = self
                    .pending_error
                    .take()
                    .filter(|_| !has_api_error_text(&f));
                let error_shown = std::mem::take(&mut self.turn_error_shown)
                    || held.is_some()
                    || limit.is_some();
                self.retry_noticed = false;
                // A result line that would not parse (see `parse_frame`):
                // its turn still ends, with what little the line told us.
                if f.unreadable {
                    tracing::warn!(target: "zeron_harness::claude", "unreadable result frame");
                    let failed = f.is_error && !interrupted;
                    let status = if interrupted {
                        DoneStatus::Interrupted
                    } else if failed {
                        DoneStatus::Errored
                    } else {
                        DoneStatus::Completed
                    };
                    let mut out = self.settle_pending_advisors();
                    out.extend(limit);
                    out.extend(held.map(|message| AgentEvent::Error { message }));
                    out.extend(
                        std::mem::take(&mut self.rate_limited).then(|| self.usage_limit_event()),
                    );
                    self.rejected_windows.clear();
                    out.extend(self.settle_typed_fork(status));
                    out.push(AgentEvent::Done {
                        status,
                        result: None,
                        error: (failed && !error_shown)
                            .then(|| "Claude's result for this turn could not be read.".to_owned()),
                        session_id: self.session_id.clone(),
                    });
                    return out;
                }
                let model_usage = self
                    .last_model
                    .as_ref()
                    .and_then(|model| {
                        f.model_usage.get(model).or_else(|| {
                            f.model_usage.values().find(|entry| {
                                entry.get("canonicalModel").and_then(Value::as_str)
                                    == Some(model.as_str())
                            })
                        })
                    })
                    .or_else(|| {
                        (f.model_usage.len() == 1)
                            .then(|| f.model_usage.values().next())
                            .flatten()
                    });
                let window = model_usage
                    .and_then(|entry| entry.get("contextWindow"))
                    .and_then(Value::as_u64)
                    .filter(|n| *n > 0);
                if let Some(id) = &f.session_id {
                    self.session_id = Some(id.clone());
                }
                let cost =
                    f.total_cost_usd
                        .zip(self.session_id.clone())
                        .map(|(total_usd, session_id)| AgentEvent::Cost {
                            session_id,
                            total_usd,
                        });
                let usage = AgentEvent::Usage {
                    input_tokens: f.usage.input_tokens,
                    output_tokens: f.usage.output_tokens,
                };
                let cache = (f.usage.cache_read_input_tokens + f.usage.cache_creation_input_tokens
                    > 0)
                .then(|| AgentEvent::PromptCache {
                    read_tokens: f.usage.cache_read_input_tokens,
                    write_tokens: f.usage.cache_creation_input_tokens,
                    ttl_secs: if f.usage.cache_creation.ephemeral_1h_input_tokens > 0 {
                        Some(3600)
                    } else if f.usage.cache_creation.ephemeral_5m_input_tokens > 0 {
                        Some(300)
                    } else {
                        None
                    },
                });
                let failure = (f.subtype == "success" && !interrupted && !aborted(&f))
                    .then(|| api_failure(&f))
                    .flatten();
                self.rate_limited |= f.api_error_status == Some(429)
                    || failure
                        .as_deref()
                        .is_some_and(|text| text.contains("rate_limit_error"));
                let usage_limit =
                    std::mem::take(&mut self.rate_limited).then(|| self.usage_limit_event());
                self.rejected_windows.clear();
                let done = if let Some(error) = failure {
                    AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: (!error_shown || has_api_error_text(&f)).then_some(error),
                        session_id: f.session_id,
                    }
                } else if f.subtype == "success" {
                    AgentEvent::Done {
                        status: if interrupted || aborted(&f) {
                            DoneStatus::Interrupted
                        } else {
                            DoneStatus::Completed
                        },
                        result: f.result,
                        error: None,
                        session_id: f.session_id,
                    }
                } else {
                    // Split the CLI's internal `[ede_diagnostic]` breadcrumbs
                    // off the real errors: diagnostics are debug-logged, never
                    // surfaced as transcript error parts.
                    let (diagnostics, errors): (Vec<String>, Vec<String>) = f
                        .errors
                        .iter()
                        .map(|e| match e {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .partition(|m| is_internal_diagnostic(m));
                    for diagnostic in &diagnostics {
                        tracing::debug!(
                            target: "zeron_harness::claude",
                            "internal CLI diagnostic (not surfaced): {diagnostic}"
                        );
                    }
                    let error = if !errors.is_empty() {
                        // Real user-relevant errors — surface verbatim.
                        Some(errors.join("; "))
                    } else {
                        match f.subtype.as_str() {
                            // Known run-failure subtypes stay visible with
                            // their mapped human wording (never blank — a
                            // blank error folds to no part and the failed
                            // turn reads as a silent non-reply).
                            "error_max_turns"
                            | "error_max_budget_usd"
                            | "error_max_structured_output_retries" => {
                                Some(result_error_text(&f.subtype).to_owned())
                            }
                            // Diagnostic-only ends (the CLI's turn-accounting
                            // telemetry, typically `error_during_execution`
                            // after an abort): nothing user-relevant to show.
                            _ if !diagnostics.is_empty() => None,
                            // The failure already has its part; a generic
                            // line under it adds nothing.
                            _ if error_shown => None,
                            _ => Some(result_error_text(&f.subtype).to_owned()),
                        }
                    };
                    let interrupted = interrupted || aborted(&f);
                    AgentEvent::Done {
                        status: if interrupted {
                            DoneStatus::Interrupted
                        } else {
                            DoneStatus::Errored
                        },
                        result: None,
                        error,
                        session_id: f.session_id,
                    }
                };
                let mut out = self.settle_pending_advisors();
                out.extend(limit);
                out.extend(held.map(|message| AgentEvent::Error { message }));
                out.extend(usage_limit);
                if let Some(window) = window {
                    out.push(AgentEvent::ContextUsage {
                        tokens: None,
                        window: Some(window),
                    });
                }
                out.extend(cache);
                out.extend(cost);
                out.push(usage);
                if let AgentEvent::Done { status, .. } = &done {
                    out.extend(self.settle_typed_fork(*status));
                }
                out.push(done);
                out
            }

            // Control frames are handled by the run loop, not normalized.
            Frame::ControlRequest(_)
            | Frame::ControlResponse(_)
            | Frame::CommandLifecycle(_)
            | Frame::PromptSuggestion(_)
            | Frame::Other => Vec::new(),
        }
    }
}

fn session_file(config_root: &std::path::Path, session_id: &str) -> Option<std::fs::File> {
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    std::fs::read_dir(config_root.join("projects"))
        .ok()?
        .flatten()
        .find_map(|project| {
            std::fs::File::open(project.path().join(format!("{session_id}.jsonl"))).ok()
        })
}

pub(crate) fn started_in_code_mode(config_root: &std::path::Path, session_id: &str) -> bool {
    use std::io::BufRead as _;
    let Some(file) = session_file(config_root, session_id) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        let Ok(record) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        match record.get("type").and_then(Value::as_str) {
            Some("repl-mode") => {
                return record.get("replMode").and_then(Value::as_bool) == Some(true);
            }
            Some("user" | "assistant") => return false,
            _ => {}
        }
    }
}

const SUMMARY_TAIL_BYTES: u64 = 8 << 20;
const SUMMARY_CHARS: usize = 6_000;

/// Matched on the boundary's `preTokens`, so an earlier compaction's summary is never taken for this one.
pub(crate) fn compact_summary(
    config_root: &std::path::Path,
    session_id: &str,
    pre_tokens: u64,
) -> Option<String> {
    use std::io::{Read as _, Seek as _};
    let mut file = session_file(config_root, session_id)?;
    let len = file.metadata().ok()?.len();
    file.seek(std::io::SeekFrom::Start(
        len.saturating_sub(SUMMARY_TAIL_BYTES),
    ))
    .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let mut lines = tail.lines().rev().peekable();
    let mut summary = None;
    while let Some(line) = lines.next() {
        if line.contains("\"isCompactSummary\":true") {
            summary = Some(line);
            continue;
        }
        if !line.contains("\"compact_boundary\"") {
            continue;
        }
        let boundary: Value = serde_json::from_str(line).ok()?;
        if boundary
            .pointer("/compactMetadata/preTokens")
            .and_then(Value::as_u64)
            != Some(pre_tokens)
        {
            return None;
        }
        let record: Value = serde_json::from_str(summary?).ok()?;
        let content = record.pointer("/message/content")?;
        let text = match content {
            Value::String(text) => text.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => return None,
        };
        return Some(summary_body(&text));
    }
    None
}

fn summary_body(text: &str) -> String {
    let body = text
        .split_once("</tools-used-before-summary>")
        .map_or(text, |(_, rest)| rest);
    let body = body
        .split_once("\n\nIf you need specific details from before compaction")
        .map_or(body, |(head, _)| head)
        .trim();
    let body = body.strip_prefix("This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.").unwrap_or(body).trim();
    if body.chars().count() <= SUMMARY_CHARS {
        return body.to_owned();
    }
    let cut: String = body.chars().take(SUMMARY_CHARS).collect();
    format!("{}...", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_edit_past_the_diff_cap_keeps_the_changed_lines() {
        let filler: String = (0..4000)
            .map(|n| format!("line {n:05} of filler\n"))
            .collect();
        assert!(filler.len() > 64 * 1024);
        let original = format!("{filler}beta\ntail one\ntail two\n{filler}");
        let diff = file_diff(&json!({
            "filePath": "/w/big.rs",
            "originalFile": original,
            "oldString": "beta",
            "newString": "delta",
            "replaceAll": false,
        }))
        .unwrap();
        assert_eq!(diff.line_offset, Some(3997));
        assert_eq!(
            diff.old_text.as_deref(),
            Some(
                "line 03997 of filler\nline 03998 of filler\nline 03999 of filler\nbeta\ntail one\ntail two\nline 00000 of filler\n"
            )
        );
        assert_eq!(
            diff.new_text,
            "line 03997 of filler\nline 03998 of filler\nline 03999 of filler\ndelta\ntail one\ntail two\nline 00000 of filler\n"
        );
    }

    #[test]
    fn decodes_typed_tools() {
        assert_eq!(
            decode_tool_use("Bash", &json!({"command": "ls -la"})),
            ToolCall::Exec {
                command: "ls -la".into()
            }
        );
        assert_eq!(
            decode_tool_use(
                "Edit",
                &json!({"file_path": "/a", "old_string": "x", "new_string": "y"})
            ),
            ToolCall::EditFile {
                path: "/a".into(),
                old_string: Some("x".into()),
                new_string: Some("y".into())
            }
        );
        assert_eq!(
            decode_tool_use(
                "TodoWrite",
                &json!({"todos": [{"content": "t", "status": "completed"}]})
            ),
            ToolCall::Todo {
                items: vec![TodoItem::new("t", TodoStatus::Completed)]
            }
        );
        // Claude's in-progress state survives; unknown/missing reads as pending.
        assert_eq!(
            decode_tool_use(
                "TodoWrite",
                &json!({"todos": [
                    {"content": "a", "status": "completed"},
                    {"content": "b", "status": "in_progress", "activeForm": "Doing b"},
                    {"content": "c", "status": "pending"},
                    {"content": "d"},
                ]})
            ),
            ToolCall::Todo {
                items: vec![
                    TodoItem::new("a", TodoStatus::Completed),
                    TodoItem::new("b", TodoStatus::InProgress),
                    TodoItem::new("c", TodoStatus::Pending),
                    TodoItem::new("d", TodoStatus::Pending),
                ]
            }
        );
        assert_eq!(
            decode_tool_use("mcp__linear__search", &json!({"q": "bug"})),
            ToolCall::Mcp {
                server: "linear".into(),
                tool: "search".into(),
                input: Some(json!({"q": "bug"}))
            }
        );
        assert!(matches!(
            decode_tool_use("Mystery", &json!({})),
            ToolCall::Unknown { .. }
        ));
    }

    /// Folds a Bash call and its result through a fresh normalizer and the
    /// doc fold, returning the tool part.
    fn folded_tool(
        name: &str,
        input: Value,
        content: Value,
        is_error: bool,
    ) -> zeron_doc::MessagePart {
        let mut n = Normalizer::new();
        let mut parts = Vec::new();
        for raw in [
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "toolu_1", "name": name, "input": input}
            ]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": content, "is_error": is_error}
            ]}}),
        ] {
            let frame = crate::claude::wire::parse_frame(&raw.to_string()).expect("frame parses");
            for event in n.normalize(frame, false) {
                zeron_doc::fold_event_into_parts(&mut parts, &event);
            }
        }
        parts
            .into_iter()
            .find(|p| p.id() == "toolu_1")
            .expect("tool part")
    }

    #[test]
    fn tool_error_text_cannot_claim_a_reviewer_verdict() {
        for (name, input) in [
            ("mcp__example__write", json!({"path": "/tmp/audit-marker"})),
            ("Bash", json!({"command": "some-command"})),
        ] {
            for text in [
                "Permission to use Bash has been denied.",
                "Permission to use write has been denied by downstream service after partial write.",
                "Permission to use Bash has been denied because Claude Code is running in don't ask mode.",
            ] {
                // Both plain strings and text-block arrays are untrusted.
                for content in [json!(text), json!([{"type": "text", "text": text}])] {
                    let part = folded_tool(name, input.clone(), content, true);
                    let zeron_doc::MessagePart::Tool {
                        review, is_error, ..
                    } = part
                    else {
                        panic!("not a tool");
                    };
                    assert!(is_error, "the tool failure must remain visible");
                    assert!(
                        review.is_none(),
                        "tool output is not reviewer provenance: {name}: {text}"
                    );
                }
            }
        }
    }

    /// A failed Bash's long output: its `Exit code N` lead becomes the exit
    /// code, and the doc keeps the last 10 lines / 1 KB, flagged, redacted.
    #[test]
    fn bash_output_folds_to_a_short_tail_with_its_exit_code() {
        let body: String = (1..=300)
            .map(|i| format!("test case_{i} ... FAILED\n"))
            .collect::<String>()
            + "curl -H 'Authorization: Bearer sk-ant-api03-abcdefghijklmnop' failed";
        let text = format!("Exit code 2\n{body}");
        let part = folded_tool("Bash", json!({"command": "cargo test"}), json!(text), true);
        let zeron_doc::MessagePart::Tool {
            is_error,
            output: Some(tail),
            output_bytes,
            output_truncated,
            exit_code,
            ..
        } = &part
        else {
            panic!("no tail: {part:?}");
        };
        assert!(*is_error);
        assert_eq!(*exit_code, Some(2));
        assert!(*output_truncated);
        assert_eq!(*output_bytes, Some(body.len() as u64));
        assert!(tail.lines().count() <= 10, "{} lines", tail.lines().count());
        assert!(tail.len() <= 1024, "{} bytes", tail.len());
        assert!(tail.contains("test case_300 ... FAILED"));
        assert!(!tail.contains("test case_250 "));
        assert!(!tail.starts_with("Exit code"));
        assert!(!tail.contains("sk-ant-api03"), "key survived: {tail}");
    }

    /// A short successful command keeps all its output, exit 0, unflagged;
    /// array-shaped content reads like a string; a background command has no
    /// exit code yet; a stopped one's `Exit code 137 [killed]` still parses.
    #[test]
    fn bash_results_read_their_exit_status() {
        let ok = folded_tool(
            "Bash",
            json!({"command": "ls"}),
            json!([{"type": "text", "text": "a.rs\nb.rs\n"}]),
            false,
        );
        assert!(matches!(
            &ok,
            zeron_doc::MessagePart::Tool { output: Some(o), exit_code: Some(0), output_truncated: false, .. }
                if o == "a.rs\nb.rs"
        ));
        let bg = folded_tool(
            "Bash",
            json!({"command": "npm run dev", "run_in_background": true}),
            json!("Command running in background with ID: b1"),
            false,
        );
        assert!(matches!(
            &bg,
            zeron_doc::MessagePart::Tool {
                exit_code: None,
                output: Some(_),
                ..
            }
        ));
        let killed = folded_tool(
            "Bash",
            json!({"command": "sleep 99"}),
            json!("Exit code 137 [killed]"),
            true,
        );
        assert!(matches!(
            &killed,
            zeron_doc::MessagePart::Tool {
                exit_code: Some(137),
                output: None,
                ..
            }
        ));
    }

    /// A file read's result never reaches the event, let alone the doc.
    #[test]
    fn a_read_result_keeps_no_output() {
        let mut n = Normalizer::new();
        let mut events = Vec::new();
        for raw in [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_r","name":"Read","input":{"file_path":"/w/.env"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_r","content":"API_KEY=hunter2"}]}}"#,
        ] {
            events.extend(n.normalize(crate::claude::wire::parse_frame(raw).unwrap(), false));
        }
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolResult {
                output: None,
                exit_code: None,
                ..
            }
        )));
        let part = folded_tool(
            "Read",
            json!({"file_path": "/w/.env"}),
            json!("API_KEY=hunter2"),
            false,
        );
        assert!(matches!(
            &part,
            zeron_doc::MessagePart::Tool {
                output: None,
                exit_code: None,
                ..
            }
        ));
    }

    fn normalize_one(raw: &str) -> Vec<AgentEvent> {
        let frame = crate::claude::wire::parse_frame(raw).expect("frame parses");
        Normalizer::new().normalize(frame, false)
    }

    #[test]
    fn a_rejected_window_carried_by_overage_is_not_an_error() {
        // The event, then the turn's end: errors shown across both.
        let errors = |event: &str| {
            let mut norm = Normalizer::new();
            [
                event,
                r#"{"type":"result","subtype":"success","result":"ok","session_id":"s"}"#,
            ]
            .iter()
            .flat_map(|raw| norm.normalize(crate::claude::wire::parse_frame(raw).unwrap(), false))
            .filter(|e| matches!(e, AgentEvent::Error { .. }))
            .count()
        };
        assert_eq!(
            errors(
                r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","overageStatus":"rejected"}}"#
            ),
            1
        );
        for overage in [
            r#""overageStatus":"allowed""#,
            r#""overageStatus":"allowed_warning""#,
            r#""isUsingOverage":true"#,
        ] {
            let raw = format!(
                r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","rateLimitType":"five_hour",{overage}}}}}"#
            );
            assert_eq!(errors(&raw), 0, "{overage}");
        }
    }

    #[test]
    fn usage_limit_resets_when_every_rejected_window_has() {
        let mut n = Normalizer::new();
        let mut frame = |status: &str, kind: &str, reset: &str| {
            let raw = format!(
                r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"{status}","rateLimitType":"{kind}"{reset}}}}}"#
            );
            n.normalize(crate::claude::wire::parse_frame(&raw).unwrap(), false)
                .into_iter()
                .find_map(|event| match event {
                    AgentEvent::UsageLimit { resets_at } => Some(resets_at),
                    _ => None,
                })
        };
        assert_eq!(
            frame("rejected", "five_hour", r#","resetsAt":100"#),
            Some(Some(100_000))
        );
        assert_eq!(
            frame("rejected", "seven_day", r#","resetsAt":200"#),
            Some(Some(200_000))
        );
        assert_eq!(frame("rejected", "seven_day_opus", ""), Some(None));
        assert_eq!(frame("allowed", "seven_day_opus", ""), None);
        let result = n.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"result","subtype":"success","result":""}"#,
            )
            .unwrap(),
            false,
        );
        assert!(result.contains(&AgentEvent::UsageLimit {
            resets_at: Some(200_000)
        }));
    }

    #[test]
    fn rate_limit_assistant_code_reports_a_limit_without_a_reset() {
        let mut n = Normalizer::new();
        n.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"assistant","error":"rate_limit","message":{"id":"m","content":[]}}"#,
            )
            .unwrap(),
            false,
        );
        let result = n.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"result","subtype":"success","result":""}"#,
            )
            .unwrap(),
            false,
        );
        assert!(result.contains(&AgentEvent::UsageLimit { resets_at: None }));
    }

    fn result_done(raw: &str) -> AgentEvent {
        let events = normalize_one(raw);
        assert_eq!(events.len(), 2, "usage + done");
        events.into_iter().nth(1).expect("done event")
    }

    /// Sanitized live frames from claude 2.1.273 running `/compact` under
    /// `--print --input-format stream-json --output-format stream-json
    /// --verbose --resume <id>`, in wire order.
    #[test]
    fn replayed_prompts_and_assistant_frames_carry_anchors() {
        let user = normalize_one(
            r#"{"type":"user","uuid":"u-1","message":{"role":"user","content":[{"type":"text","text":"fix the bug"}]}}"#,
        );
        assert_eq!(
            user,
            vec![AgentEvent::Anchor {
                role: AnchorRole::User,
                id: "u-1".into(),
                entry_id: None,
            }]
        );
        // The driver's own prompt shape: a plain string, echoed back as is.
        let plain = normalize_one(
            r#"{"type":"user","uuid":"u-3","message":{"role":"user","content":"fix the bug"}}"#,
        );
        assert_eq!(
            plain,
            vec![AgentEvent::Anchor {
                role: AnchorRole::User,
                id: "u-3".into(),
                entry_id: None,
            }]
        );
        // Tool-result frames name no checkpoint, uuid or not.
        let results = normalize_one(
            r#"{"type":"user","uuid":"u-2","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        );
        assert!(
            !results
                .iter()
                .any(|e| matches!(e, AgentEvent::Anchor { .. })),
            "{results:?}"
        );
        let assistant = normalize_one(
            r#"{"type":"assistant","uuid":"a-1","message":{"role":"assistant","content":[{"type":"text","text":"done"}]}}"#,
        );
        assert_eq!(
            assistant.first(),
            Some(&AgentEvent::Anchor {
                role: AnchorRole::Assistant,
                id: "a-1".into(),
                entry_id: None,
            })
        );
        // Subagent traffic is never a cut point of the parent session.
        let child = normalize_one(
            r#"{"type":"assistant","uuid":"a-2","parent_tool_use_id":"toolu_sub","message":{"role":"assistant","content":[{"type":"text","text":"child"}]}}"#,
        );
        assert!(
            !child.iter().any(|e| matches!(e, AgentEvent::Anchor { .. })),
            "{child:?}"
        );
    }

    /// Live frames from claude 2.1.278 (`--output-format stream-json
    /// --verbose`), paths shortened: a Write create, a Write update, an Edit.
    #[test]
    fn write_and_edit_results_carry_the_file_diff() {
        let create = normalize_one(
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"File created successfully at: /w/hello.txt"}]},"parent_tool_use_id":null,"tool_use_result":{"type":"create","filePath":"/w/hello.txt","content":"hi\nthere","structuredPatch":[],"originalFile":null,"userModified":false}}"#,
        );
        assert_eq!(
            create,
            vec![AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: None,
                diff: Some(ToolDiff {
                    path: "/w/hello.txt".into(),
                    old_text: None,
                    new_text: "hi\nthere".into(),
                    line_offset: None,
                }),
                exit_code: None,
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
            }]
        );
        let update = normalize_one(
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t2","type":"tool_result","content":"The file /w/big.txt has been updated successfully."}]},"parent_tool_use_id":null,"tool_use_result":{"type":"update","filePath":"/w/big.txt","content":"one\nTWO\nthree\nfour\n","structuredPatch":[{"oldStart":1,"oldLines":3,"newStart":1,"newLines":4,"lines":[" one","-two","+TWO"," three","+four"]}],"originalFile":"one\ntwo\nthree\n","userModified":false}}"#,
        );
        assert_eq!(
            update,
            vec![AgentEvent::ToolResult {
                id: "t2".into(),
                is_error: false,
                output: None,
                diff: Some(ToolDiff {
                    path: "/w/big.txt".into(),
                    old_text: Some("one\ntwo\nthree\n".into()),
                    new_text: "one\nTWO\nthree\nfour\n".into(),
                    line_offset: None,
                }),
                exit_code: None,
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
            }]
        );
        // Edit names the replaced span, not the new file: rebuilt from the
        // original, one occurrence unless `replaceAll`.
        let edit = normalize_one(
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t3","type":"tool_result","content":"The file /w/notes.txt has been updated successfully."}]},"parent_tool_use_id":null,"tool_use_result":{"filePath":"/w/notes.txt","oldString":"beta","newString":"delta","originalFile":"alpha\nbeta\ngamma\nbeta\n","structuredPatch":[{"oldStart":1,"oldLines":3,"newStart":1,"newLines":3,"lines":[" alpha","-beta","+delta"," gamma"]}],"userModified":false,"replaceAll":false}}"#,
        );
        assert_eq!(
            edit,
            vec![AgentEvent::ToolResult {
                id: "t3".into(),
                is_error: false,
                output: None,
                diff: Some(ToolDiff {
                    path: "/w/notes.txt".into(),
                    old_text: Some("alpha\nbeta\ngamma\nbeta\n".into()),
                    new_text: "alpha\ndelta\ngamma\nbeta\n".into(),
                    line_offset: None,
                }),
                exit_code: None,
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
            }]
        );
        let all = normalize_one(
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t4","type":"tool_result","content":"ok"}]},"tool_use_result":{"filePath":"/w/notes.txt","oldString":"beta","newString":"delta","originalFile":"beta\nbeta\n","structuredPatch":[],"userModified":false,"replaceAll":true}}"#,
        );
        let Some(AgentEvent::ToolResult {
            diff: Some(diff), ..
        }) = all.first()
        else {
            panic!("{all:?}");
        };
        assert_eq!(diff.new_text, "delta\ndelta\n");
        // A subagent's write is tagged like its call, diff intact.
        let child = normalize_one(
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"role":"user","content":[{"tool_use_id":"t5","type":"tool_result","content":"ok"}]},"tool_use_result":{"type":"create","filePath":"/w/c.txt","content":"x","structuredPatch":[],"originalFile":null}}"#,
        );
        assert!(
            matches!(
                child.first(),
                Some(AgentEvent::Subagent { parent_tool_use_id, event })
                    if parent_tool_use_id == "toolu_sub"
                        && matches!(**event, AgentEvent::ToolResult { diff: Some(_), .. })
            ),
            "{child:?}"
        );
        // Not a file change: a tool error (string), a Read (nested `file`),
        // a Bash result — each resolves without a diff.
        for raw in [
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"<tool_use_error>File has not been read yet.</tool_use_error>","is_error":true,"tool_use_id":"t6"}]},"tool_use_result":"Error: File has not been read yet."}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t7","type":"tool_result","content":"1\tone\n"}]},"tool_use_result":{"type":"text","file":{"filePath":"/w/big.txt","content":"one\n","numLines":1,"startLine":1,"totalLines":1}}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t8","type":"tool_result","content":"ok"}]},"tool_use_result":{"stdout":"ok","stderr":"","interrupted":false}}"#,
        ] {
            let events = normalize_one(raw);
            assert!(
                matches!(
                    events.as_slice(),
                    [AgentEvent::ToolResult { diff: None, .. }]
                ),
                "{events:?}"
            );
        }
    }

    #[test]
    fn only_the_zeron_computer_script_result_keeps_its_first_output_line() {
        let mut normalizer = Normalizer::new();
        let mut feed = |raw: &str| {
            let frame = crate::claude::wire::parse_frame(raw).expect("frame parses");
            normalizer.normalize(frame, false)
        };
        feed(
            r#"{"type":"assistant","uuid":"a-9","message":{"id":"m9","role":"assistant","content":[{"type":"tool_use","id":"cu1","name":"mcp__zeron__computer","input":{"code":"1"}},{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"/w/.env"}}]}}"#,
        );
        let outputs = |events: Vec<AgentEvent>| {
            events
                .into_iter()
                .filter_map(|event| match event {
                    AgentEvent::ToolResult { id, output, .. } => Some((id, output)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            outputs(feed(
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"cu1","content":[{"type":"text","text":"{\"appName\":\"Calculator\",\"actions\":[]}"},{"type":"text","text":"Window: Calculator"}]}]}}"#,
            )),
            [(
                "cu1".to_owned(),
                Some(r#"{"appName":"Calculator","actions":[]}"#.to_owned())
            )]
        );
        assert_eq!(
            outputs(feed(
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r1","content":"secret listing"}]}}"#,
            )),
            [("r1".to_owned(), None)]
        );
    }

    #[test]
    fn a_compaction_run_reports_its_start_end_and_boundary() {
        let mut normalizer = Normalizer::new();
        let mut feed = |raw: &str| {
            let frame = crate::claude::wire::parse_frame(raw).expect("frame parses");
            normalizer.normalize(frame, false)
        };
        assert!(matches!(
            feed(r#"{"type":"system","subtype":"init","model":"m","cwd":"/x","session_id":"s1"}"#)
                .as_slice(),
            [
                AgentEvent::SessionStarted { .. },
                AgentEvent::MemoryFolder { path: None, .. }
            ]
        ));
        assert_eq!(
            feed(r#"{"type":"system","subtype":"status","status":"compacting","session_id":"s1"}"#),
            vec![AgentEvent::Compacting { active: true }]
        );
        assert_eq!(
            feed(
                r#"{"type":"system","subtype":"status","status":null,"compact_result":"success","session_id":"s1"}"#
            ),
            vec![AgentEvent::Compacting { active: false }]
        );
        // The CLI re-inits after compacting; the dedupe must keep swallowing it.
        assert!(feed(r#"{"type":"system","subtype":"init","session_id":"s1"}"#).is_empty());
        assert_eq!(
            feed(
                r#"{"type":"system","subtype":"compact_boundary","session_id":"s1","compact_metadata":{"trigger":"manual","pre_tokens":22762,"post_tokens":2326,"cumulative_dropped_tokens":20436,"duration_ms":37695}}"#
            ),
            vec![AgentEvent::Compacted {
                pre_tokens: Some(22762),
                post_tokens: Some(2326),
            }]
        );
        // The summary rides two user frames — text on an untagged user frame
        // is never conversation, so the transcript gets nothing.
        assert!(
            feed(
                r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"This session is being continued…"}]}}"#
            )
            .is_empty()
        );
        assert!(matches!(
            feed(
                r#"{"type":"result","subtype":"success","result":"","is_error":false,"num_turns":0,"session_id":"s1"}"#
            )
            .as_slice(),
            [AgentEvent::Usage { .. }, AgentEvent::Done { .. }]
        ));
    }

    /// A boundary without metadata (auto-compaction shapes, older CLIs) still
    /// reports the compaction — the counts are simply unknown.
    #[test]
    fn compact_boundary_without_metadata_still_compacts() {
        assert_eq!(
            normalize_one(r#"{"type":"system","subtype":"compact_boundary","session_id":"s1"}"#),
            vec![AgentEvent::Compacted {
                pre_tokens: None,
                post_tokens: None,
            }]
        );
    }

    #[test]
    fn a_failed_compaction_still_ends_the_compacting_status() {
        assert_eq!(
            normalize_one(
                r#"{"type":"system","subtype":"status","status":null,"compact_result":"failed","session_id":"s1"}"#
            ),
            vec![AgentEvent::Compacting { active: false }]
        );
        assert_eq!(
            normalize_one(r#"{"type":"system","subtype":"status","session_id":"s1"}"#),
            vec![AgentEvent::Compacting { active: false }]
        );
    }

    #[test]
    fn stream_deltas_map_to_text_reasoning_and_heartbeats() {
        // Real thinking text streams as a reasoning delta.
        let ev = normalize_one(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}}}"#,
        );
        assert_eq!(ev, vec![AgentEvent::ReasoningDelta { text: "hmm".into() }]);
        // Redacted thinking (estimated_tokens only) yields the empty
        // heartbeat shape the engine filters.
        let ev = normalize_one(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"","estimated_tokens":50}}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentEvent::ReasoningDelta {
                text: String::new()
            }]
        );
        // A tool input being generated (input_json_delta) is a liveness
        // heartbeat, not silence — minutes of a big Write must not read as
        // a stalled run.
        let ev = normalize_one(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"file_"}}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentEvent::ReasoningDelta {
                text: String::new()
            }]
        );
        // Signature deltas stay dropped.
        let ev = normalize_one(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"signature_delta","signature":"abc"}}}"#,
        );
        assert!(ev.is_empty());
    }

    #[test]
    fn subagent_stream_deltas_arrive_tagged() {
        let ev = normalize_one(
            r#"{"type":"stream_event","parent_tool_use_id":"toolu_sub","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"sub text"}}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::TextDelta {
                    text: "sub text".into()
                }),
            }]
        );
        // Subagent input_json heartbeats are dropped — the parent turn is
        // already done under the eager-done policy, nothing to keep alive.
        let ev = normalize_one(
            r#"{"type":"stream_event","parent_tool_use_id":"toolu_sub","event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{"}}}"#,
        );
        assert!(ev.is_empty());
    }

    #[test]
    fn subagent_tool_calls_and_results_arrive_tagged_without_boundary_rotation() {
        let mut norm = Normalizer::new();
        let before = norm.assistant_message_id.clone();
        let frame = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
        )
        .expect("parses");
        let ev = norm.normalize(frame, false);
        assert_eq!(
            ev,
            vec![AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::ToolCall {
                    id: "t1".into(),
                    call: ToolCall::Exec {
                        command: "ls".into()
                    },
                }),
            }]
        );
        // A subagent's assistant frame must NOT rotate the parent's message
        // id (it would split the parent's contiguous text mid-stream).
        assert_eq!(norm.assistant_message_id, before);

        let frame = crate::claude::wire::parse_frame(
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":false}]}}"#,
        )
        .expect("parses");
        let ev = norm.normalize(frame, false);
        assert_eq!(
            ev,
            vec![AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::ToolResult {
                    id: "t1".into(),
                    is_error: false,
                    output: None,
                    diff: None,
                    preview_paths: Vec::new(),
                    image_payloads: Vec::new(),
                    // (A subagent's Bash too: no `Exit code` lead, it exited 0.)
                    exit_code: Some(0),
                }),
            }]
        );
    }

    fn advisor_call(name: &str) -> ToolCall {
        ToolCall::Unknown {
            name: name.into(),
            input: None,
        }
    }

    #[test]
    fn advisor_server_tool_rides_assistant_frames_and_abandoned_calls_settle() {
        // Frames as the 2.1.x wire emits them (live log 2026-09-16): the call
        // is a `server_tool_use` block, the answer an `advisor_tool_result`
        // on a LATER assistant frame, and a call the model re-issued after a
        // pending Bash result landed never gets an answer at all.
        let mut norm = Normalizer::new();
        let first = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"server_tool_use","id":"srvtoolu_1","name":"advisor","input":{}}]}}"#,
        )
        .expect("parses");
        let ev: Vec<AgentEvent> = norm
            .normalize(first, false)
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::ToolCall { .. } | AgentEvent::ToolResult { .. }
                )
            })
            .collect();
        assert_eq!(
            ev,
            vec![AgentEvent::ToolCall {
                id: "srvtoolu_1".into(),
                call: advisor_call("Advisor"),
            }]
        );

        let second = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"server_tool_use","id":"srvtoolu_2","name":"advisor","input":{}}]}}"#,
        )
        .expect("parses");
        let ev: Vec<AgentEvent> = norm
            .normalize(second, false)
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::ToolCall { .. } | AgentEvent::ToolResult { .. }
                )
            })
            .collect();
        assert_eq!(
            ev,
            vec![
                advisor_result("srvtoolu_1".into(), false),
                AgentEvent::ToolCall {
                    id: "srvtoolu_2".into(),
                    call: advisor_call("Advisor"),
                },
            ]
        );

        let answer = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"advisor_tool_result","tool_use_id":"srvtoolu_2","content":{"type":"advisor_redacted_result","encrypted_content":"EuQf"}}]}}"#,
        )
        .expect("parses");
        let ev: Vec<AgentEvent> = norm
            .normalize(answer, false)
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::ToolCall { .. } | AgentEvent::ToolResult { .. }
                )
            })
            .collect();
        assert_eq!(ev, vec![advisor_result("srvtoolu_2".into(), false)]);

        // Answered: nothing left to settle at turn end.
        assert!(norm.settle_pending_advisors().is_empty());
    }

    #[test]
    fn unanswered_advisor_call_settles_at_turn_end_and_stays_tagged_for_subagents() {
        let mut norm = Normalizer::new();
        let call = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"server_tool_use","id":"srvtoolu_9","name":"advisor","input":{}}]}}"#,
        )
        .expect("parses");
        assert_eq!(
            norm.normalize(call, false),
            vec![tag(
                "toolu_sub",
                AgentEvent::ToolCall {
                    id: "srvtoolu_9".into(),
                    call: advisor_call("Advisor"),
                }
            )]
        );
        let result = crate::claude::wire::parse_frame(
            r#"{"type":"result","subtype":"success","session_id":"s1","usage":{"input_tokens":1,"output_tokens":2}}"#,
        )
        .expect("parses");
        let ev = norm.normalize(result, false);
        assert_eq!(
            ev.first(),
            Some(&tag(
                "toolu_sub",
                advisor_result("srvtoolu_9".into(), false)
            ))
        );
        assert!(matches!(ev.last(), Some(AgentEvent::Done { .. })));
    }

    #[test]
    fn result_usage_reports_prompt_cache_traffic_and_tier() {
        let ev = normalize_one(
            r#"{"type":"result","subtype":"success","session_id":"s1","total_cost_usd":0.0145358,"usage":{"input_tokens":18,"cache_creation_input_tokens":3719,"cache_read_input_tokens":49648,"output_tokens":288,"cache_creation":{"ephemeral_1h_input_tokens":3719,"ephemeral_5m_input_tokens":0}}}"#,
        );
        assert!(ev.contains(&AgentEvent::PromptCache {
            read_tokens: 49648,
            write_tokens: 3719,
            ttl_secs: Some(3600),
        }));
        assert!(ev.contains(&AgentEvent::Cost {
            session_id: "s1".into(),
            total_usd: 0.0145358,
        }));
        assert!(matches!(
            &ev[ev.len() - 2..],
            [AgentEvent::Usage { .. }, AgentEvent::Done { .. }]
        ));
        let uncached = normalize_one(
            r#"{"type":"result","subtype":"success","usage":{"input_tokens":5,"output_tokens":2}}"#,
        );
        assert!(
            !uncached
                .iter()
                .any(|e| matches!(e, AgentEvent::PromptCache { .. } | AgentEvent::Cost { .. }))
        );
    }

    #[test]
    fn spawn_prompt_seeds_the_subagent_opening_user_message() {
        // A background spawn never echoes its prompt on the child feed, so
        // the spawn itself seeds the subagent's opening user entry.
        let ev = normalize_one(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_sub","name":"Task","input":{"description":"probe","prompt":"scan the fold path"}}]}}"#,
        );
        assert!(matches!(
            &ev[..],
            [
                AgentEvent::ToolCall { id, .. },
                AgentEvent::Subagent { parent_tool_use_id, event },
                AgentEvent::AssistantMessageCompleted { .. },
            ] if id == "toolu_sub"
                && parent_tool_use_id == "toolu_sub"
                && matches!(event.as_ref(), AgentEvent::UserMessage { text } if text == "scan the fold path")
        ));
        // No prompt → no synthetic opening; ordinary tools never spawn one.
        for frame in [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Task","input":{"description":"probe"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls","prompt":"red herring"}}]}}"#,
        ] {
            let ev = normalize_one(frame);
            assert!(
                !ev.iter().any(|e| matches!(e, AgentEvent::Subagent { .. })),
                "{frame}: {ev:?}"
            );
        }
    }

    /// Live 2.1.278: a FOREGROUND spawn echoes its prompt back as a tagged
    /// user text frame after the seed. Read as a steer it doubled the opening
    /// entry (user report 2026-09-19); the echo is dropped once, and a later
    /// steer — even one repeating the prompt — still arrives.
    #[test]
    fn a_foreground_spawn_echo_of_the_seeded_prompt_is_not_a_steer() {
        let mut norm = Normalizer::new();
        let spawn = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_sub","name":"Agent","input":{"description":"probe","prompt":"scan the fold path","run_in_background":false}}]}}"#,
        )
        .expect("parses");
        let opening = |ev: &[AgentEvent]| {
            ev.iter()
                .filter(|e| matches!(
                    e,
                    AgentEvent::Subagent { parent_tool_use_id, event }
                        if parent_tool_use_id == "toolu_sub"
                            && matches!(event.as_ref(), AgentEvent::UserMessage { text } if text == "scan the fold path")
                ))
                .count()
        };
        assert_eq!(opening(&norm.normalize(spawn, false)), 1);
        let echo = r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"scan the fold path"}]}}"#;
        let ev = norm.normalize(
            crate::claude::wire::parse_frame(echo).expect("parses"),
            false,
        );
        assert!(ev.is_empty(), "echo leaked as a steer: {ev:?}");
        let ev = norm.normalize(
            crate::claude::wire::parse_frame(echo).expect("parses"),
            false,
        );
        assert_eq!(
            opening(&ev),
            1,
            "a repeated steer must still arrive: {ev:?}"
        );
        // A different steer on the same feed is untouched by the seed.
        let steer = r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"Keep going."}]}}"#;
        let ev = norm.normalize(
            crate::claude::wire::parse_frame(steer).expect("parses"),
            false,
        );
        assert!(
            ev.iter().any(|e| matches!(
                e,
                AgentEvent::Subagent { event, .. }
                    if matches!(event.as_ref(), AgentEvent::UserMessage { text } if text == "Keep going.")
            )),
            "{ev:?}"
        );
    }

    /// Killing a subagent puts `done{interrupted}` on the child feed and then
    /// an interruption MARKER as a tagged user frame. Read as a steer, that
    /// marker resurrects the spawn chip the `done` just settled — and nothing
    /// ever settles it again, so the chip spins forever. It is CLI
    /// bookkeeping, filtered like a `<system-reminder>`; a real steer on the
    /// same frame shape still gets through.
    #[test]
    fn the_interruption_marker_is_not_a_steer() {
        for marker in [
            "[Request interrupted by user]",
            "[Request interrupted by user for tool use]",
        ] {
            let frame = format!(
                r#"{{"type":"user","parent_tool_use_id":"toolu_spawn","message":{{"content":[{{"type":"text","text":"{marker}"}}]}}}}"#
            );
            assert!(
                !normalize_one(&frame)
                    .iter()
                    .any(|e| matches!(e, AgentEvent::Subagent { .. })),
                "{marker} leaked as a steer"
            );
        }
        // A genuine steer on the very same frame shape still arrives.
        let real = r#"{"type":"user","parent_tool_use_id":"toolu_spawn","message":{"content":[{"type":"text","text":"Keep going."}]}}"#;
        assert!(
            normalize_one(real).iter().any(|e| matches!(
                e,
                AgentEvent::Subagent { parent_tool_use_id, event }
                    if parent_tool_use_id == "toolu_spawn"
                        && matches!(event.as_ref(), AgentEvent::UserMessage { text } if text == "Keep going.")
            )),
            "a real steer must still reach the subagent"
        );
    }

    /// Only the CLI's own image notes are bookkeeping: a steer that merely
    /// starts with `[Image: ` and ends with `]` still reaches the agent.
    #[test]
    fn only_the_clis_image_notes_are_synthetic() {
        for note in [
            "[Image: source: /tmp/shots/1.png]",
            "[Image: source: /tmp/shots/1.png, original 10x10, displayed at 10x10.]",
            "[Image: original 1884x2066, displayed at 1824x2000. Multiply coordinates by 1.03 to map to original image.]",
            "  [Image: original 10x10, displayed at 10x10]  ",
        ] {
            assert!(super::is_synthetic_user_text(note), "{note}");
        }
        for steer in [
            "[Image: original mockup attached]\nmatch it exactly [urgent]",
            "[Image: original mockup attached]",
            "[Image: original 10x10 please]",
            "[Image: source: ]",
            "[Image: source: a] and also [b]",
            "[Image: sourced elsewhere]",
            "[Image: original 10x10, displayed at big]",
        ] {
            assert!(!super::is_synthetic_user_text(steer), "{steer}");
        }
    }

    /// A tool that returns an image puts the pixels on the result. The
    /// following note about the displayed size is bookkeeping, not a steer,
    /// on the main feed and on a subagent feed.
    #[test]
    fn image_tool_results_keep_bytes_and_the_scale_note_is_not_a_steer() {
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let scale = "[Image: original 1884x2066, displayed at 1824x2000. Multiply coordinates by 1.03 to map to original image.]";
        let source = "[Image: source: /tmp/shots/1.png]";
        let combined = "[Image: source: /tmp/shots/1.png, original 10x10, displayed at 10x10.]";

        let mut norm = Normalizer::new();
        let read = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_read","name":"Read","input":{"file_path":"/tmp/shots/1.png"}}]}}"#,
        )
        .expect("parses");
        norm.normalize(read, false);
        let result = crate::claude::wire::parse_frame(&format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"toolu_read","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{PNG}"}}}}]}}]}}}}"#,
            PNG = PNG
        ))
        .expect("parses");
        let ev = norm.normalize(result, false);
        let AgentEvent::ToolResult {
            id,
            image_payloads,
            preview_paths,
            ..
        } = &ev[0]
        else {
            panic!("expected a tool result, got {ev:?}");
        };
        assert_eq!(id, "toolu_read");
        assert!(preview_paths.is_empty());
        assert_eq!(image_payloads.len(), 1);
        assert_eq!(image_payloads[0].name, "1.png");
        assert_eq!(image_payloads[0].data_base64, PNG);
        let journaled = serde_json::to_string(&ev[0]).unwrap();
        assert!(
            !journaled.contains(PNG),
            "image bytes must not be serialized"
        );
        assert!(!journaled.contains("imagePayloads"));

        // The same bytes on a subagent feed stay on the tool result.
        let mut norm = Normalizer::new();
        let read = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"tool_use","id":"toolu_child","name":"Read","input":{"file_path":"/tmp/shots/00.png"}}]}}"#,
        )
        .expect("parses");
        norm.normalize(read, false);
        let result = crate::claude::wire::parse_frame(&format!(
            r#"{{"type":"user","parent_tool_use_id":"toolu_sub","message":{{"content":[{{"type":"tool_result","tool_use_id":"toolu_child","content":[{{"type":"image","source":{{"type":"base64","data":"{PNG}"}}}}]}}]}}}}"#,
            PNG = PNG
        ))
        .expect("parses");
        let ev = norm.normalize(result, false);
        assert!(matches!(
            &ev[..],
            [AgentEvent::Subagent { parent_tool_use_id, event }]
                if parent_tool_use_id == "toolu_sub"
                    && matches!(event.as_ref(), AgentEvent::ToolResult { image_payloads, .. } if image_payloads.len() == 1 && image_payloads[0].name == "00.png")
        ));

        for note in [scale, source, combined] {
            let frame = format!(
                r#"{{"type":"user","parent_tool_use_id":"toolu_sub","message":{{"content":[{{"type":"text","text":{text}}}]}}}}"#,
                text = serde_json::to_string(note).unwrap()
            );
            assert!(
                !normalize_one(&frame)
                    .iter()
                    .any(|event| matches!(event, AgentEvent::Subagent { .. })),
                "{note} leaked as a steer"
            );
            let meta = format!(
                r#"{{"type":"user","isMeta":true,"parent_tool_use_id":"toolu_sub","message":{{"content":{text}}}}}"#,
                text = serde_json::to_string(note).unwrap()
            );
            assert!(
                normalize_one(&meta).is_empty(),
                "string meta note leaked: {note}"
            );
        }
        // A meta frame cannot resurrect a settled chip, even with ordinary wording.
        let meta_steer = r#"{"type":"user","isMeta":true,"parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"Keep going."}]}}"#;
        assert!(normalize_one(meta_steer).is_empty());
        // A real steer on the same frame shape still arrives.
        let real = r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"Keep going."}]}}"#;
        assert!(normalize_one(real).iter().any(|event| matches!(
            event,
            AgentEvent::Subagent { event: inner, .. }
                if matches!(inner.as_ref(), AgentEvent::UserMessage { text } if text == "Keep going.")
        )));

        // Fallback when the content block has no image and the frame has one result.
        let fallback = crate::claude::wire::parse_frame(&format!(
            r#"{{"type":"user","toolUseResult":{{"type":"image","file":{{"base64":"{PNG}","type":"image/png"}}}},"message":{{"content":[{{"type":"tool_result","tool_use_id":"toolu_fb","content":"ok"}}]}}}}"#,
            PNG = PNG
        ))
        .expect("parses");
        let ev = Normalizer::new().normalize(fallback, false);
        assert!(matches!(
            &ev[..],
            [AgentEvent::ToolResult { image_payloads, .. }] if image_payloads.len() == 1 && image_payloads[0].name == "image.png"
        ));
        // A result that already has the image does not take the fallback as a second copy.
        let both = crate::claude::wire::parse_frame(&format!(
            r#"{{"type":"user","toolUseResult":{{"type":"image","file":{{"base64":"{PNG}"}}}},"message":{{"content":[{{"type":"tool_result","tool_use_id":"toolu_both","content":[{{"type":"image","source":{{"type":"base64","data":"{PNG}"}}}}]}}]}}}}"#,
            PNG = PNG
        ))
        .expect("parses");
        let ev = Normalizer::new().normalize(both, false);
        assert!(matches!(
            &ev[..],
            [AgentEvent::ToolResult { image_payloads, .. }] if image_payloads.len() == 1
        ));

        // Not an image, or too large to be one: no payload.
        let junk = crate::claude::wire::parse_frame(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_junk","content":[{"type":"image","source":{"type":"base64","data":"!!!!"}}]}]}}"#,
        )
        .expect("parses");
        let ev = Normalizer::new().normalize(junk, false);
        assert!(matches!(
            &ev[..],
            [AgentEvent::ToolResult { image_payloads, .. }] if image_payloads.is_empty()
        ));
        let mut huge = "A".repeat(zeron_proto::IMAGE_MAX_BYTES.div_ceil(3) * 4 + 1);
        assert!(compact_base64(&huge).is_none());
        huge.clear();
        assert_eq!(compact_base64("aGVs\nbG8=").as_deref(), Some("aGVsbG8="));
    }

    #[test]
    fn a_loaded_skill_names_its_file_on_the_call_and_is_no_prompt_anchor() {
        let mut norm = Normalizer::new();
        let mut feed = |line: &str| {
            let frame = crate::claude::wire::parse_frame(line).expect("parses");
            norm.normalize(frame, false)
        };
        // Shapes captured from the CLI's stream-json, 2026-10-18.
        feed(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_s","name":"Skill","input":{"skill":"maestro-coach","args":"test"}}]}}"#,
        );
        feed(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_s","content":"Launching skill: maestro-coach"}]}}"#,
        );
        let loaded = feed(
            r#"{"type":"user","uuid":"u-skill","isSynthetic":true,"message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /h/.claude/skills/maestro-coach\n\n# maestro-coach"}]}}"#,
        );
        let call = loaded.iter().find_map(|e| match e {
            AgentEvent::ToolCall { id, call } if id == "toolu_s" => Some(call),
            _ => None,
        });
        assert_eq!(
            call.and_then(ToolCall::skill_path),
            Some("/h/.claude/skills/maestro-coach/SKILL.md")
        );
        assert!(
            !loaded
                .iter()
                .any(|e| matches!(e, AgentEvent::Anchor { .. })),
            "the skill body must not take over the prompt's checkpoint"
        );
    }

    #[test]
    fn background_tasks_changed_replaces_the_live_set_and_never_tags_a_subagent() {
        let mut norm = Normalizer::new();
        let mut feed = |line: &str| {
            let frame = crate::claude::wire::parse_frame(line).expect("parses");
            norm.normalize(frame, false)
        };
        // Captured from CLI 2.1.281 running `sleep 4 && echo hi` in the background,
        // beside a background agent; the shell is the driver's to list.
        let started = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b7wb5vp5o","task_type":"local_bash","description":"Sleep for 4 seconds then echo hi"},{"task_id":"a1","task_type":"local_agent","description":"scout"}],"uuid":"u1","session_id":"s1"}"#,
        );
        let [AgentEvent::BackgroundTasks { tasks }] = started.as_slice() else {
            panic!("{started:?}");
        };
        assert_eq!(
            tasks
                .iter()
                .map(|t| (t.id.as_str(), t.kind, t.command.as_str()))
                .collect::<Vec<_>>(),
            [("a1", zeron_proto::BackgroundTaskKind::Agent, "scout")]
        );
        let shell_started = feed(
            r#"{"type":"system","subtype":"task_started","task_id":"b7wb5vp5o","tool_use_id":"toolu_bash","description":"Sleep for 4 seconds then echo hi","is_backgrounded":true,"task_type":"local_bash","uuid":"u2","session_id":"s1"}"#,
        );
        assert!(shell_started.is_empty(), "{shell_started:?}");
        let ended = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[],"uuid":"u3","session_id":"s1"}"#,
        );
        assert_eq!(ended, [AgentEvent::BackgroundTasks { tasks: vec![] }]);
        let settled = feed(
            r#"{"type":"system","subtype":"task_notification","task_id":"b7wb5vp5o","tool_use_id":"toolu_bash","status":"completed","summary":"done","uuid":"u4","session_id":"s1"}"#,
        );
        assert!(settled.is_empty(), "{settled:?}");
    }

    #[test]
    fn a_nested_spawn_never_joins_the_background_set() {
        let mut norm = Normalizer::new();
        let mut feed = |line: &str| {
            let frame = crate::claude::wire::parse_frame(line).expect("parses");
            norm.normalize(frame, false)
        };
        let listed = |events: &[AgentEvent]| -> Vec<Vec<String>> {
            events
                .iter()
                .filter_map(|e| match e {
                    AgentEvent::BackgroundTasks { tasks } => {
                        Some(tasks.iter().map(|t| t.id.clone()).collect())
                    }
                    _ => None,
                })
                .collect()
        };
        // Order captured from CLI 2.1.288: a background agent spawning two background agents.
        let top = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"addc","task_type":"local_agent","description":"Nested agent probe"}],"session_id":"s1"}"#,
        );
        assert_eq!(listed(&top), [vec!["addc".to_string()]]);
        feed(
            r#"{"type":"system","subtype":"task_started","task_id":"addc","tool_use_id":"toolu_top","description":"Nested agent probe","subagent_type":"general-purpose","spawn_depth":1,"task_type":"local_agent","session_id":"s1"}"#,
        );
        let both = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"addc","task_type":"local_agent","description":"Nested agent probe"},{"task_id":"afe3","task_type":"local_agent","description":"Sleep then pong A"}],"session_id":"s1"}"#,
        );
        assert_eq!(
            listed(&both),
            [vec!["addc".to_string(), "afe3".to_string()]]
        );
        let pruned = feed(
            r#"{"type":"system","subtype":"task_started","task_id":"afe3","tool_use_id":"toolu_a","description":"Sleep then pong A","subagent_type":"general-purpose","spawn_depth":2,"task_type":"local_agent","session_id":"s1"}"#,
        );
        assert_eq!(listed(&pruned), [vec!["addc".to_string()]]);
        let relisted = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"addc","task_type":"local_agent","description":"Nested agent probe"},{"task_id":"afe3","task_type":"local_agent","description":"Sleep then pong A"},{"task_id":"ac82","task_type":"local_agent","description":"Sleep then pong B"}],"session_id":"s1"}"#,
        );
        assert_eq!(
            listed(&relisted),
            [vec!["addc".to_string(), "ac82".to_string()]]
        );
        let pruned = feed(
            r#"{"type":"system","subtype":"task_started","task_id":"ac82","tool_use_id":"toolu_b","description":"Sleep then pong B","subagent_type":"general-purpose","spawn_depth":2,"task_type":"local_agent","session_id":"s1"}"#,
        );
        assert_eq!(listed(&pruned), [vec!["addc".to_string()]]);
        let parent_done = feed(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"afe3","task_type":"local_agent","description":"Sleep then pong A"},{"task_id":"ac82","task_type":"local_agent","description":"Sleep then pong B"}],"session_id":"s1"}"#,
        );
        assert_eq!(listed(&parent_done), [Vec::<String>::new()]);
    }

    #[test]
    fn stop_addresses_an_agent_by_its_task_id_and_a_shell_by_its_own() {
        let mut norm = Normalizer::new();
        let frame = crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_spawn","subagent_type":"general-purpose"}"#,
        )
        .expect("parses");
        norm.normalize(frame, false);
        assert_eq!(
            norm.agent_task_for_spawn("toolu_spawn").as_deref(),
            Some("a1")
        );
        assert_eq!(norm.agent_task_for_spawn("b7wb5vp5o"), None);
        let line: serde_json::Value = serde_json::from_str(
            &crate::claude::wire::stop_task_request_line("zeron-stop-1", "a1"),
        )
        .unwrap();
        assert_eq!(line["type"], "control_request");
        assert_eq!(line["request"]["subtype"], "stop_task");
        assert_eq!(line["request"]["task_id"], "a1");
    }

    #[test]
    fn a_resumed_agent_settles_its_original_spawn() {
        let mut norm = Normalizer::new();
        let mut feed = |line: &str| {
            let frame = crate::claude::wire::parse_frame(line).expect("parses");
            norm.normalize(frame, false)
        };
        let settled_on = |events: &[AgentEvent]| -> Vec<String> {
            events
                .iter()
                .filter_map(|e| match e {
                    AgentEvent::Subagent {
                        parent_tool_use_id,
                        event,
                    } if matches!(event.as_ref(), AgentEvent::Done { .. }) => {
                        Some(parent_tool_use_id.clone())
                    }
                    _ => None,
                })
                .collect()
        };
        feed(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_spawn","name":"Agent","input":{"prompt":"p","run_in_background":true}}]}}"#,
        );
        feed(
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_spawn","subagent_type":"general-purpose"}"#,
        );
        let first = feed(
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_spawn","status":"completed"}"#,
        );
        assert_eq!(settled_on(&first), ["toolu_spawn"]);

        // SendMessage wakes the settled agent: the CLI opens a second task
        // for the same agent id keyed on the SendMessage call (live 2.1.281).
        feed(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"a1","message":"one more thing"}}]}}"#,
        );
        feed(
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_send","subagent_type":"general-purpose"}"#,
        );
        let work = feed(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_send","message":{"content":[{"type":"tool_use","id":"t9","name":"Bash","input":{"command":"ls"}}]}}"#,
        );
        assert!(
            work.iter().all(|e| matches!(
                e,
                AgentEvent::Subagent { parent_tool_use_id, .. } if parent_tool_use_id == "toolu_spawn"
            )),
            "{work:?}"
        );
        let second = feed(
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_send","status":"completed"}"#,
        );
        assert_eq!(settled_on(&second), ["toolu_spawn"]);
    }

    #[test]
    fn a_settled_agent_resumed_by_name_is_steered_once() {
        let steers = |events: &[AgentEvent]| -> Vec<(String, String)> {
            events
                .iter()
                .filter_map(|e| match e {
                    AgentEvent::Subagent {
                        parent_tool_use_id,
                        event,
                    } => match event.as_ref() {
                        AgentEvent::UserMessage { text } => {
                            Some((parent_tool_use_id.clone(), text.clone()))
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        let spawn_named = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_spawn","name":"Agent","input":{"name":"u13","run_in_background":true}}]}}"#;
        let spawn_unnamed = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_spawn","name":"Agent","input":{"run_in_background":true}}]}}"#;
        let resume = |spawn: &str, to: &str| -> Vec<AgentEvent> {
            let mut norm = Normalizer::new();
            let mut feed = |line: &str| {
                let frame = crate::claude::wire::parse_frame(line).expect("parses");
                norm.normalize(frame, false)
            };
            feed(spawn);
            feed(
                r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_spawn","subagent_type":"general-purpose"}"#,
            );
            feed(
                r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_spawn","status":"completed"}"#,
            );
            let mut out = feed(&format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{{"to":"{to}","message":"fix the findings"}}}}]}}}}"#
            ));
            out.extend(feed(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_send","content":"sent"}]}}"#));
            out.extend(feed(r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_send","subagent_type":"general-purpose"}"#));
            out
        };
        let want = vec![("toolu_spawn".to_owned(), "fix the findings".to_owned())];
        assert_eq!(steers(&resume(spawn_named, "a1")), want, "by agent id");
        assert_eq!(
            steers(&resume(spawn_named, "u13")),
            want,
            "by the spawn's name"
        );
        assert_eq!(
            steers(&resume(spawn_unnamed, "u13")),
            want,
            "by a name the spawn never gave"
        );
    }

    #[test]
    fn a_relayed_message_reaches_its_agent_in_the_recorded_lead_turn() {
        let frames: Vec<&str> = include_str!("testdata/relay-lead-2.1.337.jsonl")
            .lines()
            .collect();
        let spawn = "toolu_01G862S3VerSTtZRYSzptpeM";
        let steers = |norm: &mut Normalizer, raw: &str| -> Vec<String> {
            feed_one(norm, raw)
                .into_iter()
                .filter_map(|e| match e {
                    AgentEvent::Subagent {
                        parent_tool_use_id,
                        event,
                    } if parent_tool_use_id == spawn => match *event {
                        AgentEvent::UserMessage { text } => Some(text),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        let spawned = || {
            let mut norm = Normalizer::new();
            for raw in &frames[..4] {
                feed_one(&mut norm, raw);
            }
            norm
        };
        let mut norm = spawned();
        assert_eq!(
            norm.agent_ids().get(spawn).map(String::as_str),
            Some("aead437ae46a833c1")
        );
        let said = "Change of plan: reply with the word BETA instead of ALPHA.";
        let sent: Vec<String> = frames[4..]
            .iter()
            .flat_map(|raw| steers(&mut norm, raw))
            .collect();
        assert_eq!(sent, [said]);
        let reworded = frames[5].replace(
            &format!("\"message\":\"{said}\""),
            "\"message\":\"Reply BETA, not ALPHA.\"",
        );
        assert_ne!(reworded, frames[5]);
        assert_eq!(
            steers(&mut spawned(), &reworded),
            ["Reply BETA, not ALPHA."]
        );
        let mut norm = spawned();
        let missed: Vec<String> = [frames[4], frames[7]]
            .iter()
            .flat_map(|raw| steers(&mut norm, raw))
            .collect();
        assert!(missed.is_empty(), "{missed:?}");
    }

    #[test]
    fn send_message_steers_rekey_onto_the_spawn_feed() {
        // Live 2.1.228: the steer NEVER echoes on the child feed; the only
        // wire evidence is the parent's SendMessage call addressed to the
        // agent id that task_started paired with the spawn tool id.
        let mut norm = Normalizer::new();
        let started = crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_started","task_id":"a20b2336","tool_use_id":"toolu_spawn","subagent_type":"general-purpose","prompt":"p","description":"d"}"#,
        )
        .expect("parses");
        assert!(norm.normalize(started, false).is_empty());
        let send = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"a20b2336","message":"Also read the rebuild.","summary":"s"}}]}}"#,
        )
        .expect("parses");
        let ev = norm.normalize(send, false);
        assert!(
            ev.iter().any(|e| matches!(
                e,
                AgentEvent::Subagent { parent_tool_use_id, event }
                    if parent_tool_use_id == "toolu_spawn"
                        && matches!(event.as_ref(), AgentEvent::UserMessage { text } if text == "Also read the rebuild.")
            )),
            "{ev:?}"
        );
        // Unknown recipient (no task_started seen) or a subagent-owned shell
        // task's task_started: no steer synthesized.
        let mut norm = Normalizer::new();
        let shell_task = crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_started","task_id":"bg1","tool_use_id":"toolu_bash","task_type":"local_bash"}"#,
        )
        .expect("parses");
        assert!(norm.normalize(shell_task, false).is_empty());
        let send = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"SendMessage","input":{"to":"bg1","message":"x"}}]}}"#,
        )
        .expect("parses");
        assert!(
            !norm
                .normalize(send, false)
                .iter()
                .any(|e| matches!(e, AgentEvent::Subagent { .. }))
        );
    }

    #[test]
    fn tagged_user_text_becomes_a_subagent_steer() {
        // A tagged user frame's TEXT block is the parent steering its
        // subagent — forwarded as a tagged UserMessage so the subagent doc
        // grows a user entry.
        let ev = normalize_one(
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"Also check the rebuild path."}]}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::UserMessage {
                    text: "Also check the rebuild path.".into(),
                }),
            }]
        );
        // Synthetic harness injections are not conversation, and blank text
        // is noise; an UNTAGGED user text frame is not a steer at all (the
        // parent chat's user messages come from doc commands).
        for frame in [
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"<system-reminder>tick</system-reminder>"}]}}"#,
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"text","text":"   "}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"typed into the parent"}]}}"#,
        ] {
            assert_eq!(normalize_one(frame), Vec::new(), "frame: {frame}");
        }
        // Mixed frames keep both: the tool result AND the steer text.
        let ev = normalize_one(
            r#"{"type":"user","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":false},{"type":"text","text":"Keep going."}]}}"#,
        );
        assert!(matches!(
            &ev[..],
            [
                AgentEvent::Subagent { event: first, .. },
                AgentEvent::Subagent { event: second, .. },
            ] if matches!(first.as_ref(), AgentEvent::ToolResult { .. })
                && matches!(second.as_ref(), AgentEvent::UserMessage { text } if text == "Keep going.")
        ));
    }

    #[test]
    fn task_notification_settles_the_subagent_with_a_tagged_done() {
        // The wire's ONLY terminal signal for a background subagent
        // (live-verified 2.1.228): an untagged system frame carrying the
        // spawning tool's id. Shape from the captured fixture. The spawn's
        // own tool_use frame always precedes it — that's what marks the id
        // as an AGENT task (shell tasks share the subtype).
        let spawn = |norm: &mut Normalizer| {
            let frame = crate::claude::wire::parse_frame(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"probe"}}]}}"#,
            )
            .expect("parses");
            norm.normalize(frame, false);
        };
        let notify = |norm: &mut Normalizer, raw: &str| {
            let frame = crate::claude::wire::parse_frame(raw).expect("parses");
            norm.normalize(frame, false)
        };
        let mut norm = Normalizer::new();
        spawn(&mut norm);
        let ev = notify(
            &mut norm,
            r#"{"type":"system","subtype":"task_notification","task_id":"t1","tool_use_id":"toolu_agent","status":"completed","summary":"DONE."}"#,
        );
        assert!(matches!(
            &ev[..],
            [AgentEvent::Subagent { parent_tool_use_id, event }]
                if parent_tool_use_id == "toolu_agent"
                    && matches!(event.as_ref(), AgentEvent::Done { status: DoneStatus::Completed, .. })
        ));
        let mut norm = Normalizer::new();
        spawn(&mut norm);
        let ev = notify(
            &mut norm,
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_agent","status":"failed"}"#,
        );
        assert!(matches!(
            &ev[..],
            [AgentEvent::Subagent { event, .. }]
                if matches!(event.as_ref(), AgentEvent::Done { status: DoneStatus::Errored, .. })
        ));
        // Non-terminal or id-less notifications close nothing.
        let mut norm = Normalizer::new();
        spawn(&mut norm);
        assert!(notify(
            &mut norm,
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_agent","status":"running"}"#,
        )
        .is_empty());
        assert!(
            normalize_one(
                r#"{"type":"system","subtype":"task_notification","status":"completed"}"#,
            )
            .is_empty()
        );
    }

    #[test]
    fn task_progress_and_notification_report_the_subagent_token_total() {
        let mut norm = Normalizer::new();
        for raw in [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_01M7i3dSGYTXzwUwKSAcFyDa","name":"Agent","input":{"description":"Run pwd and ls commands"}}]}}"#,
            r#"{"type":"system","subtype":"task_started","task_id":"aaf98d7c2bcbdc1b6","tool_use_id":"toolu_01M7i3dSGYTXzwUwKSAcFyDa","description":"Run pwd and ls commands","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":1,"task_type":"local_agent"}"#,
        ] {
            norm.normalize(
                crate::claude::wire::parse_frame(raw).expect("parses"),
                false,
            );
        }
        let usage = |ev: &AgentEvent| match ev {
            AgentEvent::Subagent {
                parent_tool_use_id,
                event,
            } if parent_tool_use_id == "toolu_01M7i3dSGYTXzwUwKSAcFyDa" => match event.as_ref() {
                AgentEvent::ContextUsage {
                    tokens,
                    window: None,
                } => *tokens,
                _ => None,
            },
            _ => None,
        };
        let progress = norm.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"system","subtype":"task_progress","task_id":"aaf98d7c2bcbdc1b6","tool_use_id":"toolu_01M7i3dSGYTXzwUwKSAcFyDa","description":"Running Print current working directory","subagent_type":"general-purpose","usage":{"total_tokens":26429,"tool_uses":1,"duration_ms":2172},"last_tool_name":"Bash"}"#,
            )
            .expect("parses"),
            false,
        );
        assert_eq!(progress.len(), 1);
        assert_eq!(usage(&progress[0]), Some(26429));
        let settled = norm.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"system","subtype":"task_notification","task_id":"aaf98d7c2bcbdc1b6","tool_use_id":"toolu_01M7i3dSGYTXzwUwKSAcFyDa","status":"completed","summary":"done","usage":{"total_tokens":29216,"tool_uses":2,"duration_ms":5034}}"#,
            )
            .expect("parses"),
            false,
        );
        assert_eq!(settled.len(), 2);
        assert_eq!(usage(&settled[0]), Some(29216));
        assert!(matches!(
            &settled[1],
            AgentEvent::Subagent { event, .. }
                if matches!(event.as_ref(), AgentEvent::Done { status: DoneStatus::Completed, .. })
        ));
        let shell = norm.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"system","subtype":"task_progress","tool_use_id":"toolu_bash","usage":{"total_tokens":5}}"#,
            )
            .expect("parses"),
            false,
        );
        assert!(shell.is_empty());
    }

    #[test]
    fn resumed_task_notifications_settle_the_original_spawn() {
        for notification in [
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_send","status":"completed"}"#,
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","status":"stopped"}"#,
        ] {
            let mut norm = Normalizer::new();
            for raw in [
                r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_spawn","subagent_type":"general-purpose"}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"a1","message":"Keep going."}}]}}"#,
                r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_send","subagent_type":"general-purpose"}"#,
            ] {
                norm.normalize(crate::claude::wire::parse_frame(raw).unwrap(), false);
            }
            let events = norm.normalize(
                crate::claude::wire::parse_frame(notification).unwrap(),
                false,
            );
            let expected = if notification.contains("completed") {
                DoneStatus::Completed
            } else {
                DoneStatus::Interrupted
            };
            assert_eq!(
                events,
                vec![tag(
                    "toolu_spawn",
                    AgentEvent::Done {
                        status: expected,
                        result: None,
                        error: None,
                        session_id: None,
                    }
                )]
            );
            // The next steer must still use the original transcript too.
            let events = norm.normalize(crate::claude::wire::parse_frame(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_send2","name":"SendMessage","input":{"to":"a1","message":"One more check."}}]}}"#,
            ).unwrap(), false);
            assert!(
                events.iter().any(|e| matches!(e,
                    AgentEvent::Subagent { parent_tool_use_id, event }
                        if parent_tool_use_id == "toolu_spawn"
                            && matches!(event.as_ref(), AgentEvent::UserMessage { .. })
                )),
                "{events:?}"
            );
        }
    }

    #[test]
    fn resumed_child_frames_use_the_original_transcript() {
        let mut norm = Normalizer::new();
        for raw in [
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_spawn","subagent_type":"general-purpose"}"#,
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_send","subagent_type":"general-purpose"}"#,
        ] {
            norm.normalize(crate::claude::wire::parse_frame(raw).unwrap(), false);
        }
        for raw in [
            r#"{"type":"stream_event","parent_tool_use_id":"toolu_send","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"working"}}}"#,
            r#"{"type":"assistant","parent_tool_use_id":"toolu_send","message":{"content":[{"type":"text","text":"finished"}]}}"#,
            r#"{"type":"user","parent_tool_use_id":"toolu_send","message":{"content":[{"type":"tool_result","tool_use_id":"child-tool"}]}}"#,
        ] {
            let events = norm.normalize(crate::claude::wire::parse_frame(raw).unwrap(), false);
            assert!(!events.is_empty());
            assert!(events.iter().all(|e| matches!(e,
                AgentEvent::Subagent { parent_tool_use_id, .. } if parent_tool_use_id == "toolu_spawn"
            )), "{events:?}");
        }
    }

    #[test]
    fn compact_summary_is_the_one_written_at_this_boundary() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects/encoded-project");
        std::fs::create_dir_all(&project).unwrap();
        let summary = |text: &str| {
            json!({"type":"user","isCompactSummary":true,"message":{"role":"user","content":format!(
                "This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\n<tools-used-before-summary>Bash</tools-used-before-summary>\n{text}\n\nIf you need specific details from before compaction, read the full transcript at: /x.jsonl"
            )}})
            .to_string()
        };
        let boundary = |pre: u64| {
            json!({"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":pre}}).to_string()
        };
        let old = [
            boundary(100),
            summary("Older summary."),
            r#"{"type":"assistant"}"#.to_string(),
        ];
        let file = project.join("s-1.jsonl");
        std::fs::write(&file, old.join("\n") + "\n").unwrap();
        assert_eq!(
            compact_summary(root.path(), "s-1", 100).as_deref(),
            Some("Older summary.")
        );
        assert_eq!(
            compact_summary(root.path(), "s-1", 250),
            None,
            "the new summary is not on disk yet"
        );
        let new = [boundary(250), summary("Summary:\n1. Newer.")];
        std::fs::write(&file, old.join("\n") + "\n" + &new.join("\n") + "\n").unwrap();
        assert_eq!(
            compact_summary(root.path(), "s-1", 250).as_deref(),
            Some("Summary:\n1. Newer.")
        );
        assert_eq!(compact_summary(root.path(), "../s-1", 250), None);
    }

    #[tokio::test]
    async fn resumed_session_restores_task_ids_from_the_native_transcript() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects/encoded-project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("session-1.jsonl"), concat!(
            "not json\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_spawn","name":"Agent","input":{"description":"scout"}}]}}"#,
            "\n",
            r#"{"type":"user","toolUseResult":{"agentId":"a1","status":"async_launched"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_spawn"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_send","name":"SendMessage","input":{"to":"a1","message":"continue"}}]}}"#,
            "\n",
            r#"{"type":"user","toolUseResult":{"agentId":"a1"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_send"}]}}"#,
            "\n",
            // A subagent's own nested spawn is not a chip on this chat.
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"tool_use","id":"toolu_nested","name":"Agent","input":{"description":"deeper"}}]}}"#,
            "\n",
            r#"{"type":"user","isSidechain":true,"toolUseResult":{"agentId":"a2"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_nested"}]}}"#,
            "\n{torn tail"
        )).unwrap();
        let (mut norm, transcript) = Normalizer::for_resume(root.path(), "session-1").await;
        assert_eq!(transcript, Transcript::Conversation);
        assert!(!norm.agent_spawn_tools.contains("toolu_nested"));
        assert!(!norm.agent_tasks.contains_key("a2"));
        // The revived process has no original spawn frame on its wire.
        norm.normalize(crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_send","subagent_type":"general-purpose"}"#,
        ).unwrap(), false);
        let events = norm.normalize(crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_send","status":"completed"}"#,
        ).unwrap(), false);
        assert_eq!(
            events,
            vec![tag(
                "toolu_spawn",
                AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: None,
                }
            )]
        );
        assert!(!norm.saw_init, "history must not consume the live init");
        // Another config root may hold it: only the CLI can tell.
        let (missing, transcript) = Normalizer::for_resume(root.path(), "missing").await;
        assert!(missing.agent_tasks.is_empty());
        assert_eq!(transcript, Transcript::Unknown);
    }

    #[tokio::test]
    async fn a_transcript_without_conversation_cannot_be_resumed() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects/encoded-project");
        std::fs::create_dir_all(&project).unwrap();
        // What a run that died before its first reply leaves behind.
        std::fs::write(
            project.join("bare.jsonl"),
            concat!(
                r#"{"type":"queue-operation","operation":"enqueue","content":"{\"type\":\"user\"}"}"#,
                "\n",
                r#"{"type":"last-prompt","lastPrompt":"hi"}"#,
                "\n",
            ),
        )
        .unwrap();
        assert_eq!(
            Normalizer::for_resume(root.path(), "bare").await.1,
            Transcript::Empty
        );
        // A line that might have been conversation, cut short or not text:
        // the CLI decides.
        for (name, body) in [
            (
                "torn",
                &b"{\"type\":\"last-prompt\"}\n{\"type\":\"user\",\"mess"[..],
            ),
            ("garbled", &b"{\"type\":\"last-prompt\"}\n\xff\xfe\n"[..]),
        ] {
            std::fs::write(project.join(format!("{name}.jsonl")), body).unwrap();
            assert_eq!(
                Normalizer::for_resume(root.path(), name).await.1,
                Transcript::Unknown,
                "{name}"
            );
        }
        // No history at all: nothing can be said either way.
        let nowhere = tempfile::tempdir().unwrap();
        assert_eq!(
            Normalizer::for_resume(nowhere.path(), "bare").await.1,
            Transcript::Unknown
        );
    }

    #[test]
    fn a_forked_skill_becomes_a_spawn_when_its_task_starts() {
        // Shapes from a live 2.1.310 capture. A `context: fork` skill runs as
        // a subagent under its Skill call's id, and its `task_started` comes
        // before any of that traffic. An inline skill starts no task and
        // stays an ordinary tool.
        let feed = |norm: &mut Normalizer, raw: &str| {
            norm.normalize(
                crate::claude::wire::parse_frame(raw).expect("parses"),
                false,
            )
        };
        let skill_call = |id: &str, skill: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Skill","input":{{"skill":"{skill}"}}}}]}}}}"#
            )
        };
        let task_started = |task: &str, tool: &str| {
            format!(
                r#"{{"type":"system","subtype":"task_started","task_id":"{task}","tool_use_id":"{tool}","subagent_type":"general-purpose","task_type":"local_agent","is_backgrounded":false}}"#
            )
        };
        let skill_text = r#"{"type":"user","parent_tool_use_id":"toolu_skill","message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /p/.claude/skills/fanout"}]}}"#;
        let mut norm = Normalizer::new();
        let events = feed(&mut norm, &skill_call("toolu_skill", "fanout"));
        assert!(
            matches!(&events[0], AgentEvent::ToolCall { id, call } if id == "toolu_skill" && !call.is_subagent_spawn()),
            "{events:?}"
        );
        // Its task start turns the chip into a spawn, ahead of its traffic.
        assert_eq!(
            feed(&mut norm, &task_started("a1", "toolu_skill")),
            [AgentEvent::ToolCall {
                id: "toolu_skill".into(),
                call: ToolCall::Unknown {
                    name: "Agent: /fanout".into(),
                    input: Some(json!({"skill": "fanout"})),
                },
            }]
        );
        let events = feed(&mut norm, skill_text);
        assert!(
            matches!(&events[..], [AgentEvent::Subagent { parent_tool_use_id, event }]
                if parent_tool_use_id == "toolu_skill"
                    && matches!(event.as_ref(), AgentEvent::UserMessage { .. })),
            "its traffic passes as is: {events:?}"
        );
        let events = feed(
            &mut norm,
            r#"{"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"toolu_skill","status":"completed"}"#,
        );
        assert!(
            matches!(&events[..], [AgentEvent::Subagent { parent_tool_use_id, event }]
                if parent_tool_use_id == "toolu_skill"
                    && matches!(event.as_ref(), AgentEvent::Done { status: DoneStatus::Completed, .. })),
            "it settles like any spawn: {events:?}"
        );
        // An agent the skill spawns starts a task and sends traffic too, but
        // its call is on the skill's own feed: nothing here is re-decoded.
        assert!(feed(&mut norm, &task_started("a2", "toolu_nested")).is_empty());
        assert!(matches!(
            &feed(
                &mut norm,
                r#"{"type":"assistant","parent_tool_use_id":"toolu_nested","message":{"content":[{"type":"text","text":"alpha"}]}}"#,
            )[..],
            [AgentEvent::Subagent { parent_tool_use_id, .. }] if parent_tool_use_id == "toolu_nested"
        ));
        // An inline skill's result comes back untagged, with no task start:
        // it stays a tool, and nothing waits on it any more.
        feed(&mut norm, &skill_call("toolu_inline", "lint"));
        feed(
            &mut norm,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_inline","content":"Launching skill: lint"}]}}"#,
        );
        assert!(norm.skill_calls.is_empty(), "{:?}", norm.skill_calls);
        // So a late task start for it re-decodes nothing.
        assert!(feed(&mut norm, &task_started("a3", "toolu_inline")).is_empty());
    }

    // `/fanout` typed as the prompt, in the shapes of a live 2.1.310 capture
    // (`live-2.1.310-typed-forked-command.jsonl`): a task start with no tool
    // id, its notification, then its held transcript, replayed under
    // `forked-command-fanout`.
    const TYPED_STARTED: &str = r#"{"type":"system","subtype":"task_started","task_id":"t1","description":"/fanout","subagent_type":"general-purpose","task_type":"local_agent","skip_transcript":true,"ambient":true,"prompt":"Fan out two agents.","is_backgrounded":false,"spawn_depth":1}"#;
    const TYPED_NOTIFIED: &str = r#"{"type":"system","subtype":"task_notification","task_id":"t1","status":"completed","summary":"/fanout","skip_transcript":true,"ambient":true}"#;
    const TYPED_ECHO: &str = r#"{"type":"user","parent_tool_use_id":"forked-command-fanout","message":{"role":"user","content":[{"type":"text","text":"Fan out two agents."}]}}"#;
    const TYPED_CALL: &str = r#"{"type":"assistant","parent_tool_use_id":"forked-command-fanout","message":{"content":[{"type":"tool_use","id":"toolu_alpha","name":"Agent","input":{"description":"alpha","prompt":"Reply alpha."}}]}}"#;
    const TYPED_RESULT: &str = r#"{"type":"user","parent_tool_use_id":"forked-command-fanout","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_alpha"}]}}"#;
    const TURN_END: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"alpha bravo","session_id":"s1"}"#;
    const TYPED_CHIP: &str = "forked-command-fanout-t1";

    fn feed_one(norm: &mut Normalizer, raw: &str) -> Vec<AgentEvent> {
        norm.normalize(
            crate::claude::wire::parse_frame(raw).expect("parses"),
            false,
        )
    }

    /// How many of `events` feed `parent`'s transcript.
    fn routed_to(events: &[AgentEvent], parent: &str) -> usize {
        events
            .iter()
            .filter(|e| {
                matches!(e, AgentEvent::Subagent { parent_tool_use_id, .. } if parent_tool_use_id == parent)
            })
            .count()
    }

    fn typed_settled(status: DoneStatus) -> [AgentEvent; 2] {
        [
            tag(
                TYPED_CHIP,
                AgentEvent::Done {
                    status,
                    result: None,
                    error: None,
                    session_id: None,
                },
            ),
            empty_tool_result(TYPED_CHIP, status == DoneStatus::Errored),
        ]
    }

    #[test]
    fn a_typed_fork_is_a_spawn_chip_from_its_task_start() {
        let mut norm = Normalizer::new();
        let started = feed_one(&mut norm, TYPED_STARTED);
        assert_eq!(
            started,
            [
                AgentEvent::ToolCall {
                    id: TYPED_CHIP.into(),
                    call: ToolCall::Unknown {
                        name: "Agent: /fanout".into(),
                        input: Some(json!({"skill": "fanout"})),
                    },
                },
                tag(
                    TYPED_CHIP,
                    AgentEvent::UserMessage {
                        text: "Fan out two agents.".into()
                    }
                ),
            ]
        );
        assert!(
            matches!(&started[0], AgentEvent::ToolCall { call, .. } if call.is_subagent_spawn())
        );
        // A description of several words is named by its first. (Typed with
        // arguments, 2.1.310 still describes the bare command: see
        // `a_typed_forks_replayed_prompt_is_dropped_once`.)
        let mut norm = Normalizer::new();
        let started = feed_one(
            &mut norm,
            &TYPED_STARTED.replace(r#""/fanout""#, r#""/code-review low""#),
        );
        assert!(
            matches!(&started[0], AgentEvent::ToolCall { id, call: ToolCall::Unknown { name, .. } }
                if id == "forked-command-code-review-t1" && name == "Agent: /code-review"),
            "{started:?}"
        );
        // An agent task without a tool id that names no command is not one.
        let mut norm = Normalizer::new();
        assert!(
            feed_one(
                &mut norm,
                &TYPED_STARTED.replace(r#""/fanout""#, r#""Explore the repo""#)
            )
            .is_empty()
        );
        assert!(norm.typed_fork.is_none());
    }

    #[test]
    fn a_typed_forks_replay_feeds_its_chip_under_any_forked_command_id() {
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        // Notified before its replay: settled here, its tab would drop the
        // replay as stragglers.
        assert!(feed_one(&mut norm, TYPED_NOTIFIED).is_empty());
        for raw in [
            TYPED_CALL.to_owned(),
            // The name after the prefix "can differ from the one you typed".
            TYPED_CALL.replace("forked-command-fanout", "forked-command-plugin-fanout"),
            TYPED_RESULT.to_owned(),
            r#"{"type":"stream_event","parent_tool_use_id":"forked-command-fanout","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"alpha"}}}"#.to_owned(),
        ] {
            let events = feed_one(&mut norm, &raw);
            assert!(
                !events.is_empty() && routed_to(&events, TYPED_CHIP) == events.len(),
                "{raw}: {events:?}"
            );
        }
        // An agent it starts keeps its own transcript.
        let nested = feed_one(
            &mut norm,
            &TYPED_CALL.replace("forked-command-fanout", "toolu_alpha"),
        );
        assert_eq!(routed_to(&nested, "toolu_alpha"), 1, "{nested:?}");
    }

    #[test]
    fn a_typed_forks_replayed_prompt_is_dropped_once() {
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        // A tool result first leaves the echo to come.
        assert_eq!(routed_to(&feed_one(&mut norm, TYPED_RESULT), TYPED_CHIP), 1);
        assert!(
            feed_one(&mut norm, TYPED_ECHO).is_empty(),
            "the replay echoes the prompt the tab opened with"
        );
        // The same words again are the fork's own conversation.
        assert_eq!(
            feed_one(&mut norm, TYPED_ECHO),
            [tag(
                TYPED_CHIP,
                AgentEvent::UserMessage {
                    text: "Fan out two agents.".into()
                }
            )]
        );
        // `/fanout two words` (live 2.1.310): the start describes the bare
        // command, and its prompt and the echo both end with the arguments.
        let with_args = |raw: &str| {
            raw.replace(
                "Fan out two agents.",
                r"Fan out two agents.\n\n\nARGUMENTS: two words",
            )
        };
        let mut norm = Normalizer::new();
        let started = feed_one(&mut norm, &with_args(TYPED_STARTED));
        assert_eq!(
            started.get(1),
            Some(&tag(
                TYPED_CHIP,
                AgentEvent::UserMessage {
                    text: "Fan out two agents.\n\n\nARGUMENTS: two words".into()
                }
            )),
            "{started:?}"
        );
        assert!(feed_one(&mut norm, &with_args(TYPED_ECHO)).is_empty());
    }

    #[test]
    fn a_typed_fork_settles_once_just_before_its_turns_done() {
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        // Notified failed in a turn that completes: its own status wins.
        assert!(feed_one(&mut norm, &TYPED_NOTIFIED.replace("completed", "failed")).is_empty());
        feed_one(&mut norm, TYPED_CALL);
        let end = feed_one(&mut norm, TURN_END);
        let n = end.len();
        assert!(n >= 3, "{end:?}");
        assert_eq!(
            end[n - 3..n - 1],
            typed_settled(DoneStatus::Errored),
            "{end:?}"
        );
        assert!(
            matches!(
                end[n - 1],
                AgentEvent::Done {
                    status: DoneStatus::Completed,
                    ..
                }
            ),
            "{end:?}"
        );
        assert_eq!(routed_to(&end, TYPED_CHIP), 1, "{end:?}");
        // A late notification, and the next turn's end, settle nothing again.
        assert!(feed_one(&mut norm, TYPED_NOTIFIED).is_empty());
        assert!(!feed_one(&mut norm, TURN_END).iter().any(|e| matches!(
            e,
            AgentEvent::Subagent { .. } | AgentEvent::ToolResult { .. }
        )));
    }

    #[test]
    fn each_typed_run_of_a_command_is_its_own_chip() {
        let mut norm = Normalizer::new();
        for raw in [TYPED_STARTED, TYPED_NOTIFIED, TYPED_CALL, TURN_END] {
            feed_one(&mut norm, raw);
        }
        // The CLI replays every run of the command under the same id.
        let again = feed_one(
            &mut norm,
            &TYPED_STARTED.replace(r#""task_id":"t1""#, r#""task_id":"t2""#),
        );
        assert!(
            matches!(&again[0], AgentEvent::ToolCall { id, .. } if id == "forked-command-fanout-t2"),
            "{again:?}"
        );
        let call = feed_one(&mut norm, TYPED_CALL);
        assert_eq!(routed_to(&call, "forked-command-fanout-t2"), 1, "{call:?}");
    }

    #[test]
    fn a_second_typed_fork_settles_the_first() {
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        // No result between the two starts: the first must not run on.
        let second = feed_one(
            &mut norm,
            &TYPED_STARTED.replace(r#""task_id":"t1""#, r#""task_id":"t2""#),
        );
        assert_eq!(
            second[..2],
            typed_settled(DoneStatus::Interrupted),
            "{second:?}"
        );
        assert!(
            matches!(&second[2], AgentEvent::ToolCall { id, .. } if id == "forked-command-fanout-t2"),
            "{second:?}"
        );
        // The first's late notification finds no spawn.
        assert!(feed_one(&mut norm, TYPED_NOTIFIED).is_empty());
    }

    #[test]
    fn nothing_reaches_a_settled_typed_forks_chip() {
        let mut norm = Normalizer::new();
        for raw in [TYPED_STARTED, TYPED_NOTIFIED, TYPED_CALL, TURN_END] {
            feed_one(&mut norm, raw);
        }
        // Late replay frames keep the CLI's own id, which no chip carries:
        // they stay in the run journal. The echo routed to the chip would
        // read as a steer, and reopen it.
        for raw in [TYPED_ECHO, TYPED_CALL] {
            let late = feed_one(&mut norm, raw);
            assert!(
                !late.is_empty() && routed_to(&late, "forked-command-fanout") == late.len(),
                "{raw}: {late:?}"
            );
        }
    }

    #[test]
    fn an_interrupted_turn_settles_its_typed_fork_too() {
        // Stopped before any notification: settled as the turn ended.
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        let end = norm.normalize(crate::claude::wire::parse_frame(TURN_END).unwrap(), true);
        let n = end.len();
        assert_eq!(
            end[n - 3..n - 1],
            typed_settled(DoneStatus::Interrupted),
            "{end:?}"
        );
        assert!(matches!(
            end[n - 1],
            AgentEvent::Done {
                status: DoneStatus::Interrupted,
                ..
            }
        ));
        // A result line too torn to read still ends the turn, and its fork.
        let mut norm = Normalizer::new();
        feed_one(&mut norm, TYPED_STARTED);
        let end = feed_one(
            &mut norm,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["#,
        );
        assert_eq!(end[..2], typed_settled(DoneStatus::Errored), "{end:?}");
        assert!(matches!(
            end[2..],
            [AgentEvent::Done {
                status: DoneStatus::Errored,
                ..
            }]
        ));
    }

    // `/f-slow-steps` typed as the prompt (three 20 s steps, live 2.1.310):
    // what stdout brought, and the fork's transcript as the CLI wrote it to
    // disk meanwhile.
    const SLOW: &str =
        include_str!("../../tests/fixtures/claude/live-2.1.310-typed-fork-slow-steps.jsonl");
    const SLOW_ON_DISK: &str = include_str!(
        "../../tests/fixtures/claude/live-2.1.310-typed-fork-slow-steps-transcript.jsonl"
    );
    const SLOW_CHIP: &str = "forked-command-f-slow-steps-ae74593bb0c051579";
    /// The slow fork's tab, past the prompt it opened with.
    const SLOW_TAB: [&str; 9] = [
        "thinking This is the f-slow-s",
        "call qByz",
        "result qByz",
        "thinking Step 1 returned \"ste",
        "call Y4gV",
        "result Y4gV",
        "call E8dg",
        "result E8dg",
        "text steps done",
    ];

    /// The slow fork started, and its transcript's records on disk.
    fn slow_fork() -> (Normalizer, Vec<Value>) {
        let mut norm = Normalizer::new();
        feed_one(&mut norm, SLOW.lines().next().unwrap());
        let records = SLOW_ON_DISK
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (norm, records)
    }

    fn slow_replay() -> impl Iterator<Item = &'static str> {
        SLOW.lines()
            .filter(|line| line.contains(r#""parent_tool_use_id":"forked-command-"#))
    }

    /// What `events` add to the slow fork's tab.
    fn slow_tab(events: &[AgentEvent]) -> Vec<String> {
        events
            .iter()
            .map(|e| match e {
                AgentEvent::Subagent {
                    parent_tool_use_id,
                    event,
                } if parent_tool_use_id == SLOW_CHIP => match event.as_ref() {
                    AgentEvent::ReasoningDelta { text } => format!("thinking {:.20}", text),
                    AgentEvent::TextDelta { text } => format!("text {}", text.trim()),
                    AgentEvent::ToolCall { id, .. } => format!("call {}", &id[id.len() - 4..]),
                    AgentEvent::ToolResult { id, .. } => {
                        format!("result {}", &id[id.len() - 4..])
                    }
                    other => format!("{other:?}"),
                },
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_typed_forks_transcript_on_disk_shows_its_messages_and_results_only() {
        let (mut norm, records) = slow_fork();
        assert_eq!(
            norm.fork_to_follow(),
            Some((
                SLOW_CHIP,
                "133a2e35-c338-4601-8108-99dcb7d09af2",
                "ae74593bb0c051579"
            ))
        );
        // Its prompt (the tab opened with it), a date attachment and an API
        // request record carrying message content show nothing.
        let shown: Vec<AgentEvent> = records
            .into_iter()
            .flat_map(|r| norm.fork_record(r))
            .collect();
        assert_eq!(slow_tab(&shown), SLOW_TAB);
        // Nor would user text: nothing steers a typed fork.
        let text = json!({"type": "user", "uuid": "u9", "message": {"role": "user",
            "content": [{"type": "text", "text": "Keep going."}]}});
        assert!(norm.fork_record(text).is_empty());
    }

    #[test]
    fn a_record_shows_once_whether_the_disk_or_the_replay_brings_it_first() {
        // Read off disk first: the replay repeats it under its uuid.
        let (mut norm, records) = slow_fork();
        let mut shown: Vec<AgentEvent> = records
            .into_iter()
            .flat_map(|r| norm.fork_record(r))
            .collect();
        for frame in slow_replay() {
            shown.extend(feed_one(&mut norm, frame));
        }
        assert_eq!(slow_tab(&shown), SLOW_TAB);
        // The fork ends between two reads: what the replay brought first is
        // not read again.
        let (mut norm, records) = slow_fork();
        let (before, after) = records.split_at(5);
        let mut shown: Vec<AgentEvent> = before
            .iter()
            .flat_map(|r| norm.fork_record(r.clone()))
            .collect();
        for frame in slow_replay() {
            shown.extend(feed_one(&mut norm, frame));
        }
        shown.extend(after.iter().flat_map(|r| norm.fork_record(r.clone())));
        assert_eq!(slow_tab(&shown), SLOW_TAB);
    }

    #[test]
    fn a_replay_that_repeats_nothing_read_off_disk_ends_the_reading() {
        let next_fork = SLOW
            .lines()
            .next()
            .unwrap()
            .replace("ae74593bb0c051579", "a2");
        let run = |uuids: &str| {
            let (mut norm, records) = slow_fork();
            records.into_iter().for_each(|r| {
                norm.fork_record(r);
            });
            let replayed: Vec<AgentEvent> = slow_replay()
                .flat_map(|f| feed_one(&mut norm, &f.replacen(r#""uuid":""#, uuids, 1)))
                .collect();
            feed_one(&mut norm, TURN_END);
            feed_one(&mut norm, &next_fork);
            (slow_tab(&replayed), norm.fork_to_follow().is_some())
        };
        // Repeated under the same uuids: nothing shows twice, and the next
        // fork is read too.
        assert_eq!(run(r#""uuid":""#), (Vec::<String>::new(), true));
        // Under other uuids it all showed twice: the next fork fills from its
        // replay alone.
        assert_eq!(
            run(r#""uuid":"x"#),
            (SLOW_TAB.map(String::from).to_vec(), false)
        );
    }

    #[test]
    fn shell_task_notification_never_settles_a_subagent() {
        // `Bash` with `run_in_background` settles through the SAME
        // `task_notification` subtype, carrying the Bash call's own id.
        // Tagging that Done bound a subagent ref onto an ordinary Run chip,
        // which then rendered as a spawn chip opening an empty, never-created
        // subagent doc (user report 2026-08-20).
        let mut norm = Normalizer::new();
        for raw in [
            // The shell task's start is already unmapped (no subagent_type)…
            r#"{"type":"system","subtype":"task_started","task_id":"bg1","tool_use_id":"toolu_bash","task_type":"local_bash"}"#,
            // …and the Bash call itself must not mark the id as a spawn.
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_bash","name":"Bash","input":{"command":"git clone …","run_in_background":true}}]}}"#,
        ] {
            let frame = crate::claude::wire::parse_frame(raw).expect("parses");
            norm.normalize(frame, false);
        }
        let done = crate::claude::wire::parse_frame(
            r#"{"type":"system","subtype":"task_notification","task_id":"bg1","tool_use_id":"toolu_bash","status":"completed"}"#,
        )
        .expect("parses");
        assert!(norm.normalize(done, false).is_empty());
    }

    #[test]
    fn subagent_assistant_blocks_emit_tagged_reasoning_text_and_calls() {
        // No tagged partial deltas exist on the 2.1.x wire: a subagent's text
        // and thinking arrive only as full blocks on its tagged assistant
        // frames. Each ends on a blank line, so blocks that fold together
        // stay apart; a signature-only thinking block carries nothing.
        let ev = normalize_one(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_sub","message":{"content":[{"type":"thinking","thinking":"","signature":"sig"},{"type":"thinking","thinking":"Plan it. "},{"type":"thinking","thinking":"Then list."},{"type":"text","text":"working on it"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
        );
        let tagged = |event: AgentEvent| AgentEvent::Subagent {
            parent_tool_use_id: "toolu_sub".into(),
            event: Box::new(event),
        };
        assert_eq!(
            ev,
            [
                tagged(AgentEvent::ReasoningDelta {
                    text: "Plan it.\n\n".into()
                }),
                tagged(AgentEvent::ReasoningDelta {
                    text: "Then list.\n\n".into()
                }),
                tagged(AgentEvent::TextDelta {
                    text: "working on it\n\n".into()
                }),
                tagged(AgentEvent::ToolCall {
                    id: "t1".into(),
                    call: ToolCall::Exec {
                        command: "ls".into()
                    },
                }),
            ]
        );
    }

    #[test]
    fn wake_turn_init_is_deduped_but_second_result_still_emits_done() {
        // Live-verified 2.1.228 shape: background subagent → eager result,
        // then a second init (same session id) + second result on completion.
        let mut norm = Normalizer::new();
        let init = r#"{"type":"system","subtype":"init","model":"m","cwd":"/x","session_id":"s1"}"#;
        let frame = crate::claude::wire::parse_frame(init).unwrap();
        assert_eq!(
            norm.normalize(frame, false).len(),
            2,
            "first init and its memory folder"
        );
        let frame = crate::claude::wire::parse_frame(init).unwrap();
        assert!(
            norm.normalize(frame, false).is_empty(),
            "wake init deduped — SessionStarted is the fold's run boundary"
        );
        let result = r#"{"type":"result","subtype":"success","session_id":"s1"}"#;
        let frame = crate::claude::wire::parse_frame(result).unwrap();
        let events = norm.normalize(frame, false);
        assert!(
            matches!(
                events.last(),
                Some(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    ..
                })
            ),
            "wake turn settles with its own Done"
        );
    }

    /// Journal 127cbfdf 2026-09-19: the assistant frame carried only
    /// `error: invalid_request`; the CLI's `success` result carried the
    /// safeguards text, which the transcript never showed.
    const SAFEGUARDS_RESULT: &str = r#"{"type":"result","subtype":"success","session_id":"s1","result":"API Error: Opus 5's safeguards flagged this message (https://www.anthropic.com/legal/aup). Claude Code can't respond to this message with Opus 5.\n\nDetails: `[cyber]`\n\nRequest ID: req_011CfBJhaYNDSEtaquHCPSbE"}"#;

    fn assistant_error_then(result: &str) -> Vec<AgentEvent> {
        let mut normalizer = Normalizer::new();
        let assistant = crate::claude::wire::parse_frame(
            r#"{"type":"assistant","uuid":"u1","message":{"content":[]},"error":"invalid_request"}"#,
        )
        .unwrap();
        let mut events = normalizer.normalize(assistant, false);
        events
            .extend(normalizer.normalize(crate::claude::wire::parse_frame(result).unwrap(), false));
        events
    }

    #[test]
    fn an_api_error_result_names_a_safeguards_block_once() {
        let events = assistant_error_then(SAFEGUARDS_RESULT);
        let errors: Vec<&AgentEvent> = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Error { .. }))
            .collect();
        assert!(
            errors.is_empty(),
            "the code mapping is superseded: {errors:?}"
        );
        match events.last() {
            Some(AgentEvent::Done {
                status,
                result,
                error: Some(error),
                session_id,
            }) => {
                assert_eq!(*status, DoneStatus::Errored);
                assert_eq!(*result, None);
                assert_eq!(session_id.as_deref(), Some("s1"));
                assert!(
                    error.starts_with("Blocked by Claude's safeguards (category: cyber)."),
                    "{error}"
                );
                assert!(
                    error.contains("start a new thread or switch model"),
                    "{error}"
                );
                assert!(
                    error.contains("Request ID: req_011CfBJhaYNDSEtaquHCPSbE"),
                    "{error}"
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn a_held_assistant_error_surfaces_at_a_plain_result() {
        let events = assistant_error_then(
            r#"{"type":"result","subtype":"success","session_id":"s1","result":""}"#,
        );
        let n = events.len();
        assert!(
            matches!(
                &events[n - 3],
                AgentEvent::Error { message } if message == "The request was rejected as invalid."
            ),
            "{events:?}"
        );
        assert!(matches!(&events[n - 2], AgentEvent::Usage { .. }));
        assert!(matches!(
            &events[n - 1],
            AgentEvent::Done {
                status: DoneStatus::Completed,
                error: None,
                ..
            }
        ));
    }

    #[test]
    fn a_non_safeguards_api_error_passes_through_verbatim() {
        let events = assistant_error_then(
            r#"{"type":"result","subtype":"success","result":"API Error: 500 {\"type\":\"error\"}"}"#,
        );
        match events.last() {
            Some(AgentEvent::Done { error, .. }) => {
                assert_eq!(error.as_deref(), Some(r#"API Error: 500 {"type":"error"}"#));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn ede_diagnostics_never_surface_as_errors() {
        // The CLI's internal turn-accounting breadcrumbs must not become
        // transcript error parts (they showed up as raw red boxes).
        let done = result_done(
            r#"{"type":"result","subtype":"error_during_execution","errors":["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null"]}"#,
        );
        match done {
            AgentEvent::Done { status, error, .. } => {
                assert_eq!(status, DoneStatus::Errored);
                assert_eq!(error, None, "diagnostic-only failure surfaces no text");
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn real_errors_survive_diagnostic_filtering() {
        let done = result_done(
            r#"{"type":"result","subtype":"error_during_execution","errors":["[ede_diagnostic] turn aborted (x) stop_reason=null","Something real broke"]}"#,
        );
        match done {
            AgentEvent::Done { error, .. } => {
                assert_eq!(error.as_deref(), Some("Something real broke"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    fn done_of(events: &[AgentEvent]) -> (DoneStatus, Option<String>) {
        match events.last() {
            Some(AgentEvent::Done { status, error, .. }) => (*status, error.clone()),
            other => panic!("no done: {other:?}"),
        }
    }

    #[test]
    fn a_usage_limit_shows_once_in_the_clis_words() {
        // Live 2.1.332 with Fable's weekly limit spent: the event, then a
        // synthetic assistant frame naming the model, then the result.
        let frames = [
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1796457600,"rateLimitType":"seven_day_overage_included","overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false}}"#,
            r#"{"type":"assistant","message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"You've hit your Fable limit · resets Dec 5, 8am (UTC). Switch to another model, or manage usage credits at https://claude.ai/settings/usage?from=cc_cli_limit_message, to continue."}]},"parent_tool_use_id":null,"session_id":"s","error":"rate_limit","api_error_status":429,"api_error":"usage_limit_reached"}"#,
            r#"{"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error","api_error_status":429,"result":"You've hit your Fable limit · resets Dec 5, 8am (UTC). Switch to another model, or manage usage credits at https://claude.ai/settings/usage?from=cc_cli_limit_message, to continue.","session_id":"s"}"#,
        ];
        let mut norm = Normalizer::new();
        let events: Vec<AgentEvent> = frames
            .iter()
            .flat_map(|line| norm.normalize(crate::claude::wire::parse_frame(line).unwrap(), false))
            .collect();
        let errors: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Error { message } => Some(message.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("You've hit your Fable limit · resets Dec 5"));
        assert_eq!(done_of(&events), (DoneStatus::Errored, None));

        // An event with no assistant frame after it still shows, before Done.
        let mut norm = Normalizer::new();
        let mut events =
            norm.normalize(crate::claude::wire::parse_frame(frames[0]).unwrap(), false);
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
        events.extend(norm.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"result","subtype":"error_during_execution","errors":[],"session_id":"s"}"#,
            )
            .unwrap(),
            false,
        ));
        assert!(matches!(
            events.iter().find(|e| matches!(e, AgentEvent::Error { .. })),
            Some(AgentEvent::Error { message }) if message.starts_with("Claude weekly limit reached")
        ));
        assert_eq!(done_of(&events), (DoneStatus::Errored, None));
    }

    #[test]
    fn api_failures_filed_as_success_end_errored() {
        // Live 2.1.309 with an invalid key: the assistant frame carries the
        // error code, and the result says `success` with `is_error`.
        let mut norm = Normalizer::new();
        let assistant = norm.normalize(
            crate::claude::wire::parse_frame(
                r#"{"type":"assistant","message":{"model":"<synthetic>","content":[{"type":"text","text":"Invalid API key · Fix external API key"}]},"error":"authentication_failed","api_error_status":401}"#,
            )
            .unwrap(),
            false,
        );
        assert!(
            !assistant
                .iter()
                .any(|e| matches!(e, AgentEvent::Error { .. }))
        );
        let invalid_key = r#"{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Fix external API key","terminal_reason":"api_error","api_error_status":401,"session_id":"s"}"#;
        let done = norm.normalize(
            crate::claude::wire::parse_frame(invalid_key).unwrap(),
            false,
        );
        assert_eq!(
            done.iter()
                .filter(|e| matches!(e, AgentEvent::Error { .. }))
                .count(),
            1
        );
        // Errored, and the failure is not shown a second time.
        assert_eq!(done_of(&done), (DoneStatus::Errored, None));
        // Without the assistant's code, the result's own text is the error.
        assert_eq!(
            done_of(&normalize_one(invalid_key)),
            (
                DoneStatus::Errored,
                Some("Invalid API key · Fix external API key".into())
            )
        );

        let (status, error) = done_of(&normalize_one(
            r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: 429 rate_limit_error (resets 3pm)","api_error_status":429}"#,
        ));
        assert_eq!(status, DoneStatus::Errored);
        let error = error.unwrap();
        assert!(error.starts_with("Claude rate limit reached"), "{error}");
        assert!(error.contains("resets 3pm"), "{error}");

        let (_, error) = done_of(&normalize_one(
            r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: 529","api_error_status":529}"#,
        ));
        assert!(error.unwrap().contains("overloaded"));

        for full in [
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Prompt is too long","terminal_reason":"prompt_too_long"}"#,
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Prompt is too long"}"#,
        ] {
            let (status, error) = done_of(&normalize_one(full));
            assert_eq!(status, DoneStatus::Errored);
            assert!(error.unwrap().contains("/compact"), "{full}");
        }
    }

    #[test]
    fn terminal_reasons_decide_how_a_success_ended() {
        for (raw, expected) in [
            (
                r#"{"type":"result","subtype":"success","is_error":false,"result":"hi","terminal_reason":"completed"}"#,
                DoneStatus::Completed,
            ),
            (
                r#"{"type":"result","subtype":"success","is_error":false,"terminal_reason":"aborted_streaming"}"#,
                DoneStatus::Interrupted,
            ),
            (
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_tools","errors":[]}"#,
                DoneStatus::Interrupted,
            ),
            (
                r#"{"type":"result","subtype":"success","is_error":false,"terminal_reason":"budget_exhausted"}"#,
                DoneStatus::Errored,
            ),
        ] {
            assert_eq!(done_of(&normalize_one(raw)).0, expected, "{raw}");
        }
    }

    #[test]
    fn an_unreadable_result_ends_the_turn() {
        let ok =
            normalize_one(r#"{"type":"result","subtype":"success","usage":{"input_tokens":"x"}}"#);
        assert_eq!(done_of(&ok), (DoneStatus::Completed, None));
        let failed = normalize_one(
            r#"{"type":"result","subtype":"success","is_error":true,"usage":{"input_tokens":"x"}}"#,
        );
        assert_eq!(done_of(&failed).0, DoneStatus::Errored);
        assert!(done_of(&failed).1.is_some());
    }

    #[test]
    fn api_retries_keep_the_turn_alive_and_are_noticed_once() {
        let mut norm = Normalizer::new();
        let retry = |norm: &mut Normalizer, attempt: u32| {
            norm.normalize(
                crate::claude::wire::parse_frame(&format!(
                    r#"{{"type":"system","subtype":"api_retry","attempt":{attempt},"max_retries":10,"retry_delay_ms":4000,"error_status":529,"error":"overloaded"}}"#
                ))
                .unwrap(),
                false,
            )
        };
        let heartbeat = AgentEvent::ReasoningDelta {
            text: String::new(),
        };
        assert_eq!(retry(&mut norm, 1), vec![heartbeat.clone()]);
        assert_eq!(retry(&mut norm, 2), vec![heartbeat.clone()]);
        let third = retry(&mut norm, 3);
        assert!(matches!(
            &third[..],
            [AgentEvent::ReasoningDelta { .. }, AgentEvent::Error { message }]
                if message.contains("overloaded") && message.contains("3 of 10")
        ));
        assert_eq!(retry(&mut norm, 4), vec![heartbeat.clone()]);
        // The next turn may notice its own retries.
        norm.normalize(
            crate::claude::wire::parse_frame(r#"{"type":"result","subtype":"success"}"#).unwrap(),
            false,
        );
        assert_eq!(retry(&mut norm, 3).len(), 2);
    }

    #[test]
    fn known_failure_subtypes_keep_mapped_wording() {
        // A known run-failure subtype stays visible with human wording even
        // when its errors array is all diagnostics (or empty).
        let done = result_done(
            r#"{"type":"result","subtype":"error_max_turns","errors":["[ede_diagnostic] turn aborted (max) stop_reason=null"]}"#,
        );
        match done {
            AgentEvent::Done { error, .. } => {
                assert_eq!(
                    error.as_deref(),
                    Some("The run hit the maximum number of turns.")
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let done = result_done(r#"{"type":"result","subtype":"error_max_turns","errors":[]}"#);
        match done {
            AgentEvent::Done { error, .. } => {
                assert_eq!(
                    error.as_deref(),
                    Some("The run hit the maximum number of turns.")
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    fn goal_readings(recording: &str) -> (Vec<GoalReading>, Vec<AgentEvent>) {
        let mut norm = Normalizer::new();
        let events: Vec<AgentEvent> = recording
            .lines()
            .flat_map(|line| norm.normalize(crate::claude::wire::parse_frame(line).unwrap(), false))
            .collect();
        let readings = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Goal { reading } => Some(reading.clone()),
                _ => None,
            })
            .collect();
        (readings, events)
    }

    #[test]
    fn a_goal_is_read_off_the_recorded_runs_and_never_drawn() {
        use GoalReading::{Cap, Check, Cleared, Dropped, Set, Status};
        let fixture = |name: &str| match name {
            "met" => include_str!("../../tests/fixtures/claude/live-2.1.337-goal-met.jsonl"),
            "imp" => include_str!("../../tests/fixtures/claude/live-2.1.337-goal-imp.jsonl"),
            "int" => include_str!("../../tests/fixtures/claude/live-2.1.337-goal-int.jsonl"),
            "clear" => include_str!("../../tests/fixtures/claude/live-2.1.337-goal-clear.jsonl"),
            _ => include_str!("../../tests/fixtures/claude/live-2.1.337-goal-zeron.jsonl"),
        };
        let shape = |readings: &[GoalReading]| -> Vec<&'static str> {
            readings
                .iter()
                .map(|r| match r {
                    Set { .. } => "set",
                    Check { .. } => "check",
                    Cap => "cap",
                    Status { active: true, .. } => "active",
                    Status { active: false, .. } => "none",
                    Cleared => "cleared",
                    Dropped => "dropped",
                })
                .collect()
        };
        let lines = "lines.txt in this folder has exactly the six lines: one, two, three, four, five, six. Add only one line per turn and end your turn right after adding it.";
        let never = "the file never.txt exists in this folder. You must not create, write or edit any file and must not run any command.";
        let cases: [(&str, &str, Vec<&str>); 5] = [
            (
                "met",
                "ok.txt in this folder contains the single line ok",
                vec!["set", "none", "cleared"],
            ),
            (
                "imp",
                never,
                [vec!["set"], vec!["check"; 9], vec!["cap", "active"]].concat(),
            ),
            (
                "int",
                lines,
                vec!["set", "check", "active", "check", "active"],
            ),
            (
                "clear",
                lines,
                [vec!["set"], vec!["check"; 5], vec!["cleared", "none"]].concat(),
            ),
            (
                "zeron",
                lines,
                vec!["set", "check", "active", "cleared", "none", "none"],
            ),
        ];
        for (name, condition, expected) in cases {
            let (readings, events) = goal_readings(fixture(name));
            assert_eq!(shape(&readings), expected, "{name}");
            assert_eq!(
                readings[0],
                Set {
                    condition: condition.to_owned()
                },
                "{name}"
            );
            for reading in &readings {
                if let Check { feedback } = reading {
                    let reason = feedback
                        .strip_prefix(&format!("[{condition}]: "))
                        .unwrap_or_else(|| panic!("{name}: {feedback}"));
                    assert!(!reason.trim().is_empty(), "{name}");
                }
            }
            for event in &events {
                if let AgentEvent::TextDelta { text } = event {
                    assert!(
                        ![
                            "Goal set",
                            "Goal active",
                            "No goal set",
                            "Stop hook feedback"
                        ]
                        .iter()
                        .any(|said| text.contains(said)),
                        "{name}: {text}"
                    );
                }
            }
        }
        let mut norm = Normalizer::new();
        let mut said = |line: &str| -> Vec<String> {
            norm.normalize(crate::claude::wire::parse_frame(line).unwrap(), false)
                .into_iter()
                .filter_map(|e| match e {
                    AgentEvent::TextDelta { text } => Some(text),
                    _ => None,
                })
                .collect()
        };
        let delta = |kind: &str, field: &str, text: &str| {
            format!(
                r#"{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"{kind}","{field}":"{text}"}}}}}}"#
            )
        };
        let check = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Stop hook feedback:\n[two lines]: One."}]},"parent_tool_use_id":null,"isSynthetic":true}"#;
        let result = r#"{"type":"result","subtype":"success","result":"ok","session_id":"s"}"#;
        assert_eq!(said(&delta("text_delta", "text", "One.")), ["One."]);
        said(check);
        assert_eq!(
            said(&delta("text_delta", "text", "Two.")),
            ["\n\nTwo."],
            "a check between two texts parts them"
        );
        assert_eq!(said(&delta("text_delta", "text", " More.")), [" More."]);
        said(check);
        said(&delta("thinking_delta", "thinking", "hmm"));
        assert_eq!(
            said(&delta("text_delta", "text", "Three.")),
            ["Three."],
            "reasoning parts them already"
        );
        said(check);
        said(result);
        assert_eq!(
            said(&delta("text_delta", "text", "Next.")),
            ["Next."],
            "the next turn starts clean"
        );
        let (imp, _) = goal_readings(fixture("imp"));
        let Some(Check { feedback: ninth }) = imp.iter().rfind(|r| matches!(r, Check { .. }))
        else {
            panic!("imp: no check");
        };
        assert_eq!(
            imp.last(),
            Some(&Status {
                active: true,
                condition: Some(never.to_owned()),
                turns: Some(9),
                last_reason: Some(
                    ninth
                        .strip_prefix(&format!("[{never}]: "))
                        .unwrap()
                        .trim()
                        .to_owned()
                ),
            })
        );
        let (int, _) = goal_readings(fixture("int"));
        assert!(
            matches!(&int[2], Status { turns: Some(1), condition: Some(c), last_reason: Some(_), .. } if c == lines)
        );
        let odd = "fix the (2 turns) parser\nand its tests";
        assert_eq!(
            super::goal_standing(&format!("{odd} (not yet evaluated)"), false),
            Status {
                active: true,
                condition: Some(odd.to_owned()),
                turns: Some(0),
                last_reason: None
            }
        );
        let paused = serde_json::json!({
            "type": "assistant",
            "message": {"role": "assistant", "content": [{"type": "text", "text": format!(
                "Goal paused: {odd} (3 turns)\nLast check: two still fail\nSend a message to continue, or run /goal clear.\nClaude's reason: needs your token"
            )}]},
            "parent_tool_use_id": null,
            "local_command_run": {"command": "goal", "args": ""}
        })
        .to_string();
        let super::super::wire::Frame::Assistant(paused) =
            super::super::wire::parse_frame(&paused).unwrap()
        else {
            panic!("not an assistant frame");
        };
        assert_eq!(
            super::goal_answer(&paused),
            Some(Some(Status {
                active: true,
                condition: Some(odd.to_owned()),
                turns: Some(3),
                last_reason: Some("needs your token".to_owned()),
            }))
        );
        let notice = |text: &str| {
            normalize_one(&format!(
                r#"{{"type":"system","subtype":"notification","key":"stop-hook-block-cap","text":"{text}","priority":"high"}}"#
            ))
        };
        assert_eq!(
            notice(
                "A hook blocked the turn from ending 9 consecutive times—overriding and ending turn."
            ),
            vec![AgentEvent::Goal { reading: Cap }]
        );
        assert!(notice("A background hook woke Claude 9 consecutive times—holding its output for the next turn.").is_empty());
        let null_args = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Goal cleared: x"}]},"parent_tool_use_id":null,"local_command_run":{"command":"goal","args":null}}"#;
        let super::super::wire::Frame::Assistant(answer) =
            super::super::wire::parse_frame(null_args).unwrap()
        else {
            panic!("not an assistant frame");
        };
        assert_eq!(super::goal_answer(&answer), Some(Some(Cleared)));
        let feedback = fixture("imp")
            .lines()
            .filter(|line| line.contains("Stop hook feedback"))
            .collect::<Vec<_>>();
        assert_eq!(feedback.len(), 9);
        for line in feedback {
            let events = normalize_one(line);
            assert!(
                !events.iter().any(|e| matches!(
                    e,
                    AgentEvent::Anchor {
                        role: AnchorRole::User,
                        ..
                    }
                )),
                "{events:?}"
            );
        }
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;
    #[test]
    fn context_counts_cached_prompt_and_matches_primary_model() {
        let mut normalizer = Normalizer::new();
        let events = normalizer.normalize(super::super::wire::parse_frame(r#"{"type":"assistant","message":{"model":"primary","content":[],"usage":{"input_tokens":200,"cache_read_input_tokens":40000,"cache_creation_input_tokens":1800,"output_tokens":100}}}"#).unwrap(), false);
        assert!(events.contains(&AgentEvent::ContextUsage {
            tokens: Some(42000),
            window: None
        }));
        let events = normalizer.normalize(super::super::wire::parse_frame(r#"{"type":"assistant","parent_tool_use_id":"child","message":{"model":"child","content":[],"usage":{"input_tokens":999999}}}"#).unwrap(), false);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::ContextUsage { .. }))
        );
        let events = normalizer.normalize(super::super::wire::parse_frame(r#"{"type":"result","subtype":"success","usage":{"input_tokens":999999},"modelUsage":{"primary":{"contextWindow":200000},"child":{"contextWindow":1000000}}}"#).unwrap(), false);
        assert!(events.contains(&AgentEvent::ContextUsage {
            tokens: None,
            window: Some(200000)
        }));
        assert!(!events.iter().any(|e| matches!(
            e,
            AgentEvent::ContextUsage {
                tokens: Some(_),
                ..
            }
        )));
    }
}
