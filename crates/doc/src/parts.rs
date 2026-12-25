use serde::{Deserialize, Serialize};

use zeron_proto::{
    AgentEvent, HarnessId, SUBAGENT_INPUT_KEEP, ToolCall, ToolDiff, ToolReview, UserInputAnswer,
    UserInputQuestion,
};

use crate::constants::MSG_INLINE_MAX;

pub const TOOL_OUTPUT_SUMMARY_MAX: usize = 160;
pub const TOOL_CALL_FIELD_MAX_BYTES: usize = 16 * 1024;
pub const TOOL_TODO_MAX_ITEMS: usize = 200;
pub const TOOL_TODO_TEXT_MAX_BYTES: usize = 1024;
pub const ERROR_MESSAGE_MAX_BYTES: usize = 32 * 1024;

pub fn cap_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let ellipsis = '…';
    let budget = max_bytes.saturating_sub(ellipsis.len_utf8());
    let mut end = budget.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_owned();
    if max_bytes >= ellipsis.len_utf8() {
        out.push(ellipsis);
    }
    out
}

pub fn summarize_tool_output(text: &str) -> Option<String> {
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect();
    let stripped = kept.join("\n");
    let stripped = stripped.trim();
    if stripped.is_empty() {
        return None;
    }
    if stripped.chars().count() <= TOOL_OUTPUT_SUMMARY_MAX {
        return Some(stripped.to_owned());
    }
    let line = stripped
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(stripped)
        .trim_end();
    let mut chars = 0usize;
    let mut end = line.len();
    for (i, _) in line.char_indices() {
        if chars == TOOL_OUTPUT_SUMMARY_MAX {
            end = i;
            break;
        }
        chars += 1;
    }
    let mut out = line[..end].to_owned();
    out.push('…');
    Some(out)
}

pub const COMMAND_TAIL_MAX_LINES: usize = 10;
pub const COMMAND_TAIL_MAX_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandTail {
    pub text: String,
    pub bytes: u64,
    pub lines: u64,
    pub truncated: bool,
}

pub fn redact_exec_output(command: &str, text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if zeron_proto::redact::command_prints_secrets(command) {
        return Some(zeron_proto::redact::SECRET_OUTPUT_WITHHELD.to_owned());
    }
    let redacted = zeron_proto::redact::redact_command_output(text);
    if redacted.trim().is_empty() {
        None
    } else {
        Some(redacted)
    }
}

pub fn command_output_tail(command: &str, text: &str) -> Option<CommandTail> {
    command_output_end(command, text, COMMAND_TAIL_MAX_LINES, COMMAND_TAIL_MAX_BYTES)
}

pub fn command_output_end(
    command: &str,
    text: &str,
    max_lines: usize,
    max_bytes: usize,
) -> Option<CommandTail> {
    let bytes = text.len() as u64;
    if text.trim().is_empty() {
        return None;
    }
    if zeron_proto::redact::command_prints_secrets(command) {
        return Some(CommandTail {
            text: zeron_proto::redact::SECRET_OUTPUT_WITHHELD.to_owned(),
            bytes,
            lines: 1,
            truncated: false,
        });
    }
    let redacted = zeron_proto::redact::redact_command_output(text);
    let body = redacted.trim_end();
    if body.trim().is_empty() {
        return None;
    }
    let lines = body.bytes().filter(|b| *b == b'\n').count() as u64 + 1;
    let mut start = 0;
    let mut newlines = 0;
    for (i, b) in body.bytes().enumerate().rev() {
        if b == b'\n' {
            newlines += 1;
            if newlines == max_lines {
                start = i + 1;
                break;
            }
        }
    }
    if body.len() - start > max_bytes {
        let mut cut = body.len() - max_bytes;
        while !body.is_char_boundary(cut) {
            cut += 1;
        }
        start = match body[cut..].find('\n') {
            Some(nl) if cut + nl + 1 < body.len() => cut + nl + 1,
            _ => cut,
        };
    }
    Some(CommandTail {
        text: body[start..].to_owned(),
        bytes,
        lines,
        truncated: start > 0,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDiffStat {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
}

pub fn diff_stat(diff: &ToolDiff) -> ToolDiffStat {
    let (additions, deletions) = match (diff.total_additions, diff.total_deletions) {
        (Some(additions), Some(deletions)) => (additions, deletions),
        _ => match &diff.old_text {
            None => (diff.new_text.lines().count() as u64, 0),
            Some(old) => {
                let text_diff = similar::TextDiff::from_lines(old.as_str(), diff.new_text.as_str());
                let mut additions = 0u64;
                let mut deletions = 0u64;
                for change in text_diff.iter_all_changes() {
                    match change.tag() {
                        similar::ChangeTag::Insert => additions += 1,
                        similar::ChangeTag::Delete => deletions += 1,
                        similar::ChangeTag::Equal => {}
                    }
                }
                (additions, deletions)
            }
        },
    };
    ToolDiffStat {
        path: diff.path.clone(),
        additions,
        deletions,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageStatus {
    Streaming,
    Complete,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubagentStatus {
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HandoffRoute {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_harness: Option<HarnessId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_model: Option<String>,
    /// Set only when the packet seeded a new thread, never on an in-place switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    #[serde(skip_serializing_if = "HandoffKind::is_text")]
    pub kind: HandoffKind,
}

impl HandoffRoute {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClassifierVerdict {
    New,
    Carry,
    Continue,
    #[default]
    #[serde(other)]
    Failed,
}

impl ClassifierVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New task",
            Self::Carry => "Carry over",
            Self::Continue => "Same task",
            Self::Failed => "No answer",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DecidedBy {
    Stage2,
    Streak,
    Ceiling,
    AgentNote,
    TurnEnd,
    BackgroundCopy,
    #[default]
    #[serde(other)]
    Stage1,
}

impl DecidedBy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stage1 => "First look",
            Self::Stage2 => "Second look",
            Self::Streak => "Three same-task verdicts in a row",
            Self::Ceiling => "Context near the window, not asked",
            Self::AgentNote => "Agent note, compacted without asking",
            Self::TurnEnd => "Past the check when the turn ended, not asked",
            Self::BackgroundCopy => "A copy compacted in the background, not asked",
        }
    }

    pub fn asked(self) -> bool {
        matches!(self, Self::Stage1 | Self::Stage2)
    }

    pub fn compaction_cause(self) -> Option<&'static str> {
        match self {
            Self::Stage1 | Self::Stage2 => None,
            Self::Streak => Some("after three same-task verdicts"),
            Self::Ceiling => Some("near the context window"),
            Self::AgentNote => Some("at the agent's request"),
            Self::TurnEnd => Some("when the turn ended"),
            Self::BackgroundCopy => Some("in the background"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClassifierRecord {
    pub harness: Option<HarnessId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub verdict: ClassifierVerdict,
    /// What the classifier answered, when the engine executed another verdict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classifier_verdict: Option<ClassifierVerdict>,
    pub decided_by: DecidedBy,
    pub duration_ms: u64,
    pub context_tokens: u64,
    pub input: String,
    pub reply: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage2_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn classifier_part_id(entry_id: &str) -> String {
    format!("{entry_id}-classifier")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CompactionRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carried: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HandoffKind {
    #[default]
    Text,
    Pointer,
}

impl HandoffKind {
    pub fn is_text(&self) -> bool {
        *self == Self::Text
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MessagePart {
    Text {
        id: String,
        text: String,
    },
    #[serde(rename_all = "camelCase")]
    Image {
        id: String,
        path: String,
        name: String,
        mime_type: String,
    },
    Visual {
        id: String,
        path: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
    Reasoning {
        id: String,
        text: String,
    },
    /// The conversation as text, as handed to `harness` on its first turn
    /// under an already-running chat (a provider switch). Sits on the switch's
    /// System divider entry, and on a re-sent first turn's user entry. Its own
    /// kind, not a `Text` part: the next switch's copy
    /// collects `Text` only (plus the conversation inside a divider's packet,
    /// unwrapped), so a packet never nests inside a later packet, and older
    /// readers degrade it to an empty part like `Reasoning`.
    Handoff {
        id: String,
        harness: HarnessId,
        text: String,
        #[serde(default, skip_serializing_if = "HandoffRoute::is_empty")]
        route: HandoffRoute,
    },
    /// Rides a system entry whose text part is the label older readers show.
    Classifier {
        id: String,
        record: ClassifierRecord,
    },
    /// Rides a compaction's system entry whose text part is the label older readers show.
    Compaction {
        id: String,
        record: CompactionRecord,
    },
    /// Rides a Tandem hand-off's system entry whose text part is the label older readers show.
    Tandem {
        id: String,
        record: zeron_proto::tandem::TandemRecord,
    },
    /// Rides the system entry that says Tandem is on, its text part the label older readers show.
    TandemStart {
        id: String,
        record: zeron_proto::tandem::TandemStart,
    },
    /// A page another thread shows in this chat, on a system entry whose text part is the label older readers show.
    #[serde(rename_all = "camelCase")]
    Page {
        id: String,
        html_render: zeron_proto::html_render::HtmlRenderRef,
    },
    /// The person answered such a page (`from.sent` is that answer), on a system entry as `Page` is.
    #[serde(rename_all = "camelCase")]
    PageAnswer {
        id: String,
        page_from: zeron_proto::html_render::PageFrom,
    },
    #[serde(rename_all = "camelCase")]
    Tool {
        id: String,
        call: ToolCall,
        #[serde(default)]
        is_error: bool,
        #[serde(default)]
        resolved: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<ToolDiff>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff_stats: Option<Vec<ToolDiffStat>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent_status: Option<SubagentStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent_tail: Option<String>,
        /// The page an `html_render` call published (additive; stamped by
        /// the engine — the HTML itself never enters the doc).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html_render: Option<zeron_proto::html_render::HtmlRenderRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delegate_route: Option<zeron_proto::ChildRoute>,
        /// Uploads copies of images embedded in this tool's result. When
        /// this is non-empty the chip previews these paths instead of files
        /// the call named, which may sit outside the attachment jail.
        /// Empty on older parts and on results that carried no image bytes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        preview_paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        output_truncated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_lines: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review: Option<ToolReview>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        chats: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        privacy_suppressed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        called_at_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        script: Option<zeron_proto::ToolScript>,
    },
    #[serde(rename_all = "camelCase")]
    Input {
        id: String,
        request_id: String,
        questions: Vec<UserInputQuestion>,
        #[serde(default)]
        resolved: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answers: Option<Vec<UserInputAnswer>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asked_at_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_at_ms: Option<i64>,
    },
    Error {
        id: String,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    Fork {
        id: String,
        source_chat_id: String,
        source_title: String,
    },
    #[serde(rename_all = "camelCase")]
    Switch {
        id: String,
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_harness: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_harness: Option<String>,
    },
}

impl MessagePart {
    pub fn id(&self) -> &str {
        match self {
            MessagePart::Text { id, .. }
            | MessagePart::Image { id, .. }
            | MessagePart::Visual { id, .. }
            | MessagePart::Reasoning { id, .. }
            | MessagePart::Handoff { id, .. }
            | MessagePart::Classifier { id, .. }
            | MessagePart::Compaction { id, .. }
            | MessagePart::Tandem { id, .. }
            | MessagePart::TandemStart { id, .. }
            | MessagePart::Page { id, .. }
            | MessagePart::PageAnswer { id, .. }
            | MessagePart::Tool { id, .. }
            | MessagePart::Input { id, .. }
            | MessagePart::Error { id, .. }
            | MessagePart::Fork { id, .. }
            | MessagePart::Switch { id, .. } => id,
        }
    }

    /// The agent page this part shows.
    pub fn html_page(&self) -> Option<&zeron_proto::html_render::HtmlRenderRef> {
        match self {
            MessagePart::Page { html_render, .. } => Some(html_render),
            MessagePart::Tool {
                html_render: Some(page),
                is_error: false,
                ..
            } => Some(page),
            _ => None,
        }
    }

    pub fn byte_len(&self) -> usize {
        match self {
            MessagePart::Text { text, .. }
            | MessagePart::Reasoning { text, .. }
            | MessagePart::Handoff { text, .. } => text.len(),
            MessagePart::Classifier { record, .. } => {
                serde_json::to_vec(record).map_or(0, |v| v.len())
            }
            MessagePart::Compaction { record, .. } => {
                serde_json::to_vec(record).map_or(0, |v| v.len())
            }
            MessagePart::Tandem { record, .. } => {
                serde_json::to_vec(record).map_or(0, |v| v.len())
            }
            MessagePart::TandemStart { record, .. } => {
                serde_json::to_vec(record).map_or(0, |v| v.len())
            }
            MessagePart::Page { html_render, .. } => {
                serde_json::to_vec(html_render).map_or(0, |v| v.len())
            }
            MessagePart::PageAnswer { page_from, .. } => {
                serde_json::to_vec(page_from).map_or(0, |v| v.len())
            }
            MessagePart::Tool {
                call,
                output,
                diff,
                diff_stats,
                preview_paths,
                ..
            } => {
                serde_json::to_vec(call).map_or(0, |v| v.len())
                    + output.as_ref().map_or(0, String::len)
                    + diff
                        .as_ref()
                        .map_or(0, |d| serde_json::to_vec(d).map_or(0, |v| v.len()))
                    + diff_stats
                        .as_ref()
                        .map_or(0, |s| serde_json::to_vec(s).map_or(0, |v| v.len()))
                    + preview_paths.iter().map(String::len).sum::<usize>()
            }
            MessagePart::Input {
                questions, answers, ..
            } => {
                serde_json::to_vec(questions).map_or(0, |v| v.len())
                    + answers
                        .as_ref()
                        .map_or(0, |a| serde_json::to_vec(a).map_or(0, |v| v.len()))
            }
            MessagePart::Image {
                id,
                path,
                name,
                mime_type,
            } => id.len() + path.len() + name.len() + mime_type.len(),
            MessagePart::Visual { id, path, title, caption } => {
                id.len() + path.len() + title.len() + caption.as_ref().map_or(0, String::len)
            }
            MessagePart::Error { message, .. } => message.len(),
            MessagePart::Fork {
                source_chat_id,
                source_title,
                ..
            } => source_chat_id.len() + source_title.len(),
            MessagePart::Switch { from, to, .. } => from.len() + to.len(),
        }
    }
}

/// The fold stays pure; the live pump stamps call and wait times with the wall clock after it.
pub fn stamp_part_times(parts: &mut [MessagePart], now_ms: i64) {
    for part in parts {
        if let MessagePart::Tool { called_at_ms, .. } = part {
            called_at_ms.get_or_insert(now_ms);
        } else if let MessagePart::Input {
            resolved,
            asked_at_ms,
            answered_at_ms,
            ..
        } = part
        {
            asked_at_ms.get_or_insert(now_ms);
            if *resolved {
                answered_at_ms.get_or_insert(now_ms);
            }
        }
    }
}

/// Fold one agent event into a parts accumulator, in place.
///
/// In place because the fold runs once per streamed event: rebuilding the
/// accumulator each time made long turns O(n²) in allocations.
///
/// Semantics from zeron `foldEventIntoParts`:
/// - `SessionStarted` / `Steered` reset the accumulator (turn boundary — makes replay safe).
/// - `TextDelta` appends to the trailing text part, or starts a new one if the trail is not text
///   (a tool call in between breaks the text block).
/// - `ToolCall` appends, or refreshes in place when the id already exists (SDK retry idempotence).
/// - `ToolResult` marks the matching tool part resolved / errored in place.
/// - `InputRequested` appends an input part; `InputResolved` marks it resolved and records the
///   answers it carries.
/// - `Error` and `Done{error}` become visible error parts.
pub fn fold_event_into_parts(out: &mut Vec<MessagePart>, event: &AgentEvent) {
    match event {
        AgentEvent::SessionStarted { .. } | AgentEvent::Steered { .. } => {
            out.clear();
        }
        AgentEvent::TextDelta { text } => {
            if let Some(MessagePart::Text { text: tail, .. }) = out.last_mut() {
                tail.push_str(text);
            } else {
                let id = format!("t{}", out.len());
                out.push(MessagePart::Text {
                    id,
                    text: text.clone(),
                });
            }
        }
        AgentEvent::GeneratedImage {
            id,
            path,
            name,
            mime_type,
        } => {
            let image = MessagePart::Image {
                id: id.clone(),
                path: path.clone(),
                name: name.clone(),
                mime_type: mime_type.clone(),
            };
            if let Some(existing) = out.iter_mut().find(|p| p.id() == id) {
                *existing = image;
            } else {
                out.push(image);
            }
        }
        AgentEvent::Visual { id, path, title, caption } => {
            let visual = MessagePart::Visual {
                id: id.clone(),
                path: path.clone(),
                title: title.clone(),
                caption: caption.clone(),
            };
            if let Some(existing) = out.iter_mut().find(|p| p.id() == id) {
                *existing = visual;
            } else {
                out.push(visual);
            }
        }
        AgentEvent::ReasoningDelta { text } => {
            if text.is_empty() {
                return;
            }
            if let Some(MessagePart::Reasoning { text: tail, .. }) = out.last_mut() {
                tail.push_str(text);
            } else {
                let id = format!("r{}", out.len());
                out.push(MessagePart::Reasoning {
                    id,
                    text: text.clone(),
                });
            }
        }
        AgentEvent::ToolCall { id, call } => {
            if let Some((existing, suppressed)) = out.iter_mut().rev().find_map(|p| match p {
                MessagePart::Tool {
                    id: pid,
                    call: c,
                    resolved,
                    privacy_suppressed,
                    ..
                } if pid == id
                    && (!*resolved
                        || id == zeron_proto::LIVE_PLAN_TOOL_ID
                        // The Claude driver sends a loaded skill's call again with its file, after the call's result.
                        || (call.skill_path().is_some() && call.skill_name() == c.skill_name())) =>
                {
                    Some((c, privacy_suppressed))
                }
                _ => None,
            }) {
                if !*suppressed {
                    *existing = call.clone();
                }
            } else {
                out.push(MessagePart::Tool {
                    id: id.clone(),
                    call: call.clone(),
                    is_error: false,
                    resolved: false,
                    output: None,
                    diff: None,
                    output_ref: None,
                    output_bytes: None,
                    diff_ref: None,
                    diff_stats: None,
                    subagent_ref: None,
                    subagent_status: None,
                    subagent_tail: None,
                    html_render: None,
                    delegate_route: None,
                    preview_paths: Vec::new(),
                    exit_code: None,
                    output_truncated: false,
                    output_lines: None,
                    review: None,
                    chats: Vec::new(),
                    privacy_suppressed: false,
                    execution_key: None,
                    called_at_ms: None,
                    script: None,
                });
            }
        }
        AgentEvent::Handed {
            index,
            chat_id,
            title,
            message,
        } => {
            use zeron_proto::delegation::{DelegatingKind, delegating};
            for p in out.iter_mut().rev() {
                let MessagePart::Tool { call, chats, .. } = p else { continue };
                let Some((kind, requests)) = delegating(call) else { continue };
                let Some(request) = requests.get(*index) else { continue };
                let fits = (kind == DelegatingKind::Message) == *message
                    && (*message
                        || request.title.is_none()
                        || title.as_deref().is_some_and(|t| t.starts_with(request.title.as_deref().unwrap_or_default())))
                    && chats.get(*index).is_none_or(String::is_empty);
                if fits {
                    if chats.len() < requests.len() {
                        chats.resize(requests.len(), String::new());
                    }
                    chats[*index] = chat_id.clone();
                    break;
                }
            }
        }
        AgentEvent::ToolReviewed { id, review } => {
            if let Some(MessagePart::Tool { review: slot, .. }) = out
                .iter_mut()
                .rev()
                .find(|p| matches!(p, MessagePart::Tool { id: pid, .. } if pid == id))
            {
                *slot = Some(review.clone());
            }
        }
        AgentEvent::ToolScript { id, script } => {
            if let Some(MessagePart::Tool { script: slot, .. }) = out
                .iter_mut()
                .rev()
                .find(|p| matches!(p, MessagePart::Tool { id: pid, .. } if pid == id))
            {
                *slot = Some(script.clone());
            }
        }
        AgentEvent::ToolResult {
            id,
            is_error,
            output,
            diff,
            preview_paths,
            exit_code,
            ..
        } => {
            let target_idx = out
                .iter()
                .rposition(|p| {
                    matches!(
                        p,
                        MessagePart::Tool {
                            id: pid,
                            resolved: false,
                            ..
                        } if pid == id
                    )
                })
                .or_else(|| {
                    out.iter()
                        .rposition(|p| matches!(p, MessagePart::Tool { id: pid, .. } if pid == id))
                });
            if let Some(idx) = target_idx
                && let MessagePart::Tool {
                    call,
                    is_error: e,
                    resolved,
                    output: out_slot,
                    diff: diff_slot,
                    output_bytes,
                    diff_stats,
                    preview_paths: stored,
                    exit_code: exit_slot,
                    output_truncated,
                    output_lines,
                    chats,
                    privacy_suppressed,
                    ..
                } = &mut out[idx]
            {
                    if chats.is_empty()
                        && let Some(output) = output.as_deref()
                        && zeron_proto::delegation::delegating(call).is_some()
                    {
                        *chats = zeron_proto::delegation::result_chats(output);
                    }
                    *e = *is_error;
                    *resolved = true;
                    if let Some(summary) = output.as_deref() {
                        stamp_computer_summary(call, summary);
                    }
                    // Tool OUTPUTS never enter the doc (2026-08-10 product
                    // call: chips are one-liners — name + call info — like
                    // pre-output builds; the R2 sidecar is parked with them,
                    // docs/chat2-sync.md A2). Full text lives only in the
                    // host's run journal. Inline diffs die the same way:
                    // stats only, never text. `is_error` still folds so
                    // failed chips read as failed.
                    //
                    // The one exception (2026-11-03, user decision): a
                    // COMMAND's output keeps a short, redacted tail — its
                    // last 10 lines or 1 KB, whichever is less — with its
                    // exit code, so an opened Run row shows how it ended (a
                    // build's error, a test run's summary) the way a
                    // terminal would. Bounded per part, so a long session
                    // grows by at most ~1 KB per command; file reads,
                    // searches, fetches and MCP results stay out. The whole
                    // output stays in the host's run journal, never synced;
                    // a reader who expands it asks the host for it
                    // (`ReadToolOutput`, redacted the same way).
                    let is_delegating = zeron_proto::delegation::is_delegating_command(call);
                    let suppress = *privacy_suppressed || is_delegating;
                    let advice = output
                        .as_deref()
                        .filter(|_| zeron_proto::delegation::is_zeron_advisor(call))
                        .map(|text| {
                            cap_utf8_bytes(
                                &zeron_proto::redact::redact_command_output(text),
                                ADVICE_MAX_BYTES,
                            )
                        });
                    let tail = match (&*call, output.as_deref()) {
                        (ToolCall::Exec { command }, Some(output)) if !suppress && advice.is_none() => {
                            command_output_tail(command, output)
                        }
                        _ => None,
                    };
                    *exit_slot = if matches!(call, ToolCall::Exec { .. }) && !suppress {
                        *exit_code
                    } else {
                        None
                    };
                    match tail {
                        Some(tail) => {
                            *out_slot = Some(tail.text);
                            *output_bytes = Some(tail.bytes);
                            *output_truncated = tail.truncated;
                            *output_lines = tail.truncated.then_some(tail.lines);
                        }
                        None => {
                            *out_slot = advice;
                            *output_bytes = None;
                            *output_truncated = false;
                            *output_lines = None;
                        }
                    }
                    *diff_slot = None;
                    *diff_stats = diff.as_ref().map(|d| vec![diff_stat(d)]);
                    if !preview_paths.is_empty() {
                        *stored = preview_paths.clone();
                    }
            }
        }
        AgentEvent::InputRequested {
            request_id,
            questions,
        } => {
            let id = format!("in-{request_id}");
            if !out.iter().any(|p| p.id() == id) {
                out.push(MessagePart::Input {
                    id,
                    request_id: request_id.clone(),
                    questions: questions.clone(),
                    resolved: false,
                    answers: None,
                    asked_at_ms: None,
                    answered_at_ms: None,
                });
            }
        }
        AgentEvent::InputResolved {
            request_id,
            answers: given,
        } => {
            for p in out.iter_mut() {
                if let MessagePart::Input {
                    request_id: rid,
                    resolved,
                    answers,
                    ..
                } = p
                    && rid == request_id
                {
                    *resolved = true;
                    if given.is_some() {
                        answers.clone_from(given);
                    }
                }
            }
        }
        AgentEvent::Error { message } => {
            let id = format!("e{}", out.len());
            out.push(MessagePart::Error {
                id,
                message: cap_utf8_bytes(message, ERROR_MESSAGE_MAX_BYTES),
            });
        }
        AgentEvent::Done { error, .. } => {
            if let Some(message) = error {
                let id = format!("e{}", out.len());
                out.push(MessagePart::Error {
                    id,
                    message: cap_utf8_bytes(message, ERROR_MESSAGE_MAX_BYTES),
                });
            }
        }
        AgentEvent::Subagent {
            parent_tool_use_id,
            event,
        } => {
            let status = match event.as_ref() {
                AgentEvent::Done { status, .. } => Some(match status {
                    zeron_proto::DoneStatus::Errored => SubagentStatus::Failed,
                    zeron_proto::DoneStatus::Interrupted => SubagentStatus::Stopped,
                    zeron_proto::DoneStatus::Completed => SubagentStatus::Done,
                }),
                AgentEvent::UserMessage { .. } | AgentEvent::Steered { .. } => {
                    Some(SubagentStatus::Running)
                }
                _ => None,
            };
            for p in out.iter_mut() {
                if let MessagePart::Tool {
                    id,
                    call,
                    subagent_status,
                    ..
                } = p
                    && id == parent_tool_use_id
                    && call.is_subagent_spawn()
                {
                    match status {
                        Some(s) => *subagent_status = Some(s),
                        None if !matches!(
                            subagent_status,
                            Some(
                                SubagentStatus::Done
                                    | SubagentStatus::Failed
                                    | SubagentStatus::Stopped
                            )
                        ) =>
                        {
                            *subagent_status = Some(SubagentStatus::Running);
                        }
                        None => {}
                    }
                }
            }
        }
        // AvailableCommands feeds the engine's per-harness command cache, not
        // the transcript. UserMessage becomes its own doc ENTRY (the engine's
        // subagent sink writes it), never a part of the assistant message.
        // Compacted likewise becomes its own System ENTRY, written by the
        // engine's compaction sink.
        AgentEvent::AssistantMessageCompleted { .. }
        | AgentEvent::Usage { .. }
        | AgentEvent::PromptCache { .. }
        | AgentEvent::Cost { .. }
        | AgentEvent::PromptSuggestion { .. }
        | AgentEvent::UsageLimit { .. }
        | AgentEvent::Compacted { .. }
        | AgentEvent::Compacting { .. }
        | AgentEvent::BackgroundTasks { .. }
        | AgentEvent::PlanUsage { .. }
        | AgentEvent::ContextUsage { .. }
        | AgentEvent::AvailableCommands { .. }
        | AgentEvent::MemoryFolder { .. }
        | AgentEvent::Goal { .. }
        | AgentEvent::Anchor { .. }
        | AgentEvent::BranchPending { .. }
        | AgentEvent::SessionTombstoned {}
        | AgentEvent::UserMessage { .. } => {}
    }
}

pub fn apply_sidecar_refs(chat_id: &str, parts: &mut [MessagePart]) {
    for part in parts.iter_mut() {
        if let MessagePart::Tool {
            id,
            resolved: true,
            output_ref,
            output_bytes,
            diff_ref,
            diff_stats,
            ..
        } = part
        {
            if output_ref.is_none() && output_bytes.is_some() {
                *output_ref = Some(format!("{chat_id}/{id}"));
            }
            if diff_ref.is_none() && diff_stats.is_some() {
                *diff_ref = Some(format!("{chat_id}/{id}.diff"));
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SidecarPayload {
    pub part_id: String,
    pub output: Option<String>,
    pub diff: Option<ToolDiff>,
}

pub fn sidecar_payload(event: &AgentEvent) -> Option<SidecarPayload> {
    let AgentEvent::ToolResult {
        id, output, diff, ..
    } = event
    else {
        return None;
    };
    let output = output.clone().filter(|o| !o.trim().is_empty());
    if output.is_none() && diff.is_none() {
        return None;
    }
    Some(SidecarPayload {
        part_id: id.clone(),
        output,
        diff: diff.clone(),
    })
}

fn is_private_zeron_tool(tool: &str) -> bool {
    zeron_proto::delegation::is_withheld_cli_tool_name(tool)
        || zeron_proto::delegation::is_display_tool_name(tool)
        || tool == zeron_proto::ADVISOR_TOOL
}

const ADVISOR_QUESTION_MAX_BYTES: usize = 2 * 1024;
/// The advisor's answer is the one non-command output a chip shows whole (decided 2026-12-15).
const ADVICE_MAX_BYTES: usize = 8 * 1024;

/// The question an `advisor` call asked, over MCP, the compact bridge or the CLI.
fn advisor_badge(call: &ToolCall) -> Option<serde_json::Value> {
    let question = zeron_proto::delegation::advisor_question(call)?;
    Some(serde_json::json!({ "question": cap_utf8_bytes(&question, ADVISOR_QUESTION_MAX_BYTES) }))
}

/// Render-only privacy policy — strip heavy/sensitive tool inputs before a call enters the doc.
///
/// Keeps: command / path / pattern / url / query / todo items / server+tool names,
/// a subagent spawn's model/type (see [`spawn_badge`] — a couple of short
/// identifiers the chip names the child by), and whom a Zeron call delegates
/// to (see [`zeron_proto::delegation::badge`]: titles, agents and recipients,
/// never a prompt or a message).
/// Drops: WriteFile content, EditFile old/new strings, WebFetch prompt, Mcp/Unknown input
/// (but `respond_to_input`, a `tasks` plan call, `delegate_task`, `plan` and the thread and task tools keep the short ids [`zeron_badge`] lists, a search its terms,
/// and `ExitPlanMode` keeps its plan).
/// Full inputs remain only in the host's local run journal. Idempotent.
pub fn sanitize_tool_call(call: &ToolCall) -> ToolCall {
    if let Some((server, tool, _)) = zeron_proto::delegation::unwrap_compact_bridge(call) {
        let input = if server == "zeron" {
            zeron_proto::delegation::badge(call).or_else(|| advisor_badge(call))
        } else {
            None
        };
        return ToolCall::Mcp {
            server: cap_utf8_bytes(&server, TOOL_CALL_FIELD_MAX_BYTES),
            tool: cap_utf8_bytes(&tool, TOOL_CALL_FIELD_MAX_BYTES),
            input,
        };
    }

    match call {
        ToolCall::Exec { command } => match zeron_proto::delegation::parse_zeron_cli_command(command)
        {
            Some(zeron_proto::delegation::ZeronCliCommand::Direct(
                zeron_proto::delegation::ZeronCliInvocation::ToolCall { tool, .. },
            )) if is_private_zeron_tool(tool.as_str()) => ToolCall::Mcp {
                server: "zeron".into(),
                tool: cap_utf8_bytes(&tool, TOOL_CALL_FIELD_MAX_BYTES),
                input: zeron_proto::delegation::badge(call).or_else(|| advisor_badge(call)),
            },
            Some(zeron_proto::delegation::ZeronCliCommand::Embedded(invs))
                if invs.iter().any(|inv| {
                    matches!(
                        inv,
                        zeron_proto::delegation::ZeronCliInvocation::ToolCall { tool, .. }
                            if zeron_proto::delegation::is_withheld_cli_tool_name(tool.as_str())
                    )
                }) =>
            {
                let tool = invs
                    .iter()
                    .find_map(|inv| match inv {
                        zeron_proto::delegation::ZeronCliInvocation::ToolCall { tool, .. }
                            if zeron_proto::delegation::is_withheld_cli_tool_name(tool.as_str()) =>
                        {
                            Some(tool.as_str())
                        }
                        _ => None,
                    })
                    .unwrap_or("create_chat");
                ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: cap_utf8_bytes(tool, TOOL_CALL_FIELD_MAX_BYTES),
                    input: None,
                }
            }
            _ => ToolCall::Exec {
                command: cap_utf8_bytes(command, TOOL_CALL_FIELD_MAX_BYTES),
            },
        },
        ToolCall::ReadFile { path } => ToolCall::ReadFile {
            path: cap_utf8_bytes(path, TOOL_CALL_FIELD_MAX_BYTES),
        },
        ToolCall::WriteFile { path, .. } => ToolCall::WriteFile {
            path: cap_utf8_bytes(path, TOOL_CALL_FIELD_MAX_BYTES),
            content: None,
        },
        ToolCall::EditFile { path, .. } => ToolCall::EditFile {
            path: cap_utf8_bytes(path, TOOL_CALL_FIELD_MAX_BYTES),
            old_string: None,
            new_string: None,
        },
        ToolCall::ApplyPatch { path } => ToolCall::ApplyPatch {
            path: path
                .as_deref()
                .map(|p| cap_utf8_bytes(p, TOOL_CALL_FIELD_MAX_BYTES)),
        },
        ToolCall::Search { pattern, path } => ToolCall::Search {
            pattern: cap_utf8_bytes(pattern, TOOL_CALL_FIELD_MAX_BYTES),
            path: path
                .as_deref()
                .map(|p| cap_utf8_bytes(p, TOOL_CALL_FIELD_MAX_BYTES)),
        },
        ToolCall::Glob { pattern } => ToolCall::Glob {
            pattern: cap_utf8_bytes(pattern, TOOL_CALL_FIELD_MAX_BYTES),
        },
        ToolCall::WebFetch { url, .. } => ToolCall::WebFetch {
            url: cap_utf8_bytes(url, TOOL_CALL_FIELD_MAX_BYTES),
            prompt: None,
        },
        ToolCall::WebSearch { query } => ToolCall::WebSearch {
            query: cap_utf8_bytes(query, TOOL_CALL_FIELD_MAX_BYTES),
        },
        ToolCall::Todo { items } => ToolCall::Todo {
            items: items
                .iter()
                .take(TOOL_TODO_MAX_ITEMS)
                .map(|item| zeron_proto::TodoItem {
                    text: cap_utf8_bytes(&item.text, TOOL_TODO_TEXT_MAX_BYTES),
                    done: item.done,
                    status: item.status,
                })
                .collect(),
        },
        ToolCall::Mcp { server, tool, .. } => ToolCall::Mcp {
            server: cap_utf8_bytes(server, TOOL_CALL_FIELD_MAX_BYTES),
            tool: cap_utf8_bytes(tool, TOOL_CALL_FIELD_MAX_BYTES),
            input: spawn_badge(call)
                .or_else(|| computer_badge(call))
                .or_else(|| zeron_badge(call))
                .or_else(|| advisor_badge(call))
                .or_else(|| zeron_proto::delegation::badge(call)),
        },
        ToolCall::Unknown { name, .. } => ToolCall::Unknown {
            name: cap_utf8_bytes(name, TOOL_CALL_FIELD_MAX_BYTES),
            input: spawn_badge(call)
                .or_else(|| send_badge(call))
                .or_else(|| skill_badge(call))
                .or_else(|| plan_badge(call))
                .or_else(|| zeron_badge(call))
                .or_else(|| advisor_badge(call))
                .or_else(|| zeron_proto::delegation::badge(call)),
        },
    }
}

fn browser_badge(input: &serde_json::Map<String, serde_json::Value>) -> Option<serde_json::Value> {
    use zeron_proto::computer::presentation::{zeron_browser_safe_label, zeron_browser_safe_url};
    let mut kept = serde_json::Map::new();
    if let Some(action) = input.get("action").and_then(|a| a.as_str()) {
        let action: String = action
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(32)
            .collect();
        kept.insert("action".into(), action.into());
    }
    if let Some(label) = zeron_browser_safe_label(input) {
        kept.insert("label".into(), label.into());
    }
    if let Some(url) = input
        .get("url")
        .and_then(|u| u.as_str())
        .and_then(zeron_browser_safe_url)
    {
        kept.insert("url".into(), url.into());
    }
    if let Some(dy) = input.get("delta_y").and_then(|d| d.as_f64()) {
        kept.insert("delta_y".into(), dy.signum().into());
    }
    (!kept.is_empty()).then_some(serde_json::Value::Object(kept))
}

const SEARCH_TERMS_CHARS: usize = 120;

fn zeron_badge(call: &ToolCall) -> Option<serde_json::Value> {
    let (tool, input) = match call {
        ToolCall::Mcp {
            server,
            tool,
            input,
        } if server == "zeron" => (tool.as_str(), input.as_ref()?),
        ToolCall::Unknown { name, input } => (
            zeron_proto::tools::own_tool(name).unwrap_or(name),
            input.as_ref()?,
        ),
        _ => return None,
    };
    if zeron_proto::tools::renamed(tool) == zeron_proto::tools::BROWSER_TOOL {
        return browser_badge(input.as_object()?);
    }
    let keys: &[&str] = match tool {
        "respond_to_input" => &["threadId", "requestId"],
        "tasks" if input.get("action").and_then(|a| a.as_str()) == Some("plan") => {
            &["action", "taskId"]
        }
        "delegate_task" => &["title", "stepId"],
        "plan" => &["action", "stepId", "state"],
        "read_thread" | "send_message_to_thread" | "search_threads" => &["threadId"],
        "task_cancel" => &["taskId"],
        "task_status" => &["taskId", "task"],
        "cancel_task" | "resume_task" => &["task"],
        "report_progress" => &["note"],
        "run_on_device" => &["device", "command", "commandId"],
        _ => return None,
    };
    let mut kept: serde_json::Map<String, serde_json::Value> = keys
        .iter()
        .filter_map(|key| {
            let value = input.get(key)?.as_str()?.trim();
            let value = cap_utf8_bytes(value, TOOL_CALL_FIELD_MAX_BYTES);
            (!value.is_empty()).then(|| ((*key).to_owned(), serde_json::Value::from(value)))
        })
        .collect();
    if tool == "run_on_device" {
        for flag in ["wake", "stop"] {
            if input.get(flag).and_then(|set| set.as_bool()) == Some(true) {
                kept.insert(flag.to_owned(), true.into());
            }
        }
    }
    if tool == "search_threads" {
        let joined = match input.get("terms") {
            Some(serde_json::Value::Array(terms)) => terms
                .iter()
                .filter_map(|term| term.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Some(serde_json::Value::String(kept)) => kept.clone(),
            _ => String::new(),
        };
        if !joined.is_empty() {
            let mut shown: String = joined.chars().take(SEARCH_TERMS_CHARS).collect();
            if shown.len() < joined.len() {
                shown.push('…');
            }
            kept.insert("terms".to_owned(), serde_json::Value::from(shown));
        }
    }
    if tool == "plan" {
        let steps = input
            .get("steps")
            .and_then(|s| s.as_array())
            .map(|s| s.len() as u64);
        if let Some(n) = steps.or_else(|| input.get("stepCount")?.as_u64()) {
            kept.insert("stepCount".to_owned(), serde_json::Value::from(n));
        }
    }
    (!kept.is_empty()).then_some(serde_json::Value::Object(kept))
}

const PLAN_BADGE_MAX_CHARS: usize = 4000;

/// The plan card is the only place the person reads Claude's plan before approving it.
fn plan_badge(call: &ToolCall) -> Option<serde_json::Value> {
    let ToolCall::Unknown { name, input } = call else {
        return None;
    };
    if name != "ExitPlanMode" {
        return None;
    }
    let plan: String = input
        .as_ref()?
        .get("plan")?
        .as_str()?
        .chars()
        .take(PLAN_BADGE_MAX_CHARS)
        .collect();
    Some(serde_json::json!({ "plan": plan }))
}

/// A `Skill` call keeps the skill's name and file for its chip; its `args`
/// stay in the journal like a spawn's prompt.
fn skill_badge(call: &ToolCall) -> Option<serde_json::Value> {
    let skill = call.skill_name()?;
    Some(match call.skill_path() {
        Some(path) => serde_json::json!({ "skill": skill, "path": path }),
        None => serde_json::json!({ "skill": skill }),
    })
}

fn send_badge(call: &ToolCall) -> Option<serde_json::Value> {
    let ToolCall::Unknown { name, input: Some(input) } = call else {
        return None;
    };
    if name != "SendMessage" {
        return None;
    }
    let (key, to) = ["to", "recipient"].into_iter().find_map(|key| {
        let to = input.get(key)?.as_str()?.trim();
        (!to.is_empty()).then_some((key, to))
    })?;
    Some(serde_json::json!({ key: to }))
}

/// The only slice of a tool input allowed into the doc: a subagent spawn's
/// [`SUBAGENT_INPUT_KEEP`] keys, so the chip can say WHICH model the child
/// runs on (`Agent · haiku`) without the reader opening the subagent tab.
///
/// Everything else — the prompt above all — stays in the host's run journal,
/// so this stays a whitelist of short identifiers rather than a size cap.
/// `None` for anything that is not a spawn, and for a spawn that named
/// neither, which keeps it idempotent: re-sanitizing a sanitized call is a
/// fixpoint (the kept keys are themselves kept).
fn spawn_badge(call: &ToolCall) -> Option<serde_json::Value> {
    if !call.is_subagent_spawn() {
        return None;
    }
    let input = match call {
        ToolCall::Unknown { input, .. } | ToolCall::Mcp { input, .. } => input.as_ref()?,
        _ => return None,
    };
    let mut kept: serde_json::Map<String, serde_json::Value> = SUBAGENT_INPUT_KEEP
        .iter()
        .filter_map(|key| {
            let value = input.get(key)?.as_str()?.trim();
            (!value.is_empty()).then(|| {
                (
                    (*key).to_owned(),
                    serde_json::Value::from(cap_utf8_bytes(value, TOOL_TODO_TEXT_MAX_BYTES)),
                )
            })
        })
        .collect();
    if input
        .get("run_in_background")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        kept.insert("run_in_background".into(), true.into());
    }
    (!kept.is_empty()).then(|| serde_json::Value::Object(kept))
}

const COMPUTER_TITLE_MAX_CHARS: usize = 80;

fn is_zeron_computer_script(call: &ToolCall) -> bool {
    matches!(call, ToolCall::Mcp { server, tool, .. } if server == "zeron" && tool == "computer")
}

fn computer_badge(call: &ToolCall) -> Option<serde_json::Value> {
    if !is_zeron_computer_script(call) {
        return None;
    }
    let ToolCall::Mcp {
        input: Some(input), ..
    } = call
    else {
        return None;
    };
    let mut kept = serde_json::Map::new();
    if let Some(title) = input.get("title").and_then(serde_json::Value::as_str) {
        let title: String = title
            .trim()
            .chars()
            .take(COMPUTER_TITLE_MAX_CHARS)
            .collect();
        if !title.is_empty() {
            kept.insert("title".into(), title.into());
        }
    }
    if let Some(app) = input.get("app").and_then(serde_json::Value::as_str) {
        kept.insert("app".into(), app.into());
    }
    if let Some(actions) = input.get("actions").and_then(storable_actions) {
        kept.insert("actions".into(), actions);
    }
    (!kept.is_empty()).then(|| serde_json::Value::Object(kept))
}

fn storable_actions(actions: &serde_json::Value) -> Option<serde_json::Value> {
    let mut actions = actions.as_array()?.clone();
    for action in actions
        .iter_mut()
        .filter_map(serde_json::Value::as_object_mut)
    {
        let tool = action
            .get("tool")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !zeron_proto::computer::presentation::computer_action_keeps_detail(tool) {
            action.remove("detail");
        }
    }
    Some(actions.into())
}

fn stamp_computer_summary(call: &mut ToolCall, output: &str) {
    if !is_zeron_computer_script(call) {
        return;
    }
    let Some(line) = output.lines().find(|line| !line.trim().is_empty()) else {
        return;
    };
    if line.chars().count() > TOOL_OUTPUT_SUMMARY_MAX {
        return;
    }
    let Ok(serde_json::Value::Object(summary)) = serde_json::from_str(line.trim()) else {
        return;
    };
    let ToolCall::Mcp { input, .. } = call else {
        return;
    };
    let fields = input.get_or_insert_with(|| serde_json::Value::Object(Default::default()));
    let Some(fields) = fields.as_object_mut() else {
        return;
    };
    if let Some(app) = summary.get("appName").and_then(serde_json::Value::as_str) {
        fields.insert("app".into(), app.into());
    }
    if let Some(actions) = summary.get("actions").and_then(storable_actions) {
        fields.insert("actions".into(), actions);
    }
}

/// Deterministic continuation id: `"{root}#c{n}"`.
pub fn continuation_id(root: &str, index: usize) -> String {
    format!("{root}#c{index}")
}

pub fn split_parts(parts: &[MessagePart]) -> Vec<Vec<MessagePart>> {
    let mut chunks: Vec<Vec<MessagePart>> = vec![Vec::new()];
    let mut current_bytes = 0usize;

    let push_part = |chunks: &mut Vec<Vec<MessagePart>>, current: &mut usize, part: MessagePart| {
        let len = part.byte_len();
        if *current > 0 && *current + len > MSG_INLINE_MAX {
            chunks.push(Vec::new());
            *current = 0;
        }
        *current += len;
        chunks.last_mut().unwrap().push(part);
    };

    for part in parts {
        let (id, text, reasoning) = match part {
            MessagePart::Text { id, text } if text.len() > MSG_INLINE_MAX => (id, text, false),
            MessagePart::Reasoning { id, text } if text.len() > MSG_INLINE_MAX => (id, text, true),
            other => {
                push_part(&mut chunks, &mut current_bytes, other.clone());
                continue;
            }
        };
        let mut start = 0usize;
        let mut piece = 0usize;
        while start < text.len() {
            let mut end = (start + MSG_INLINE_MAX).min(text.len());
            while end < text.len() && !text.is_char_boundary(end) {
                end -= 1;
            }
            if end <= start {
                end = text.len();
            }
            let sub_id = if piece == 0 {
                id.clone()
            } else {
                format!("{id}~{piece}")
            };
            let body = text[start..end].to_string();
            let sub = if reasoning {
                MessagePart::Reasoning {
                    id: sub_id,
                    text: body,
                }
            } else {
                MessagePart::Text {
                    id: sub_id,
                    text: body,
                }
            };
            push_part(&mut chunks, &mut current_bytes, sub);
            start = end;
            piece += 1;
        }
    }
    chunks
}

pub fn join_continuations(entries: Vec<Vec<MessagePart>>) -> Vec<MessagePart> {
    entries.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_folds_onto_its_call_and_a_later_one_replaces_it() {
        use zeron_proto::ToolReviewStatus;
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "c1".into(),
                call: ToolCall::Exec {
                    command: "rm -rf x".into(),
                },
            },
        );
        let review = |status| AgentEvent::ToolReviewed {
            id: "c1".into(),
            review: ToolReview {
                status,
                risk: Some("high".into()),
                reason: Some("outside the workspace".into()),
            },
        };
        fold_event_into_parts(&mut parts, &review(ToolReviewStatus::Reviewing));
        fold_event_into_parts(&mut parts, &review(ToolReviewStatus::Denied));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolReviewed {
                id: "elsewhere".into(),
                review: ToolReview {
                    status: ToolReviewStatus::Approved,
                    risk: None,
                    reason: None,
                },
            },
        );
        match &parts[..] {
            [
                MessagePart::Tool {
                    review: Some(r), ..
                },
            ] => {
                assert_eq!(r.status, ToolReviewStatus::Denied);
                assert_eq!(r.reason.as_deref(), Some("outside the workspace"));
            }
            other => panic!("{other:?}"),
        }
    }

    fn text_delta(s: &str) -> AgentEvent {
        AgentEvent::TextDelta { text: s.into() }
    }

    #[test]
    fn a_compaction_record_keeps_its_focus_and_reads_without_one() {
        let asked = CompactionRecord {
            pre_tokens: Some(180_000),
            focus: Some("the refund flow".into()),
            ..Default::default()
        };
        let json = serde_json::to_value(&asked).unwrap();
        assert_eq!(json["focus"], "the refund flow");
        assert_eq!(
            serde_json::from_value::<CompactionRecord>(json).unwrap(),
            asked
        );
        let old: CompactionRecord =
            serde_json::from_value(serde_json::json!({ "preTokens": 1, "carried": "x" })).unwrap();
        assert_eq!(old.focus, None);
        assert!(serde_json::to_value(&old).unwrap().get("focus").is_none());
    }

    #[test]
    fn reasoning_deltas_fold_into_their_own_part() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ReasoningDelta {
                text: "let me ".into(),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ReasoningDelta {
                text: "think".into(),
            },
        );
        fold_event_into_parts(&mut parts, &AgentEvent::ReasoningDelta { text: "".into() });
        assert_eq!(parts.len(), 1);
        assert_eq!(
            parts[0],
            MessagePart::Reasoning {
                id: "r0".into(),
                text: "let me think".into()
            }
        );
        fold_event_into_parts(&mut parts, &text_delta("Answer"));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ReasoningDelta {
                text: "more".into(),
            },
        );
        assert_eq!(parts.len(), 3);
        assert!(matches!(
            &parts[2],
            MessagePart::Reasoning { id, text } if id == "r2" && text == "more"
        ));
    }

    #[test]
    fn input_resolution_records_what_the_run_received() {
        let asked = |id: &str| AgentEvent::InputRequested {
            request_id: id.into(),
            questions: vec![],
        };
        let picked = vec![UserInputAnswer {
            question_id: "q".into(),
            labels: vec!["B".into()],
            note: None,
        }];
        let mut parts = Vec::new();
        for id in ["answered", "closed", "legacy"] {
            fold_event_into_parts(&mut parts, &asked(id));
        }
        assert!(matches!(
            &parts[0],
            MessagePart::Input { answers: None, .. }
        ));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::InputResolved {
                request_id: "answered".into(),
                answers: Some(picked.clone()),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::InputResolved {
                request_id: "closed".into(),
                answers: Some(vec![]),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::InputResolved {
                request_id: "legacy".into(),
                answers: None,
            },
        );
        let recorded: Vec<_> = parts
            .iter()
            .map(|p| match p {
                MessagePart::Input {
                    resolved, answers, ..
                } => (*resolved, answers.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            recorded,
            vec![(true, Some(picked)), (true, Some(vec![])), (true, None)]
        );
        let bare = MessagePart::Input {
            id: "i".into(),
            request_id: "i".into(),
            questions: vec![],
            resolved: true,
            answers: None,
            asked_at_ms: None,
            answered_at_ms: None,
        };
        assert!(parts[0].byte_len() > bare.byte_len());
    }

    #[test]
    fn oversized_reasoning_splits_like_text() {
        let big = "x".repeat(MSG_INLINE_MAX + 10);
        let parts = vec![MessagePart::Reasoning {
            id: "r0".into(),
            text: big,
        }];
        let chunks = split_parts(&parts);
        let flat = join_continuations(chunks);
        assert!(flat.len() >= 2, "{}", flat.len());
        assert!(
            flat.iter()
                .all(|p| matches!(p, MessagePart::Reasoning { .. }))
        );
        assert!(flat.iter().all(|p| p.byte_len() <= MSG_INLINE_MAX));
        assert_eq!(flat[1].id(), "r0~1");
    }

    #[test]
    fn generated_image_fold_is_ordered_atomic_and_idempotent() {
        let mut parts = vec![];
        fold_event_into_parts(&mut parts, &text_delta("before"));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "i".into(),
                call: ToolCall::Unknown {
                    name: "Generate image".into(),
                    input: None,
                },
            },
        );
        let event = AgentEvent::GeneratedImage {
            id: "i:image".into(),
            path: "/uploads/i.png".into(),
            name: "generated.png".into(),
            mime_type: "image/png".into(),
        };
        fold_event_into_parts(&mut parts, &event);
        fold_event_into_parts(&mut parts, &text_delta("after"));
        fold_event_into_parts(&mut parts, &event);
        assert_eq!(parts.len(), 4);
        assert!(matches!(&parts[2], MessagePart::Image { id, .. } if id == "i:image"));
        assert_eq!(join_continuations(split_parts(&parts)), parts);
    }

    #[test]
    fn text_deltas_merge_until_broken_by_tool() {
        let mut parts = Vec::new();
        fold_event_into_parts(&mut parts, &text_delta("Hello "));
        fold_event_into_parts(&mut parts, &text_delta("world"));
        assert_eq!(parts.len(), 1);
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "tool-1".into(),
                call: ToolCall::Exec {
                    command: "ls".into(),
                },
            },
        );
        fold_event_into_parts(&mut parts, &text_delta("after"));
        assert_eq!(parts.len(), 3);
        match &parts[2] {
            MessagePart::Text { text, .. } => assert_eq!(text, "after"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn session_started_resets_accumulator() {
        let mut parts = Vec::new();
        fold_event_into_parts(&mut parts, &text_delta("junk"));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::SessionStarted {
                harness: zeron_proto::HarnessId::Mock,
                model: "m".into(),
                tools: vec![],
                cwd: "/".into(),
                session_id: "s".into(),
                assistant_message_id: "a".into(),
            },
        );
        assert!(parts.is_empty());
    }

    #[test]
    fn tool_call_refresh_is_idempotent() {
        let call = AgentEvent::ToolCall {
            id: "t".into(),
            call: ToolCall::Exec {
                command: "ls".into(),
            },
        };
        let mut once = Vec::new();
        fold_event_into_parts(&mut once, &call);
        let mut twice = once.clone();
        fold_event_into_parts(&mut twice, &call);
        assert_eq!(once, twice);
    }

    #[test]
    fn tool_result_marks_resolution() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t".into(),
                call: ToolCall::Exec {
                    command: "ls".into(),
                },
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t".into(),
                is_error: true,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                is_error, resolved, ..
            } => {
                assert!(*is_error);
                assert!(*resolved);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn reusing_completed_tool_id_within_segment_creates_distinct_part() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t1".into(),
                call: ToolCall::Exec {
                    command: "echo first".into(),
                },
            },
        );
        if let MessagePart::Tool { execution_key, .. } = &mut parts[0] {
            *execution_key = Some("exec-key-1".into());
        }
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: Some("OUT_ONE".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t1".into(),
                call: ToolCall::Exec {
                    command: "echo second".into(),
                },
            },
        );
        assert_eq!(parts.len(), 2);
        if let MessagePart::Tool { execution_key, .. } = &mut parts[1] {
            assert!(execution_key.is_none());
            *execution_key = Some("exec-key-2".into());
        }
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: Some("OUT_TWO".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        assert!(matches!(
            &parts[0],
            MessagePart::Tool {
                call: ToolCall::Exec { command },
                output: Some(out),
                execution_key: Some(k),
                ..
            } if command == "echo first" && out.contains("OUT_ONE") && k == "exec-key-1"
        ));
        assert!(matches!(
            &parts[1],
            MessagePart::Tool {
                call: ToolCall::Exec { command },
                output: Some(out),
                execution_key: Some(k),
                ..
            } if command == "echo second" && out.contains("OUT_TWO") && k == "exec-key-2"
        ));
        let skill = |input: serde_json::Value| AgentEvent::ToolCall {
            id: "s1".into(),
            call: ToolCall::Unknown {
                name: "Skill".into(),
                input: Some(input),
            },
        };
        fold_event_into_parts(&mut parts, &skill(serde_json::json!({ "skill": "coach" })));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "s1".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        fold_event_into_parts(
            &mut parts,
            &skill(serde_json::json!({ "skill": "coach", "path": "/h/skills/coach/SKILL.md" })),
        );
        assert_eq!(
            parts.len(),
            3,
            "a loaded skill's file lands on its call, though its result came first"
        );
        assert!(matches!(
            &parts[2],
            MessagePart::Tool { call, resolved: true, .. }
                if call.skill_path() == Some("/h/skills/coach/SKILL.md")
        ));
    }

    #[test]
    fn tool_result_preview_paths_stick_and_an_empty_result_does_not_wipe_them() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t".into(),
                call: ToolCall::ReadFile {
                    path: "/tmp/shots/1.png".into(),
                },
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                exit_code: None,
                id: "t".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: vec!["/uploads/abc-image.png".into()],
                image_payloads: Vec::new(),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                exit_code: None,
                id: "t".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                preview_paths,
                resolved,
                ..
            } => {
                assert!(*resolved);
                assert_eq!(preview_paths, &vec!["/uploads/abc-image.png".to_string()]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn sanitize_strips_heavy_inputs_and_is_idempotent() {
        let call = ToolCall::WriteFile {
            path: "/x".into(),
            content: Some("secret".into()),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::WriteFile {
                path: "/x".into(),
                content: None
            }
        );
        assert_eq!(sanitize_tool_call(&clean), clean);
    }

    #[test]
    fn sanitize_keeps_a_plans_text_for_its_card() {
        let call = ToolCall::Unknown {
            name: "ExitPlanMode".into(),
            input: Some(serde_json::json!({ "plan": "1. Audit\n2. Ship", "extra": "x" })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Unknown {
                name: "ExitPlanMode".into(),
                input: Some(serde_json::json!({ "plan": "1. Audit\n2. Ship" })),
            }
        );
        assert_eq!(sanitize_tool_call(&clean), clean);
    }

    #[test]
    fn sanitize_caps_oversized_exec_commands_and_error_messages_idempotently() {
        let giant_command = format!("python3 -c '{}'", "x".repeat(2 * 1024 * 1024));
        let clean = sanitize_tool_call(&ToolCall::Exec {
            command: giant_command,
        });
        let ToolCall::Exec { command } = &clean else {
            panic!("expected Exec");
        };
        assert!(command.len() <= TOOL_CALL_FIELD_MAX_BYTES);
        assert!(command.ends_with('…'));
        assert_eq!(sanitize_tool_call(&clean), clean);

        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Error {
                message: "e".repeat(2 * 1024 * 1024),
            },
        );
        let MessagePart::Error { message, .. } = &parts[0] else {
            panic!("expected Error");
        };
        assert!(message.len() <= ERROR_MESSAGE_MAX_BYTES);
        assert!(message.ends_with('…'));
    }

    /// A spawn keeps the two short identifiers its chip names the child by and
    /// drops the prompt — the whole point of the whitelist. Still a fixpoint.
    #[test]
    fn sanitize_keeps_a_spawns_model_and_drops_its_prompt() {
        let call = ToolCall::Unknown {
            name: "Agent: Explore theme system".into(),
            input: Some(serde_json::json!({
                "description": "Explore theme system",
                "subagent_type": "Explore",
                "model": "haiku",
                "effort": "high",
                "run_in_background": true,
                "prompt": "a very long private prompt",
            })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Unknown {
                name: "Agent: Explore theme system".into(),
                input: Some(serde_json::json!({
                    "model": "haiku",
                    "subagent_type": "Explore",
                    "effort": "high",
                    "run_in_background": true,
                })),
            }
        );
        assert_eq!(clean.subagent_model(), Some("haiku"));
        assert_eq!(clean.subagent_reasoning(), Some(zeron_proto::ReasoningLevel::High));
        assert_eq!(sanitize_tool_call(&clean), clean);
    }

    #[test]
    fn sanitize_keeps_a_plan_calls_task_and_the_short_ids_zeron_rows_name() {
        let plan = ToolCall::Unknown {
            name: "mcp__zeron__tasks".into(),
            input: Some(serde_json::json!({
                "action": "plan", "taskId": "t1", "steps": [{ "title": "secret" }],
            })),
        };
        let kept = sanitize_tool_call(&plan);
        assert_eq!(
            kept,
            ToolCall::Unknown {
                name: "mcp__zeron__tasks".into(),
                input: Some(serde_json::json!({ "action": "plan", "taskId": "t1" })),
            }
        );
        assert_eq!(sanitize_tool_call(&kept), kept);
        let update = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "tasks".into(),
            input: Some(serde_json::json!({ "action": "update", "taskId": "t1" })),
        };
        assert!(matches!(
            sanitize_tool_call(&update),
            ToolCall::Mcp { input: None, .. }
        ));
        let delegate = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "delegate_task".into(),
            input: Some(serde_json::json!({ "task": "the whole prompt", "title": "Audit" })),
        };
        assert!(matches!(
            sanitize_tool_call(&delegate),
            ToolCall::Mcp { input: Some(input), .. } if input == serde_json::json!({ "title": "Audit" })
        ));
        let step = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "delegate_task".into(),
            input: Some(
                serde_json::json!({ "task": "the whole prompt", "title": "Audit", "stepId": "s3" }),
            ),
        };
        assert!(matches!(
            sanitize_tool_call(&step),
            ToolCall::Mcp { input: Some(input), .. } if input == serde_json::json!({ "title": "Audit", "stepId": "s3" })
        ));
        for (tool, input, kept) in [
            (
                "plan",
                serde_json::json!({ "action": "step", "stepId": "s2", "state": "done" }),
                serde_json::json!({ "action": "step", "stepId": "s2", "state": "done" }),
            ),
            (
                "read_thread",
                serde_json::json!({ "threadId": "th1", "limit": 50 }),
                serde_json::json!({ "threadId": "th1" }),
            ),
            (
                "search_threads",
                serde_json::json!({ "terms": ["tCL", "x".repeat(200)], "limit": 5 }),
                serde_json::json!({ "terms": format!("tCL, {}…", "x".repeat(115)) }),
            ),
            (
                "send_message_to_thread",
                serde_json::json!({ "threadId": "th1", "text": "secret" }),
                serde_json::json!({ "threadId": "th1" }),
            ),
            (
                "task_cancel",
                serde_json::json!({ "taskId": "t1", "reason": "secret" }),
                serde_json::json!({ "taskId": "t1" }),
            ),
            (
                "task_status",
                serde_json::json!({ "taskId": "t1" }),
                serde_json::json!({ "taskId": "t1" }),
            ),
            (
                "cancel_task",
                serde_json::json!({ "task": "t1", "reason": "secret" }),
                serde_json::json!({ "task": "t1" }),
            ),
            (
                "report_progress",
                serde_json::json!({ "note": "halfway", "wake": true }),
                serde_json::json!({ "note": "halfway" }),
            ),
        ] {
            let call = ToolCall::Mcp {
                server: "zeron".into(),
                tool: tool.into(),
                input: Some(input),
            };
            let clean = sanitize_tool_call(&call);
            assert!(
                matches!(&clean, ToolCall::Mcp { input: Some(input), .. } if *input == kept),
                "{tool}"
            );
            assert_eq!(sanitize_tool_call(&clean), clean, "{tool}");
        }
        let write = serde_json::json!({ "action": "write", "overview": "secret", "steps": [{ "title": "secret" }] });
        let lead = ToolCall::Unknown {
            name: "mcp__zeron__plan".into(),
            input: Some(write.clone()),
        };
        let kept = sanitize_tool_call(&lead);
        assert_eq!(
            kept,
            ToolCall::Unknown {
                name: "mcp__zeron__plan".into(),
                input: Some(serde_json::json!({ "action": "write", "stepCount": 1 })),
            }
        );
        assert_eq!(sanitize_tool_call(&kept), kept);
        assert!(matches!(
            sanitize_tool_call(&ToolCall::Mcp { server: "zeron".into(), tool: "plan".into(), input: Some(write) }),
            ToolCall::Mcp { input: Some(input), .. } if input == serde_json::json!({ "action": "write", "stepCount": 1 })
        ));
        let call = ToolCall::Unknown {
            name: "SendMessage".into(),
            input: Some(serde_json::json!({
                "content": "Change of plan: reply with the word BETA instead …",
                "message": "Change of plan: reply with the word BETA instead of ALPHA.",
                "recipient": "a989ca34b4c8bca29",
                "recipient_kind": "agent",
                "summary": "Relay change: reply BETA instead of ALPHA",
                "to": "a989ca34b4c8bca29",
                "type": "message",
            })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Unknown {
                name: "SendMessage".into(),
                input: Some(serde_json::json!({ "to": "a989ca34b4c8bca29" })),
            }
        );
        assert_eq!(sanitize_tool_call(&clean), clean);
        let recipient = sanitize_tool_call(&ToolCall::Unknown {
            name: "SendMessage".into(),
            input: Some(serde_json::json!({ "recipient": "a1", "message": "hi" })),
        });
        assert_eq!(
            recipient,
            ToolCall::Unknown {
                name: "SendMessage".into(),
                input: Some(serde_json::json!({ "recipient": "a1" })),
            }
        );
        assert_eq!(sanitize_tool_call(&recipient), recipient);
    }

    #[test]
    fn sanitize_keeps_which_question_a_respond_to_input_answered_but_not_the_answer() {
        let call = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "respond_to_input".into(),
            input: Some(serde_json::json!({
                "threadId": "step-1", "requestId": "r-1",
                "answers": [{ "questionId": "q1", "labels": ["my private reason"] }],
            })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Mcp {
                server: "zeron".into(),
                tool: "respond_to_input".into(),
                input: Some(serde_json::json!({ "threadId": "step-1", "requestId": "r-1" })),
            }
        );
        assert_eq!(sanitize_tool_call(&clean), clean);
        let foreign = ToolCall::Mcp {
            server: "other".into(),
            tool: "respond_to_input".into(),
            input: Some(serde_json::json!({ "threadId": "step-1" })),
        };
        assert!(matches!(
            sanitize_tool_call(&foreign),
            ToolCall::Mcp { input: None, .. }
        ));
    }

    /// An ordinary tool's input still goes, even when it happens to carry a
    /// `model` argument — the badge is gated on the spawn genus, not the key.
    #[test]
    fn sanitize_still_strips_a_non_spawn_carrying_a_model_argument() {
        let call = ToolCall::Unknown {
            name: "SomeTool".into(),
            input: Some(serde_json::json!({ "model": "haiku", "prompt": "secret" })),
        };
        assert_eq!(
            sanitize_tool_call(&call),
            ToolCall::Unknown {
                name: "SomeTool".into(),
                input: None,
            }
        );
    }

    #[test]
    fn sanitize_drops_a_spawn_input_that_names_nothing_worth_keeping() {
        let call = ToolCall::Unknown {
            name: "Agent".into(),
            input: Some(serde_json::json!({ "prompt": "secret", "model": "  " })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Unknown {
                name: "Agent".into(),
                input: None,
            }
        );
        assert_eq!(clean.subagent_model(), None);
    }

    #[test]
    fn sanitize_keeps_a_skills_name_and_drops_its_args() {
        let call = ToolCall::Unknown {
            name: "Skill".into(),
            input: Some(serde_json::json!({ "skill": "maestro-bundle", "args": "secret" })),
        };
        let clean = sanitize_tool_call(&call);
        assert_eq!(
            clean,
            ToolCall::Unknown {
                name: "Skill".into(),
                input: Some(serde_json::json!({ "skill": "maestro-bundle" })),
            }
        );
        assert_eq!(sanitize_tool_call(&clean), clean);
    }

    #[test]
    fn split_and_join_round_trip() {
        let big = "x".repeat(MSG_INLINE_MAX * 2 + 100);
        let parts = vec![
            MessagePart::Text {
                id: "t0".into(),
                text: big.clone(),
            },
            MessagePart::Tool {
                id: "tool-1".into(),
                call: ToolCall::Exec {
                    command: "ls".into(),
                },
                is_error: false,
                resolved: true,
                output: None,
                diff: None,
                output_ref: None,
                output_bytes: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: None,
                delegate_route: None,
                preview_paths: Vec::new(),
                exit_code: None,
                output_truncated: false,
                output_lines: None,
                review: None,
                chats: Vec::new(),
                privacy_suppressed: false,
                execution_key: None,
                called_at_ms: None,
                script: None,
            },
        ];
        let chunks = split_parts(&parts);
        assert!(
            chunks.len() >= 3,
            "expected >=3 chunks, got {}",
            chunks.len()
        );
        for chunk in &chunks {
            let bytes: usize = chunk.iter().map(|p| p.byte_len()).sum();
            assert!(bytes <= MSG_INLINE_MAX, "chunk over cap: {bytes}");
        }
        let joined = join_continuations(chunks);
        let text: String = joined
            .iter()
            .filter_map(|p| match p {
                MessagePart::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, big);
        assert!(matches!(joined.last().unwrap(), MessagePart::Tool { .. }));
    }

    #[test]
    fn continuation_ids_are_deterministic() {
        assert_eq!(continuation_id("m1", 1), "m1#c1");
    }

    #[test]
    fn summarize_inlines_small_outputs_and_marks_big_cuts() {
        assert_eq!(summarize_tool_output(""), None);
        assert_eq!(summarize_tool_output("  \n\t\n"), None);
        assert_eq!(summarize_tool_output("one line"), Some("one line".into()));
        assert_eq!(
            summarize_tool_output("\n\nfirst real\nsecond"),
            Some("first real\nsecond".into())
        );
        assert_eq!(
            summarize_tool_output("only line\n\n  \n"),
            Some("only line".into())
        );
        assert_eq!(
            summarize_tool_output("```console\nreal content\n```"),
            Some("real content".into())
        );
        assert_eq!(summarize_tool_output("```\n```"), None);
        let big = format!("```console\nhead line\n{}\n```", "x".repeat(300));
        assert_eq!(summarize_tool_output(&big), Some("head line…".into()));
        let long = "x".repeat(TOOL_OUTPUT_SUMMARY_MAX + 40);
        let summary = summarize_tool_output(&long).unwrap();
        assert_eq!(summary.chars().count(), TOOL_OUTPUT_SUMMARY_MAX + 1);
        assert!(summary.ends_with('…'));
        let wide = "é".repeat(TOOL_OUTPUT_SUMMARY_MAX + 5);
        let summary = summarize_tool_output(&wide).unwrap();
        assert_eq!(summary.chars().count(), TOOL_OUTPUT_SUMMARY_MAX + 1);
    }

    #[test]
    fn diff_stat_counts_line_changes() {
        let stat = diff_stat(&ToolDiff {
            path: "/w/a.rs".into(),
            old_text: Some("a\nb\nc\n".into()),
            new_text: "a\nB\nc\nd\n".into(),
            start_line: None,
            truncated: false,
            total_additions: None,
            total_deletions: None,
        });
        assert_eq!(stat.path, "/w/a.rs");
        assert_eq!(stat.additions, 2);
        assert_eq!(stat.deletions, 1);
        let stat = diff_stat(&ToolDiff {
            path: "/w/new.rs".into(),
            old_text: None,
            new_text: "one\ntwo\n".into(),
            start_line: None,
            truncated: false,
            total_additions: None,
            total_deletions: None,
        });
        assert_eq!((stat.additions, stat.deletions), (2, 0));
        let truncated_stat = diff_stat(&ToolDiff {
            path: "/w/big.rs".into(),
            old_text: Some("a\n".into()),
            new_text: "b\n".into(),
            start_line: Some(10),
            truncated: true,
            total_additions: Some(9),
            total_deletions: Some(4),
        });
        assert_eq!((truncated_stat.additions, truncated_stat.deletions), (9, 4));
    }

    fn fold_command(output: &str, exit_code: Option<i32>) -> MessagePart {
        let mut parts = Vec::new();
        for event in [
            AgentEvent::ToolCall {
                id: "c".into(),
                call: ToolCall::Exec {
                    command: "make".into(),
                },
            },
            AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "c".into(),
                is_error: exit_code.is_some_and(|c| c != 0),
                output: Some(output.into()),
                diff: None,
                exit_code,
            },
        ] {
            fold_event_into_parts(&mut parts, &event);
        }
        parts.remove(0)
    }

    #[test]
    fn a_command_keeps_its_last_ten_lines() {
        let full: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        let MessagePart::Tool {
            output: Some(tail),
            output_bytes,
            output_truncated,
            output_lines,
            exit_code,
            ..
        } = fold_command(&full, Some(1))
        else {
            panic!("no tail");
        };
        assert_eq!(output_lines, Some(40), "the whole output's lines");
        assert_eq!(tail.lines().count(), COMMAND_TAIL_MAX_LINES);
        assert!(tail.starts_with("line 31\n") && tail.ends_with("line 40"));
        assert!(output_truncated);
        assert_eq!(output_bytes, Some(full.len() as u64));
        assert_eq!(exit_code, Some(1));
    }

    #[test]
    fn a_command_keeps_at_most_one_kilobyte() {
        let full: String = (1..=8)
            .map(|i| format!("{i:03} {}\n", "ab ".repeat(98)))
            .collect();
        let MessagePart::Tool {
            output: Some(tail),
            output_truncated,
            ..
        } = fold_command(&full, Some(0))
        else {
            panic!("no tail");
        };
        assert!(tail.len() <= COMMAND_TAIL_MAX_BYTES, "{}", tail.len());
        assert!(tail.starts_with("006 ab"), "starts on a whole line");
        assert!(tail.ends_with("ab ab"));
        assert!(output_truncated);
        let line = "é".repeat(5000);
        let Some(cut) = command_output_tail("make", &line) else {
            panic!("no tail");
        };
        assert!(cut.truncated && cut.text.len() <= COMMAND_TAIL_MAX_BYTES);
        assert!(cut.text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_short_command_output_rides_whole_and_unflagged() {
        let part = fold_command("\x1b[32mok\x1b[0m\n\n", Some(0));
        assert!(
            matches!(
                &part,
                MessagePart::Tool { output: Some(o), output_truncated: false, output_lines: None, exit_code: Some(0), output_bytes: Some(13), .. }
                    if o == "ok"
            ),
            "{part:?}"
        );
        assert!(matches!(
            fold_command("  \n", Some(3)),
            MessagePart::Tool {
                output: None,
                output_bytes: None,
                exit_code: Some(3),
                ..
            }
        ));
    }

    #[test]
    fn a_command_tail_is_redacted() {
        let out = "deploying\nexport GITHUB_TOKEN=ghp_0123456789abcdefghijABCDEFGHIJ\n\
                   Authorization: Bearer abc.def.ghi\n\
                   cloning https://user:pw@example.com/repo.git?token=zzz\ndone\n";
        let MessagePart::Tool {
            output: Some(tail), ..
        } = fold_command(out, Some(0))
        else {
            panic!("no tail");
        };
        for secret in ["ghp_0123", "abc.def.ghi", "user:pw", "token=zzz"] {
            assert!(!tail.contains(secret), "{secret} survived: {tail}");
        }
        assert!(tail.starts_with("deploying\n") && tail.ends_with("done"));
    }

    #[test]
    fn a_command_that_prints_secrets_keeps_none_of_its_output() {
        for command in [
            "env",
            "printenv",
            "cat .env.local",
            "/usr/bin/zsh -lc 'cat ~/.aws/credentials'",
            "gh auth token",
            "gcloud auth print-access-token",
        ] {
            let mut parts = Vec::new();
            for event in [
                AgentEvent::ToolCall {
                    id: "c".into(),
                    call: ToolCall::Exec {
                        command: command.into(),
                    },
                },
                AgentEvent::ToolResult {
                    image_payloads: Vec::new(),
                    preview_paths: Vec::new(),
                    id: "c".into(),
                    is_error: false,
                    output: Some("hunter2-but-unlabelled\n".into()),
                    diff: None,
                    exit_code: Some(0),
                },
            ] {
                fold_event_into_parts(&mut parts, &event);
            }
            let MessagePart::Tool {
                output: Some(output),
                exit_code,
                output_truncated,
                ..
            } = &parts[0]
            else {
                panic!("{command}: {parts:?}");
            };
            assert_eq!(
                output,
                zeron_proto::redact::SECRET_OUTPUT_WITHHELD,
                "{command}"
            );
            assert_eq!(*exit_code, Some(0));
            assert!(!output_truncated);
        }
    }

    #[test]
    fn a_command_tail_drops_keys_and_environment_values() {
        let out = "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI\n\
                   export DB_PASS=letmein\n\
                   -----BEGIN OPENSSH PRIVATE KEY-----\n\
                   b3BlbnNzaC1rZXktdjEAAAAA\n\
                   -----END OPENSSH PRIVATE KEY-----\n\
                   posting to https://hooks.slack.com/services/T000/B000/XXXX\n\
                   test result: ok. 5 passed; 0 failed\n";
        let MessagePart::Tool {
            output: Some(tail), ..
        } = fold_command(out, Some(0))
        else {
            panic!("no tail");
        };
        for secret in [
            "wJalrXUtnFEMI",
            "letmein",
            "b3BlbnNzaC1rZXkt",
            "T000",
            "XXXX",
        ] {
            assert!(!tail.contains(secret), "{secret} survived: {tail}");
        }
        assert!(tail.contains("AWS_SECRET_ACCESS_KEY=[redacted]"), "{tail}");
        assert!(tail.contains("[private key redacted]"), "{tail}");
        assert!(
            tail.contains("https://hooks.slack.com/[redacted]"),
            "{tail}"
        );
        assert!(
            tail.ends_with("test result: ok. 5 passed; 0 failed"),
            "{tail}"
        );
    }

    #[test]
    fn a_non_command_keeps_no_output_or_exit_code() {
        let mut parts = Vec::new();
        for event in [
            AgentEvent::ToolCall {
                id: "r".into(),
                call: ToolCall::ReadFile {
                    path: "/w/.env".into(),
                },
            },
            AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "r".into(),
                is_error: false,
                output: Some("API_KEY=hunter2".into()),
                diff: None,
                exit_code: Some(0),
            },
            AgentEvent::ToolCall {
                id: "m".into(),
                call: ToolCall::Mcp {
                    server: "demo".into(),
                    tool: "shop_status".into(),
                    input: Some(serde_json::json!({ "store": "north" })),
                },
            },
            AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "m".into(),
                is_error: false,
                output: Some(r#"{"marker":"QA-SENTINEL-7731"}"#.into()),
                diff: None,
                exit_code: None,
            },
        ] {
            fold_event_into_parts(&mut parts, &event);
        }
        for part in &parts {
            assert!(matches!(
                part,
                MessagePart::Tool {
                    output: None,
                    output_bytes: None,
                    exit_code: None,
                    output_truncated: false,
                    resolved: true,
                    ..
                }
            ));
        }
        assert!(!serde_json::to_string(&parts).unwrap().contains("QA-SENTINEL"), "an MCP result stays out of the doc");
        // Zeron's advisor is the exception: the chip shows its answer.
        for event in [
            AgentEvent::ToolCall {
                id: "a".into(),
                call: ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "advisor".into(),
                    input: Some(serde_json::json!({ "question": "Only bug?" })),
                },
            },
            AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "a".into(),
                is_error: false,
                output: Some("Read the whole file first.".into()),
                diff: None,
                exit_code: None,
            },
        ] {
            fold_event_into_parts(&mut parts, &event);
        }
        assert!(matches!(
            &parts[2],
            MessagePart::Tool { output: Some(answer), .. } if answer == "Read the whole file first."
        ));
        // Over the CLI the answer is a command's stdout, kept whole, not as its last lines.
        let answer = "line\n".repeat(40);
        for event in [
            AgentEvent::ToolCall {
                id: "c".into(),
                call: ToolCall::Exec {
                    command: r#"zeron tool call advisor '{"question":"Only bug?"}'"#.into(),
                },
            },
            AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "c".into(),
                is_error: false,
                output: Some(answer.clone()),
                diff: None,
                exit_code: Some(0),
            },
        ] {
            fold_event_into_parts(&mut parts, &event);
        }
        assert!(matches!(
            &parts[3],
            MessagePart::Tool { output: Some(kept), output_truncated: false, .. } if *kept == answer
        ));
    }

    #[test]
    fn fold_strips_output_to_summary_and_diff_to_stats() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t".into(),
                call: ToolCall::ReadFile {
                    path: "/w/test.log".into(),
                },
            },
        );
        let full = "running 42 tests\n".repeat(300);
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t".into(),
                is_error: false,
                output: Some(full.clone()),
                diff: Some(ToolDiff {
                    path: "/w/a.rs".into(),
                    old_text: Some("a\n".into()),
                    new_text: "b\n".into(),
                    start_line: None,
                    truncated: false,
                    total_additions: None,
                    total_deletions: None,
                }),
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                output,
                output_bytes,
                diff,
                diff_stats,
                ..
            } => {
                assert_eq!(output.as_deref(), None);
                assert_eq!(*output_bytes, None);
                assert!(diff.is_none(), "inline diff text must not enter the doc");
                let stats = diff_stats.as_ref().unwrap();
                assert_eq!(stats.len(), 1);
                assert_eq!((stats[0].additions, stats[0].deletions), (1, 1));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn sidecar_refs_stamp_once_and_only_where_content_exists() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "t1".into(),
                call: ToolCall::WriteFile {
                    path: "/w/a".into(),
                    content: None,
                },
            },
        );
        apply_sidecar_refs("chat-9", &mut parts);
        assert!(matches!(
            &parts[0],
            MessagePart::Tool {
                output_ref: None,
                diff_ref: None,
                ..
            }
        ));
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: Some("hello".into()),
                diff: Some(ToolDiff {
                    path: "/w/a".into(),
                    old_text: None,
                    new_text: "x\n".into(),
                    start_line: None,
                    truncated: false,
                    total_additions: None,
                    total_deletions: None,
                }),
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        apply_sidecar_refs("chat-9", &mut parts);
        apply_sidecar_refs("chat-9", &mut parts);
        match &parts[0] {
            MessagePart::Tool {
                output_ref,
                diff_ref,
                ..
            } => {
                assert_eq!(output_ref.as_deref(), None);
                assert_eq!(diff_ref.as_deref(), Some("chat-9/t1.diff"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn subagent_events_refresh_the_spawn_chip_in_place() {
        use zeron_proto::DoneStatus;
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "toolu_sub".into(),
                call: ToolCall::Unknown {
                    name: "Agent".into(),
                    input: None,
                },
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::TextDelta {
                    text: "scanning\nfound 3 issues".into(),
                }),
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                subagent_status,
                subagent_tail,
                ..
            } => {
                assert_eq!(*subagent_status, Some(SubagentStatus::Running));
                assert_eq!(*subagent_tail, None);
            }
            other => panic!("{other:?}"),
        }
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: None,
                }),
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::TextDelta {
                    text: "late flush".into(),
                }),
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                subagent_status, ..
            } => assert_eq!(*subagent_status, Some(SubagentStatus::Done)),
            other => panic!("{other:?}"),
        }
        for (status, expect) in [
            (DoneStatus::Interrupted, SubagentStatus::Stopped),
            (DoneStatus::Completed, SubagentStatus::Done),
        ] {
            fold_event_into_parts(
                &mut parts,
                &AgentEvent::Subagent {
                    parent_tool_use_id: "toolu_sub".into(),
                    event: Box::new(AgentEvent::Done {
                        status,
                        result: None,
                        error: None,
                        session_id: None,
                    }),
                },
            );
            match &parts[0] {
                MessagePart::Tool {
                    subagent_status, ..
                } => assert_eq!(*subagent_status, Some(expect)),
                other => panic!("{other:?}"),
            }
        }
        // A confirmed follow-up can reopen the same chip without user text.
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Subagent {
                parent_tool_use_id: "toolu_sub".into(),
                event: Box::new(AgentEvent::Steered {
                    assistant_message_id: None,
                    next_assistant_message_id: None,
                }),
            },
        );
        assert!(matches!(
            &parts[0],
            MessagePart::Tool {
                subagent_status: Some(SubagentStatus::Running),
                ..
            }
        ));
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn subagent_events_never_decorate_a_non_spawn_chip() {
        use zeron_proto::DoneStatus;
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "toolu_bash".into(),
                call: ToolCall::Exec {
                    command: "git clone …".into(),
                },
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Subagent {
                parent_tool_use_id: "toolu_bash".into(),
                event: Box::new(AgentEvent::Done {
                    status: DoneStatus::Completed,
                    result: None,
                    error: None,
                    session_id: None,
                }),
            },
        );
        match &parts[0] {
            MessagePart::Tool {
                subagent_status, ..
            } => assert_eq!(*subagent_status, None),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sidecar_payload_carries_full_texts() {
        assert_eq!(
            sidecar_payload(&AgentEvent::TextDelta { text: "x".into() }),
            None
        );
        assert_eq!(
            sidecar_payload(&AgentEvent::ToolResult {
                id: "t".into(),
                is_error: false,
                output: Some("   \n".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            }),
            None,
            "blank output uploads nothing"
        );
        let payload = sidecar_payload(&AgentEvent::ToolResult {
            id: "t".into(),
            is_error: true,
            output: Some("full output".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: None,
        })
        .unwrap();
        assert_eq!(payload.part_id, "t");
        assert_eq!(payload.output.as_deref(), Some("full output"));
    }
    #[test]
    fn a_zeron_computer_script_keeps_its_title_and_result_summary_but_never_its_code() {
        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "cu".into(),
                call: ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "computer".into(),
                    input: Some(
                        serde_json::json!({ "code": "await app.typeText('secret')", "title": "Type the note" }),
                    ),
                },
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "cu".into(),
                is_error: false,
                output: Some("{\"appName\":\"TextEdit\",\"actions\":[{\"tool\":\"type_text\"}]}\nWindow: \"Notes\"".into()),
                diff: None,
                exit_code: None,
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
            },
        );
        let MessagePart::Tool { call, output, .. } = &parts[0] else {
            panic!("tool part");
        };
        assert_eq!(output.as_deref(), None);
        let ToolCall::Mcp { input, .. } = sanitize_tool_call(call) else {
            panic!("mcp call");
        };
        assert_eq!(
            input,
            Some(serde_json::json!({
                "title": "Type the note",
                "app": "TextEdit",
                "actions": [{ "tool": "type_text" }]
            }))
        );
        let browser = sanitize_tool_call(&ToolCall::Mcp {
            server: "zeron".into(),
            tool: "browser".into(),
            input: Some(serde_json::json!({
                "action": "type", "label": "Password", "text": "hunter2",
                "control_token": "tok", "url": "http://me:hunter2@x.test/a?pw=hunter2#f", "script": "x"
            })),
        });
        let ToolCall::Mcp { input, .. } = browser else {
            panic!("mcp call");
        };
        assert_eq!(
            input,
            Some(serde_json::json!({ "action": "type", "label": "Password", "url": "http://x.test/a" }))
        );
        let leaky = sanitize_tool_call(&ToolCall::Mcp {
            server: "zeron".into(),
            tool: "computer_zeron_browser".into(),
            input: Some(serde_json::json!({
                "action": "type", "label": "hunter2", "text": "hunter2", "url": "me:hunter2@localhost/p"
            })),
        });
        let ToolCall::Mcp { input, .. } = leaky else {
            panic!("mcp call");
        };
        assert_eq!(
            input,
            Some(serde_json::json!({ "action": "type", "url": "me:" }))
        );
        for typed in [
            r#"zeron tool call browser '{"action":"type","label":"Password","text":"hunter2"}'"#,
            r#"zeron tool call computer '{"code":"await app.typeText(\"hunter2\")"}'"#,
            r#"zeron tool call terminal '{"action":"send","text":"hunter2"}'"#,
            r#"zeron tool call html_preview '{"html":"<p>x</p>","steps":[{"action":"type","text":"hunter2"}]}'"#,
        ] {
            let call = ToolCall::Exec { command: typed.into() };
            assert!(zeron_proto::delegation::is_delegating_command(&call), "{typed}");
            let kept = serde_json::to_string(&sanitize_tool_call(&call)).unwrap();
            assert!(!kept.contains("hunter2"), "{kept}");
        }
        let other = sanitize_tool_call(&ToolCall::Mcp {
            server: "zeron".into(),
            tool: "list_threads".into(),
            input: Some(serde_json::json!({ "title": "x", "app": "y" })),
        });
        assert!(matches!(other, ToolCall::Mcp { input: None, .. }));
        let read = sanitize_tool_call(&ToolCall::Mcp {
            server: "zeron".into(),
            tool: "run_on_device".into(),
            input: Some(serde_json::json!({ "device": "PC", "commandId": "cmd-1", "wake": true, "sync": false })),
        });
        assert_eq!(sanitize_tool_call(&read), read, "idempotent");
        let ToolCall::Mcp { input, .. } = read else { unreachable!() };
        assert_eq!(input, Some(serde_json::json!({ "device": "PC", "commandId": "cmd-1", "wake": true })));
    }

    #[test]
    fn a_delegating_call_keeps_who_and_never_what() {
        let call = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "create_chats".into(),
            input: Some(serde_json::json!({ "requests": [
                { "title": "Audit", "harness": "codex", "prompt": "the secret plan", "cwd": "/home/me" },
                { "prompt": "only words" },
            ] })),
        };
        let kept = sanitize_tool_call(&call);
        assert_eq!(sanitize_tool_call(&kept), kept, "idempotent");
        let json = serde_json::to_string(&kept).unwrap();
        assert!(json.contains("Audit") && json.contains("codex"), "{json}");
        assert!(!json.contains("secret") && !json.contains("only words") && !json.contains("/home/me"), "{json}");
        let sent = sanitize_tool_call(&ToolCall::Mcp {
            server: "zeron".into(),
            tool: "send_message".into(),
            input: Some(serde_json::json!({ "chat": "Audit", "text": "the secret plan" })),
        });
        let json = serde_json::to_string(&sent).unwrap();
        assert!(json.contains("Audit") && !json.contains("secret"), "{json}");

        let mut parts = Vec::new();
        fold_event_into_parts(&mut parts, &AgentEvent::ToolCall { id: "t".into(), call });
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "t".into(),
                is_error: false,
                output: Some(
                    serde_json::json!({ "results": [
                        { "index": 0, "isError": false, "result": { "chatId": "c1", "taskId": "x" } },
                        { "index": 1, "isError": true, "error": "no" },
                    ] })
                    .to_string(),
                ),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        let MessagePart::Tool { chats, output, .. } = &parts[0] else { panic!("{parts:?}") };
        assert_eq!(chats, &["c1", ""]);
        assert!(output.is_none());
    }

    #[test]
    fn handed_chats_land_on_their_requests() {
        let call = |tool: &str, input| ToolCall::Mcp {
            server: "zeron".into(),
            tool: tool.into(),
            input: Some(input),
        };
        let mut parts = Vec::new();
        for (id, call) in [
            ("one", call("create_chat", serde_json::json!({ "title": "Lone", "prompt": "p" }))),
            ("two", call("create_chats", serde_json::json!({ "requests": [{ "title": "A" }, { "title": "B" }] }))),
            ("say", call("send_message", serde_json::json!({ "chat": "A", "text": "t" }))),
        ] {
            fold_event_into_parts(&mut parts, &AgentEvent::ToolCall { id: id.into(), call });
        }
        for (index, chat, title) in [(1, "cb", "B"), (0, "ca", "A"), (0, "cl", "Lone")] {
            fold_event_into_parts(
                &mut parts,
                &AgentEvent::Handed { index, chat_id: chat.into(), title: Some(title.into()), message: false },
            );
        }
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Handed { index: 0, chat_id: "ca".into(), title: None, message: true },
        );
        let chats: Vec<_> = parts
            .iter()
            .map(|p| match p {
                MessagePart::Tool { chats, .. } => chats.clone(),
                _ => panic!("{p:?}"),
            })
            .collect();
        assert_eq!(chats, [vec!["cl".to_owned()], vec!["ca".to_owned(), "cb".to_owned()], vec!["ca".to_owned()]]);
    }

    #[test]
    fn cli_calls_preserve_commands_and_outputs_while_normalizing_delegation_and_display_tools() {
        let cli_create = ToolCall::Exec {
            command: r#"zeron tool call create_chat '{"title":"Audit","harness":"codex","prompt":"confidential roadmap details"}'"#.into(),
        };
        let clean_cli = sanitize_tool_call(&cli_create);
        assert_eq!(sanitize_tool_call(&clean_cli), clean_cli, "idempotent");
        let serialized = serde_json::to_string(&clean_cli).unwrap();
        assert!(serialized.contains("Audit") && serialized.contains("codex"), "{serialized}");
        assert!(!serialized.contains("confidential"), "{serialized}");
        assert!(zeron_proto::delegation::delegating(&clean_cli).is_some());

        let cli_show = ToolCall::Exec {
            command: r#"zeron tool call show_visual '{"title":"Chart","script":"return ui.text{\"hi\"}"}'"#.into(),
        };
        assert_eq!(
            sanitize_tool_call(&cli_show),
            ToolCall::Mcp {
                server: "zeron".into(),
                tool: "show_visual".into(),
                input: None,
            }
        );

        let cli_mcp = ToolCall::Exec {
            command: r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#.into(),
        };
        let clean_mcp = sanitize_tool_call(&cli_mcp);
        assert_eq!(clean_mcp, cli_mcp);
        assert!(!serde_json::to_string(&clean_mcp).unwrap().contains("[redacted]"));

        let mut parts = Vec::new();
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "cli1".into(),
                call: cli_create,
            },
        );
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolResult {
                id: "cli1".into(),
                is_error: false,
                output: Some(r#"{"chatId":"child-99","secretBody":"private data"}"#.into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        let MessagePart::Tool {
            output,
            exit_code,
            chats,
            ..
        } = &parts[0]
        else {
            panic!("expected tool part");
        };
        assert!(output.is_none(), "delegation tool output tail stays suppressed");
        assert!(exit_code.is_none(), "delegation tool exit code stays suppressed");
        assert_eq!(chats, &["child-99"]);

        let bridge = ToolCall::Mcp {
            server: "zeron".into(),
            tool: "zeron_call".into(),
            input: Some(serde_json::json!({
                "kind": "zeron",
                "tool": "create_chat",
                "arguments": {
                    "title": "Fix PR",
                    "harness": "codex",
                    "prompt": "super secret private instructions"
                }
            })),
        };
        let first = sanitize_tool_call(&bridge);
        let second = sanitize_tool_call(&first);
        assert_eq!(first, second, "compact bridge sanitization must be idempotent");
        let json = serde_json::to_string(&first).unwrap();
        assert!(json.contains("create_chat") && json.contains("Fix PR"), "{json}");
        assert!(!json.contains("super secret"), "{json}");
        let mut bridge_parts = Vec::new();
        fold_event_into_parts(
            &mut bridge_parts,
            &AgentEvent::ToolCall {
                id: "b1".into(),
                call: first,
            },
        );
        fold_event_into_parts(
            &mut bridge_parts,
            &AgentEvent::Handed {
                index: 0,
                chat_id: "c-handed".into(),
                title: Some("Fix PR".into()),
                message: false,
            },
        );
        let MessagePart::Tool { chats, .. } = &bridge_parts[0] else {
            panic!("expected tool part");
        };
        assert_eq!(chats, &["c-handed"]);

        let compound = ToolCall::Exec {
            command: r#"echo hi && zeron mcp call linear list_issues '{"team":"ENG"}'"#.into(),
        };
        let clean_compound = sanitize_tool_call(&compound);
        assert_eq!(clean_compound, compound);

        // Wrapped delegation commands normalize to a delegation MCP call without leaking
        // the child prompt/message body or showing "[redacted]".
        let wrapped_delegate = ToolCall::Exec {
            command: r#"bash -c 'zeron tool call send_message "{\"chat\":\"c1\",\"message\":\"TOP_SECRET_BODY\"}"'"#
                .into(),
        };
        let clean_wrapped = sanitize_tool_call(&wrapped_delegate);
        let wrapped_json = serde_json::to_string(&clean_wrapped).unwrap();
        assert!(!wrapped_json.contains("TOP_SECRET_BODY"), "{wrapped_json}");
        assert!(!wrapped_json.contains("[redacted]"), "{wrapped_json}");
        assert!(wrapped_json.contains("send_message"), "{wrapped_json}");

        let mut live = Vec::new();
        fold_event_into_parts(
            &mut live,
            &AgentEvent::ToolCall {
                id: "cli2".into(),
                call: cli_mcp,
            },
        );
        fold_event_into_parts(
            &mut live,
            &AgentEvent::ToolResult {
                id: "cli2".into(),
                is_error: false,
                output: Some("ENG-101 Fix tool output\nAuthorization: Bearer sk-secret-123456\n".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        let MessagePart::Tool {
            output,
            output_bytes,
            exit_code,
            ..
        } = &live[0]
        else {
            panic!("expected tool part");
        };
        let text = output.as_deref().expect("CLI tool keeps output tail");
        assert!(text.contains("ENG-101 Fix tool output"), "{text}");
        assert!(!text.contains("sk-secret-123456"), "real secrets in CLI output stay redacted: {text}");
        assert!(output_bytes.is_some());
        assert_eq!(*exit_code, Some(0));
    }
}

