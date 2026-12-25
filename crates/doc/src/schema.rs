use loro::{ExportMode, LoroDoc, LoroError, LoroList, LoroMap, LoroText, LoroValue, ToJson};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::commands::{SessionCommandEntry, SessionCommandStatus};
use crate::constants::{SESSION_SCHEMA_VERSION, TAIL_MESSAGE_COUNT};
use crate::parts::{HandoffKind, HandoffRoute, MessagePart, MessageStatus, SubagentStatus};
use zeron_proto::HarnessId;

pub const SENT_BY_KEPT: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("loro: {0}")]
    Loro(#[from] LoroError),
    #[error("schema: {0}")]
    Schema(String),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessageEntry {
    pub id: String,
    pub role: MessageRole,
    pub parts: Vec<MessagePart>,
    pub created_at: i64,
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<MessageStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_of: Option<String>,
    /// The thread whose agent wrote this user entry (thread tools); `None`
    /// for a person's own prompt. Rendered as provenance, never as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork_import: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers_request_id: Option<String>,
    /// Wall-clock length of this assistant turn, stamped when the segment
    /// finishes. Absent on user rows, live streams, and docs written before
    /// the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocPartJson {
    id: String,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning: Option<String>,
    /// Packet body + receiving harness for `kind: "handoff"` (additive; off
    /// `text` for the same reason as `reasoning`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handoff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    harness: Option<HarnessId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    is_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    questions: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answers: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answered_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff_stats: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subagent_ref: Option<String>,
    /// Subagent lifecycle ("running"/"done"/"failed"/"stopped", additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subagent_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subagent_tail: Option<String>,
    /// An `html_render` page reference (additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    html_render: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page_from: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delegate_route: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handoff_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    classifier: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compaction: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tandem: Option<serde_json::Value>,
    /// Uploads copies of images embedded in a tool result (additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview_paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_lines: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chats: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    privacy_suppressed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    execution_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    called_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script: Option<serde_json::Value>,
}

fn to_doc_part(part: &MessagePart) -> Result<DocPartJson, DocError> {
    Ok(match part {
        MessagePart::Image {
            id,
            path,
            name,
            mime_type,
        } => DocPartJson {
            id: id.clone(),
            kind: "image".into(),
            path: Some(path.clone()),
            name: Some(name.clone()),
            mime_type: Some(mime_type.clone()),
            ..Default::default()
        },
        // The script path and title ride `path` and `name`.
        MessagePart::Visual { id, path, title, caption } => DocPartJson {
            id: id.clone(),
            kind: "visual".into(),
            path: Some(path.clone()),
            name: Some(title.clone()),
            caption: caption.clone(),
            ..Default::default()
        },
        MessagePart::Text { id, text } => DocPartJson {
            id: id.clone(),
            kind: "text".into(),
            text: Some(text.clone()),
            ..Default::default()
        },
        MessagePart::Reasoning { id, text } => DocPartJson {
            id: id.clone(),
            kind: "reasoning".into(),
            reasoning: Some(text.clone()),
            ..Default::default()
        },
        MessagePart::Handoff {
            id,
            harness,
            text,
            route,
        } => DocPartJson {
            id: id.clone(),
            kind: "handoff".into(),
            handoff: Some(text.clone()),
            harness: Some(*harness),
            from_harness: route.from_harness.map(|h| h.as_str().to_owned()),
            from_model: route.from_model.clone(),
            to_model: route.to_model.clone(),
            source_chat_id: route.source_chat_id.clone(),
            source_title: route.source_title.clone(),
            handoff_kind: (route.kind == HandoffKind::Pointer).then(|| "pointer".into()),
            ..Default::default()
        },
        MessagePart::Classifier { id, record } => DocPartJson {
            id: id.clone(),
            kind: "classifier".into(),
            classifier: Some(serde_json::to_value(record)?),
            ..Default::default()
        },
        MessagePart::Compaction { id, record } => DocPartJson {
            id: id.clone(),
            kind: "compaction".into(),
            compaction: Some(serde_json::to_value(record)?),
            ..Default::default()
        },
        MessagePart::Tandem { id, record } => DocPartJson {
            id: id.clone(),
            kind: "tandem".into(),
            tandem: Some(serde_json::to_value(record)?),
            ..Default::default()
        },
        MessagePart::TandemStart { id, record } => DocPartJson {
            id: id.clone(),
            kind: "tandemStart".into(),
            tandem: Some(serde_json::to_value(record)?),
            ..Default::default()
        },
        MessagePart::Page { id, html_render } => DocPartJson {
            id: id.clone(),
            kind: "page".into(),
            html_render: Some(serde_json::to_value(html_render)?),
            ..Default::default()
        },
        MessagePart::PageAnswer { id, page_from } => DocPartJson {
            id: id.clone(),
            kind: "pageAnswer".into(),
            page_from: Some(serde_json::to_value(page_from)?),
            ..Default::default()
        },
        MessagePart::Tool {
            id,
            call,
            is_error,
            resolved,
            output,
            diff,
            output_ref,
            output_bytes,
            diff_ref,
            diff_stats,
            subagent_ref,
            subagent_status,
            subagent_tail,
            html_render,
            delegate_route,
            preview_paths,
            exit_code,
            output_truncated,
            output_lines,
            review,
            chats,
            privacy_suppressed,
            execution_key,
            called_at_ms,
            script,
        } => DocPartJson {
            id: id.clone(),
            kind: "tool".into(),
            call: Some(serde_json::to_value(call)?),
            is_error: if *resolved { Some(*is_error) } else { None },
            output: output.clone(),
            diff: diff.as_ref().map(serde_json::to_value).transpose()?,
            output_ref: output_ref.clone(),
            output_bytes: *output_bytes,
            diff_ref: diff_ref.clone(),
            diff_stats: diff_stats.as_ref().map(serde_json::to_value).transpose()?,
            subagent_ref: subagent_ref.clone(),
            subagent_status: subagent_status.map(|s| {
                match s {
                    SubagentStatus::Running => "running",
                    SubagentStatus::Done => "done",
                    SubagentStatus::Failed => "failed",
                    SubagentStatus::Stopped => "stopped",
                }
                .to_owned()
            }),
            subagent_tail: subagent_tail.clone(),
            html_render: html_render.as_ref().map(serde_json::to_value).transpose()?,
            delegate_route: delegate_route
                .as_ref()
                .map(serde_json::to_value)
                .transpose()?,
            preview_paths: (!preview_paths.is_empty()).then(|| preview_paths.clone()),
            exit_code: *exit_code,
            output_truncated: output_truncated.then_some(true),
            output_lines: *output_lines,
            review: review.as_ref().map(serde_json::to_value).transpose()?,
            chats: (!chats.is_empty()).then(|| chats.clone()),
            privacy_suppressed: privacy_suppressed.then_some(true),
            execution_key: execution_key.clone(),
            called_at_ms: *called_at_ms,
            script: script.as_ref().map(serde_json::to_value).transpose()?,
            ..Default::default()
        },
        MessagePart::Input {
            id: _,
            request_id,
            questions,
            resolved,
            answers,
            asked_at_ms,
            answered_at_ms,
        } => DocPartJson {
            id: request_id.clone(),
            kind: "input".into(),
            questions: Some(serde_json::to_value(questions)?),
            answers: answers.as_ref().map(serde_json::to_value).transpose()?,
            resolved: Some(*resolved),
            asked_at_ms: *asked_at_ms,
            answered_at_ms: *answered_at_ms,
            ..Default::default()
        },
        MessagePart::Error { id, message } => DocPartJson {
            id: id.clone(),
            kind: "error".into(),
            message: Some(message.clone()),
            ..Default::default()
        },
        MessagePart::Fork {
            id,
            source_chat_id,
            source_title,
        } => DocPartJson {
            id: id.clone(),
            kind: "fork".into(),
            source_chat_id: Some(source_chat_id.clone()),
            source_title: Some(source_title.clone()),
            ..Default::default()
        },
        MessagePart::Switch {
            id,
            from,
            to,
            from_harness,
            to_harness,
        } => DocPartJson {
            id: id.clone(),
            kind: "switch".into(),
            from_provider: Some(from.clone()),
            to_provider: Some(to.clone()),
            from_harness: from_harness.clone(),
            to_harness: to_harness.clone(),
            ..Default::default()
        },
    })
}

fn from_doc_part(p: DocPartJson) -> MessagePart {
    match p.kind.as_str() {
        "image" => image_part(p.id, p.path, p.name, p.mime_type),
        "visual" => match p.path.filter(|path| !path.is_empty()) {
            Some(path) => MessagePart::Visual {
                id: p.id,
                path,
                title: p.name.unwrap_or_default(),
                caption: p.caption,
            },
            None => MessagePart::Error {
                id: p.id,
                message: "Visual unavailable".into(),
            },
        },
        "tool" => match p.call.and_then(|c| serde_json::from_value(c).ok()) {
            Some(call) => MessagePart::Tool {
                id: p.id,
                call,
                is_error: p.is_error.unwrap_or(false),
                resolved: p.is_error.is_some(),
                output: p.output,
                diff: p.diff.and_then(|d| serde_json::from_value(d).ok()),
                output_ref: p.output_ref,
                output_bytes: p.output_bytes,
                diff_ref: p.diff_ref,
                diff_stats: p.diff_stats.and_then(|s| serde_json::from_value(s).ok()),
                subagent_ref: p.subagent_ref,
                subagent_status: p.subagent_status.as_deref().and_then(|s| match s {
                    "running" => Some(SubagentStatus::Running),
                    "done" => Some(SubagentStatus::Done),
                    "failed" => Some(SubagentStatus::Failed),
                    "stopped" => Some(SubagentStatus::Stopped),
                    _ => None,
                }),
                subagent_tail: p.subagent_tail,
                html_render: p.html_render.and_then(|r| serde_json::from_value(r).ok()),
                delegate_route: p
                    .delegate_route
                    .and_then(|r| serde_json::from_value(r).ok()),
                preview_paths: p.preview_paths.unwrap_or_default(),
                exit_code: p.exit_code,
                output_truncated: p.output_truncated.unwrap_or(false),
                output_lines: p.output_lines,
                review: p
                    .review
                    .and_then(|value| serde_json::from_value(value).ok()),
                chats: p.chats.unwrap_or_default(),
                privacy_suppressed: p.privacy_suppressed.unwrap_or(false),
                execution_key: p.execution_key,
                called_at_ms: p.called_at_ms,
                script: p.script.and_then(|value| serde_json::from_value(value).ok()),
            },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "input" => MessagePart::Input {
            id: p.id.clone(),
            request_id: p.id,
            questions: p
                .questions
                .and_then(|q| serde_json::from_value(q).ok())
                .unwrap_or_default(),
            resolved: p.resolved.unwrap_or(false),
            answers: p.answers.and_then(|a| serde_json::from_value(a).ok()),
            asked_at_ms: p.asked_at_ms,
            answered_at_ms: p.answered_at_ms,
        },
        "error" => MessagePart::Error {
            id: p.id,
            message: p.message.unwrap_or_default(),
        },
        "reasoning" => MessagePart::Reasoning {
            id: p.id,
            text: p.reasoning.unwrap_or_default(),
        },
        "handoff" => match p.harness {
            Some(harness) => MessagePart::Handoff {
                id: p.id,
                harness,
                text: p.handoff.unwrap_or_default(),
                route: HandoffRoute {
                    from_harness: p.from_harness.as_deref().and_then(HarnessId::from_slug),
                    from_model: p.from_model,
                    to_model: p.to_model,
                    source_chat_id: p.source_chat_id,
                    source_title: p.source_title,
                    kind: match p.handoff_kind.as_deref() {
                        Some("pointer") => HandoffKind::Pointer,
                        _ => HandoffKind::Text,
                    },
                },
            },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "classifier" => match p.classifier.and_then(|c| serde_json::from_value(c).ok()) {
            Some(record) => MessagePart::Classifier { id: p.id, record },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "compaction" => match p.compaction.and_then(|c| serde_json::from_value(c).ok()) {
            Some(record) => MessagePart::Compaction { id: p.id, record },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "tandem" => match p.tandem.and_then(|c| serde_json::from_value(c).ok()) {
            Some(record) => MessagePart::Tandem { id: p.id, record },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "tandemStart" => match p.tandem.and_then(|c| serde_json::from_value(c).ok()) {
            Some(record) => MessagePart::TandemStart { id: p.id, record },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "page" => match p.html_render.and_then(|r| serde_json::from_value(r).ok()) {
            Some(html_render) => MessagePart::Page { id: p.id, html_render },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "pageAnswer" => match p.page_from.and_then(|r| serde_json::from_value(r).ok()) {
            Some(page_from) => MessagePart::PageAnswer { id: p.id, page_from },
            None => MessagePart::Text {
                id: p.id,
                text: String::new(),
            },
        },
        "fork" => MessagePart::Fork {
            id: p.id,
            source_chat_id: p.source_chat_id.unwrap_or_default(),
            source_title: p.source_title.unwrap_or_default(),
        },
        "switch" => MessagePart::Switch {
            id: p.id,
            from: p.from_provider.unwrap_or_default(),
            to: p.to_provider.unwrap_or_default(),
            from_harness: p.from_harness,
            to_harness: p.to_harness,
        },
        _ => MessagePart::Text {
            id: p.id,
            text: p.text.unwrap_or_default(),
        },
    }
}

fn image_part(
    id: String,
    path: Option<String>,
    name: Option<String>,
    mime_type: Option<String>,
) -> MessagePart {
    match (path, name, mime_type) {
        (Some(path), Some(name), Some(mime_type))
            if !path.is_empty()
                && !name.is_empty()
                && matches!(
                    mime_type.as_str(),
                    "image/png" | "image/jpeg" | "image/webp" | "image/gif"
                ) =>
        {
            MessagePart::Image {
                id,
                path,
                name,
                mime_type,
            }
        }
        _ => MessagePart::Error {
            id,
            message: "Generated image unavailable".into(),
        },
    }
}

const CONTEXT_BASELINE: &str = "contextBaseline";
const CONTEXT_ASKS: &str = "contextAsks";
const BASELINE_PENDING: i64 = -1;

/// One provider's own session in a chat that changed provider (see
/// [`SessionDoc::provider_sessions`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSessionMark {
    pub session_id: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
}

pub struct ListCache<T> {
    items: std::collections::HashMap<loro::ContainerID, Held<T>>,
    bytes: usize,
    read_at: Option<loro::Frontiers>,
    pub reads: usize,
}

struct Held<T> {
    parsed: Option<T>,
    bytes: usize,
    /// The parts stand at the places they have in the doc's list (none was dropped as unreadable)
    /// and the entry has an id of its own (not one made from all it holds).
    placed: bool,
    /// The value handed out before this one, and which parts changed since.
    before: Option<(T, PartChanges)>,
}

impl<T> Default for ListCache<T> {
    fn default() -> Self {
        Self { items: Default::default(), bytes: 0, read_at: None, reads: 0 }
    }
}

impl<T> ListCache<T> {
    fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
        self.read_at = None;
    }
}

fn json_bytes(value: &serde_json::Value) -> usize {
    use serde_json::Value;
    match value {
        Value::String(s) => 24 + s.len(),
        Value::Array(items) => 24 + items.iter().map(json_bytes).sum::<usize>(),
        Value::Object(fields) => 48 + fields.iter().map(|(k, v)| 24 + k.len() + json_bytes(v)).sum::<usize>(),
        _ => 16,
    }
}

pub type EntryCache = ListCache<std::sync::Arc<SessionMessageEntry>>;

/// The places in an entry's parts list that changed: each of `at`, and all from `from` on.
#[derive(Clone, Debug)]
pub struct PartChanges {
    pub at: std::collections::BTreeSet<usize>,
    pub from: usize,
}

impl Default for PartChanges {
    fn default() -> Self {
        Self {
            at: Default::default(),
            from: usize::MAX,
        }
    }
}

impl PartChanges {
    /// Reads the changed places of a list that had `had` parts and has `has`.
    fn read<P>(
        &self,
        had: usize,
        has: usize,
        read: impl FnMut(usize) -> Option<P>,
    ) -> Option<Vec<P>> {
        let kept = self.from.min(had);
        if has < kept {
            return None;
        }
        self.at
            .range(..kept)
            .copied()
            .chain(kept..has)
            .map(read)
            .collect()
    }

    /// Puts what [`Self::read`] gave into the parts it was read for.
    fn write(&self, parts: &mut Vec<MessagePart>, changed: Vec<MessagePart>) {
        parts.truncate(self.from);
        let mut places = self.at.range(..parts.len());
        for part in changed {
            match places.next() {
                Some(at) => parts[*at] = part,
                None => parts.push(part),
            }
        }
    }
}

#[derive(Default, Debug)]
pub struct EntryChanges {
    pub ids: std::collections::HashSet<loro::ContainerID>,
    /// Entries of which only parts changed.
    pub parts: std::collections::HashMap<loro::ContainerID, PartChanges>,
    pub all: bool,
    pub at: Option<loro::Frontiers>,
}

impl EntryChanges {
    pub fn all() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    pub fn observe(&mut self, event: &loro::event::DiffEvent<'_>) {
        self.observe_list(event, "messages");
    }

    pub fn observe_list(&mut self, event: &loro::event::DiffEvent<'_>, root: &str) {
        if self.all {
            return;
        }
        for change in &event.events {
            let path = change.path;
            if !matches!(path.first(), Some((_, loro::Index::Key(key))) if key.as_str() == root)
            {
                continue;
            }
            let Some((entry, _)) = path.get(1) else {
                continue;
            };
            match (path.get(2), path.get(3)) {
                (Some((_, loro::Index::Key(key))), part) if key.as_str() == "parts" => {
                    let parts = self.parts.entry(entry.clone()).or_default();
                    match (part, &change.diff) {
                        (Some((_, loro::Index::Seq(at))), _) => {
                            parts.at.insert(*at);
                        }
                        (None, loro::event::Diff::List(items)) => {
                            let kept = match items.first() {
                                Some(loro::event::ListDiffItem::Retain { retain }) => *retain,
                                _ => 0,
                            };
                            parts.from = parts.from.min(kept);
                        }
                        _ => parts.from = 0,
                    }
                }
                _ => {
                    self.ids.insert(entry.clone());
                }
            }
        }
    }
}

#[derive(Default)]
struct ChangeLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

struct ChangeGuard<'a>(&'a ChangeLock);

thread_local! {
    static IMPORTING: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Importing(usize);

impl Importing {
    fn start(doc: &SessionDoc) -> Self {
        let at = doc as *const SessionDoc as usize;
        IMPORTING.with_borrow_mut(|docs| docs.push(at));
        Importing(at)
    }

    fn here(doc: &SessionDoc) -> bool {
        let at = doc as *const SessionDoc as usize;
        IMPORTING.with_borrow(|docs| docs.contains(&at))
    }
}

impl Drop for Importing {
    fn drop(&mut self) {
        IMPORTING.with_borrow_mut(|docs| {
            if let Some(i) = docs.iter().rposition(|at| *at == self.0) {
                docs.remove(i);
            }
        });
    }
}

impl ChangeLock {
    fn lock(&self) -> ChangeGuard<'_> {
        let me = std::thread::current().id();
        let mut owner = self.owner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match owner.0 {
                Some(holder) if holder == me => break,
                None => {
                    owner.0 = Some(me);
                    break;
                }
                Some(_) => owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner()),
            }
        }
        owner.1 += 1;
        ChangeGuard(self)
    }
}

impl Drop for ChangeGuard<'_> {
    fn drop(&mut self) {
        let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.0.free.notify_one();
        }
    }
}

pub struct SessionDoc {
    doc: LoroDoc,
    pub(crate) queue_rows: std::sync::Mutex<()>,
    entry_cache: std::sync::Mutex<EntryCache>,
    entry_changes: std::sync::Arc<std::sync::Mutex<EntryChanges>>,
    command_cache: std::sync::Mutex<ListCache<SessionCommandEntry>>,
    command_changes: std::sync::Arc<std::sync::Mutex<EntryChanges>>,
    keep_entries: std::sync::atomic::AtomicBool,
    entry_bytes: std::sync::atomic::AtomicUsize,
    command_bytes: std::sync::atomic::AtomicUsize,
    change: ChangeLock,
    _entry_events: loro::Subscription,
}

impl SessionDoc {
    pub fn from_doc(doc: LoroDoc) -> Self {
        let entry_changes = std::sync::Arc::new(std::sync::Mutex::new(EntryChanges::all()));
        let command_changes = std::sync::Arc::new(std::sync::Mutex::new(EntryChanges::all()));
        let (entries, commands) = (entry_changes.clone(), command_changes.clone());
        let events_doc = doc.clone();
        let _entry_events = doc.subscribe_root(std::sync::Arc::new(move |event| {
            let at = events_doc.state_frontiers();
            let mut seen = entries.lock().unwrap_or_else(|e| e.into_inner());
            seen.observe_list(&event, "messages");
            seen.at = Some(at.clone());
            drop(seen);
            let mut seen = commands.lock().unwrap_or_else(|e| e.into_inner());
            seen.observe_list(&event, "commands");
            seen.at = Some(at);
        }));
        Self {
            doc,
            queue_rows: std::sync::Mutex::new(()),
            entry_cache: Default::default(),
            entry_changes,
            command_cache: Default::default(),
            command_changes,
            keep_entries: std::sync::atomic::AtomicBool::new(true),
            entry_bytes: Default::default(),
            command_bytes: Default::default(),
            change: ChangeLock::default(),
            _entry_events,
        }
    }

    pub fn init(chat_id: &str) -> Result<Self, DocError> {
        let doc = LoroDoc::new();
        let meta = doc.get_map("meta");
        meta.insert("chatId", chat_id)?;
        meta.insert("schemaVersion", SESSION_SCHEMA_VERSION as i64)?;
        doc.commit();
        Ok(Self::from_doc(doc))
    }

    pub fn doc(&self) -> &LoroDoc {
        &self.doc
    }

    pub fn commit(&self) {
        let _change = self.change.lock();
        LoroDoc::commit(&self.doc);
    }

    pub fn import(&self, bytes: &[u8]) -> Result<loro::ImportStatus, LoroError> {
        let _change = self.change.lock();
        let _importing = Importing::start(self);
        self.doc.import(bytes)
    }

    pub fn import_with(&self, bytes: &[u8], origin: &str) -> Result<loro::ImportStatus, LoroError> {
        let _change = self.change.lock();
        let _importing = Importing::start(self);
        self.doc.import_with(bytes, origin)
    }

    fn pending_changes(&self) -> usize {
        if Importing::here(self) { 0 } else { self.doc.get_pending_txn_len() }
    }

    pub fn context_usage(&self) -> Option<zeron_proto::ContextUsage> {
        self.meta_json("contextUsage")
    }

    fn meta_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let loro::ValueOrContainer::Value(LoroValue::String(value)) =
            self.doc.get_map("meta").get(key)?
        else {
            return None;
        };
        serde_json::from_str(&value).ok()
    }

    pub fn update_context_usage(
        &self,
        tokens: Option<u64>,
        window: Option<u64>,
    ) -> Result<(), DocError> {
        let previous = self.context_usage().unwrap_or_default();
        let next = zeron_proto::ContextUsage {
            tokens: tokens.or(previous.tokens),
            window: window.filter(|n| *n > 0).or(previous.window),
        };
        if next != previous {
            self.doc
                .get_map("meta")
                .insert("contextUsage", serde_json::to_string(&next)?)?;
            self.commit();
        }
        Ok(())
    }

    pub fn session_stats(&self) -> Option<zeron_proto::SessionStats> {
        self.meta_json("sessionStats")
    }

    pub fn record_session_stats(&self, delta: &zeron_proto::SessionStats) -> Result<(), DocError> {
        if *delta == zeron_proto::SessionStats::default() {
            return Ok(());
        }
        let mut next = self.session_stats().unwrap_or_default();
        next.add(delta);
        self.doc
            .get_map("meta")
            .insert("sessionStats", serde_json::to_string(&next)?)?;
        self.commit();
        Ok(())
    }

    pub fn computer_generation(&self) -> u64 {
        match self.doc.get_map("meta").get("computerGeneration") {
            Some(loro::ValueOrContainer::Value(LoroValue::I64(value))) => value.max(0) as u64,
            _ => 0,
        }
    }

    pub fn set_computer_generation(&self, generation: u64) -> Result<(), DocError> {
        if generation <= self.computer_generation() {
            return Ok(());
        }
        self.doc
            .get_map("meta")
            .insert("computerGeneration", generation as i64)?;
        self.commit();
        Ok(())
    }

    pub fn clear_context_usage(&self) -> Result<(), DocError> {
        self.doc.get_map("meta").delete("contextUsage")?;
        self.commit();
        Ok(())
    }

    /// What a compaction cannot reclaim: the first context reading after a reset.
    pub fn context_baseline(&self) -> u64 {
        match self.doc.get_map("meta").get(CONTEXT_BASELINE) {
            Some(loro::ValueOrContainer::Value(LoroValue::I64(value))) => value.max(0) as u64,
            _ => 0,
        }
    }

    pub fn reset_context_baseline(&self) -> Result<(), DocError> {
        let meta = self.doc.get_map("meta");
        meta.insert(CONTEXT_BASELINE, BASELINE_PENDING)?;
        if meta.get(CONTEXT_ASKS).is_some() {
            meta.delete(CONTEXT_ASKS)?;
        }
        self.commit();
        Ok(())
    }

    pub fn context_asks(&self) -> Vec<zeron_proto::ContextAsk> {
        self.meta_json(CONTEXT_ASKS).unwrap_or_default()
    }

    pub fn record_context_ask(&self, ask: zeron_proto::ContextAsk) -> Result<(), DocError> {
        let mut asks = self.context_asks();
        asks.push(ask);
        self.doc
            .get_map("meta")
            .insert(CONTEXT_ASKS, serde_json::to_string(&asks)?)?;
        self.commit();
        Ok(())
    }

    pub fn clear_context_asks(&self) -> Result<(), DocError> {
        self.doc.get_map("meta").delete(CONTEXT_ASKS)?;
        self.commit();
        Ok(())
    }

    pub fn settle_context_baseline(&self, tokens: u64) -> Result<(), DocError> {
        let pending = matches!(
            self.doc.get_map("meta").get(CONTEXT_BASELINE),
            Some(loro::ValueOrContainer::Value(LoroValue::I64(
                BASELINE_PENDING
            )))
        );
        if pending && tokens > 0 {
            self.doc
                .get_map("meta")
                .insert(CONTEXT_BASELINE, tokens as i64)?;
            self.commit();
        }
        Ok(())
    }

    /// Delete every entry from the one with `entry_id` to the end, in raw
    /// list order (continuations included). Returns how many were removed;
    /// `Ok(0)` when no entry has that id.
    pub fn truncate_from(&self, entry_id: &str) -> Result<usize, DocError> {
        let messages = self.doc.get_list("messages");
        let raw: Vec<serde_json::Value> =
            serde_json::from_value(messages.get_deep_value().to_json_value())?;
        let Some(ix) = raw
            .iter()
            .position(|v| v.get("id").and_then(serde_json::Value::as_str) == Some(entry_id))
        else {
            return Ok(0);
        };
        let gone: Vec<&str> = raw[ix..].iter().filter_map(|v| v.get("id")?.as_str()).collect();
        self.cancel_taken(&gone)?;
        let len = raw.len() - ix;
        messages.delete(ix, len)?;
        self.commit();
        Ok(len)
    }

    /// The provider session that received a fork's copied history — a side
    /// chat's bootstrap is owed to any other session it continues in.
    pub fn fork_history_session(&self) -> Option<String> {
        match self.doc.get_map("meta").get("forkHistorySession") {
            Some(loro::ValueOrContainer::Value(LoroValue::String(s))) => Some(s.to_string()),
            _ => None,
        }
    }

    pub fn set_fork_history_session(&self, session_id: &str) -> Result<(), DocError> {
        if self.fork_history_session().as_deref() != Some(session_id) {
            self.doc
                .get_map("meta")
                .insert("forkHistorySession", session_id)?;
            self.commit();
        }
        Ok(())
    }

    pub fn provider_switched(&self) -> bool {
        matches!(
            self.doc.get_map("meta").get("providerSwitched"),
            Some(loro::ValueOrContainer::Value(LoroValue::Bool(true)))
        )
    }

    pub fn sent_by(&self) -> BTreeMap<String, serde_json::Value> {
        let Some(loro::ValueOrContainer::Value(LoroValue::String(value))) = self.doc.get_map("meta").get("sentBy")
        else {
            return BTreeMap::new();
        };
        serde_json::from_str(&value).unwrap_or_default()
    }

    pub fn mark_sent_by(&self, id: &str, by: serde_json::Value) -> Result<(), DocError> {
        let mut all = self.sent_by();
        all.insert(id.to_owned(), by);
        while all.len() > SENT_BY_KEPT {
            let oldest = all
                .iter()
                .min_by_key(|(_, v)| v.get("at").and_then(serde_json::Value::as_i64).unwrap_or(0))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => all.remove(&k),
                None => break,
            };
        }
        self.doc
            .get_map("meta")
            .insert("sentBy", serde_json::to_string(&all)?.as_str())?;
        self.commit();
        Ok(())
    }

    pub fn mark_provider_switched(&self) -> Result<(), DocError> {
        if !self.provider_switched() {
            self.doc.get_map("meta").insert("providerSwitched", true)?;
            self.commit();
        }
        Ok(())
    }

    pub fn provider_sessions(&self) -> BTreeMap<String, ProviderSessionMark> {
        let Some(loro::ValueOrContainer::Value(LoroValue::String(value))) =
            self.doc.get_map("meta").get("providerSessions")
        else {
            return BTreeMap::new();
        };
        serde_json::from_str(&value).unwrap_or_default()
    }

    pub fn provider_session(&self, harness: &str) -> Option<ProviderSessionMark> {
        self.provider_sessions().remove(harness)
    }

    pub fn set_provider_session(
        &self,
        harness: &str,
        mark: &ProviderSessionMark,
    ) -> Result<(), DocError> {
        let mut marks = self.provider_sessions();
        if marks.get(harness) == Some(mark) {
            return Ok(());
        }
        marks.insert(harness.to_owned(), mark.clone());
        self.doc
            .get_map("meta")
            .insert("providerSessions", serde_json::to_string(&marks)?)?;
        self.commit();
        Ok(())
    }

    pub fn chat_id(&self) -> Option<String> {
        match self.doc.get_map("meta").get("chatId") {
            Some(loro::ValueOrContainer::Value(LoroValue::String(s))) => Some(s.to_string()),
            _ => None,
        }
    }

    pub fn push_message(&self, entry: &SessionMessageEntry) -> Result<(), DocError> {
        let messages = self.doc.get_list("messages");
        let map = messages.push_container(LoroMap::new())?;
        write_entry_scalar_fields(&map, entry)?;
        let parts = map.insert_container("parts", LoroList::new())?;
        for part in &entry.parts {
            push_part(&parts, part)?;
        }
        self.commit();
        Ok(())
    }

    pub fn insert_message_before_last(&self, from_end: usize, entry: &SessionMessageEntry) -> Result<(), DocError> {
        let messages = self.doc.get_list("messages");
        let at = messages.len().saturating_sub(from_end);
        let map = messages.insert_container(at, LoroMap::new())?;
        write_entry_scalar_fields(&map, entry)?;
        let parts = map.insert_container("parts", LoroList::new())?;
        for part in &entry.parts {
            push_part(&parts, part)?;
        }
        self.commit();
        Ok(())
    }

    pub fn read_entries(&self) -> Result<Vec<SessionMessageEntry>, DocError> {
        Ok(self.read_entries_shared()?.iter().map(|e| (**e).clone()).collect())
    }

    pub fn read_entries_shared(
        &self,
    ) -> Result<Vec<std::sync::Arc<SessionMessageEntry>>, DocError> {
        let mut cache = self.entry_cache.lock().unwrap_or_else(|e| e.into_inner());
        let keep = self.keep_entries.load(std::sync::atomic::Ordering::Acquire);
        let read = self.read_entry_list(&mut cache, &self.entry_changes, keep);
        self.entry_bytes.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
        Ok(read)
    }

    pub fn set_keep_read_cache(&self, keep: bool) {
        self.keep_entries.store(keep, std::sync::atomic::Ordering::Release);
        if !keep {
            self.forget_cached_entries();
        }
    }

    pub fn forget_cached_entries(&self) {
        let mut cache = self.entry_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.clear();
        self.entry_bytes.store(0, std::sync::atomic::Ordering::Relaxed);
        self.entry_changes.lock().unwrap_or_else(|e| e.into_inner()).all = true;
    }

    pub fn cached_bytes(&self) -> usize {
        self.entry_bytes.load(std::sync::atomic::Ordering::Relaxed)
            + self.command_bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn entries_read(&self) -> usize {
        self.entry_cache.lock().unwrap_or_else(|e| e.into_inner()).reads
    }

    pub fn drop_read_cache(&self) {
        self.forget_cached_entries();
    }

    pub fn entries_cached(&self) -> usize {
        self.entry_cache.lock().unwrap_or_else(|e| e.into_inner()).items.len()
    }

    pub fn read_entries_whole(&self) -> Result<Vec<SessionMessageEntry>, DocError> {
        let messages = self
            .doc
            .get_list("messages")
            .get_deep_value()
            .to_json_value();
        let raw: Vec<serde_json::Value> = serde_json::from_value(messages)?;
        Ok(raw
            .into_iter()
            .filter_map(|v| match entry_from_json(v) {
                Ok(entry) => Some(entry),
                Err(err) => {
                    tracing::warn!(
                        chat = %self.chat_id().unwrap_or_default(),
                        error = %err,
                        "skipping unsalvageable transcript entry"
                    );
                    None
                }
            })
            .collect())
    }

    /// Joined entry count and prose preview without expanding historical parts.
    pub fn thread_summary(&self) -> Result<serde_json::Value, DocError> {
        use loro::{Container, ValueOrContainer};
        let groups = message_groups(&self.doc);
        let Some((last, segments)) = groups.last() else {
            return Ok(serde_json::json!({"entryCount": 0, "lastRole": null, "lastText": null}));
        };
        let mut preview = String::new();
        let mut remaining = 121;
        'segments: for segment in segments {
            for part in text_parts(segment) {
                if !preview.is_empty() {
                    preview.push('\n');
                    remaining -= 1;
                }
                let text = match part.get("text") {
                    Some(ValueOrContainer::Container(Container::Text(text))) => {
                        text.slice(0, remaining.min(text.len_unicode()))?
                    }
                    Some(ValueOrContainer::Value(LoroValue::String(text))) => {
                        text.chars().take(remaining).collect()
                    }
                    _ => String::new(),
                };
                remaining -= text.chars().count();
                preview.push_str(&text);
                if remaining == 0 {
                    break 'segments;
                }
            }
        }
        if preview.chars().count() > 120 {
            preview = preview.chars().take(120).collect();
            preview.push('…');
        }
        Ok(
            serde_json::json!({"entryCount": groups.len(), "lastRole": last.role, "lastText": preview}),
        )
    }

    /// Find a completed assistant without materializing message parts. A
    /// caller's previous match remains usable only while that slot still
    /// holds a completed assistant (rewinds and imports can replace it).
    pub fn completed_assistant_index(&self, previous: Option<usize>) -> Option<usize> {
        let messages = self.doc.get_list("messages");
        let complete = |index| {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(index)
            else {
                return false;
            };
            matches!(entry.get("role"), Some(loro::ValueOrContainer::Value(LoroValue::String(role))) if role.as_str() == "assistant")
                && matches!(entry.get("status"), Some(loro::ValueOrContainer::Value(LoroValue::String(status))) if status.as_str() == "complete")
        };
        previous
            .filter(|&index| complete(index))
            .or_else(|| (0..messages.len()).rev().find(|&index| complete(index)))
    }

    /// [`Self::read_entries`], paying only for the entries `changed` names
    /// (and any `cache` hasn't seen): the rest come from `cache`, which this
    /// leaves holding every entry read. A commit in a long chat then costs
    /// the entries it touched, not the transcript.
    ///
    /// `changed` must name every entry changed since `cache` was filled (see
    /// [`EntryChanges::observe`]); `changed.all` refills it whole.
    pub fn read_entries_cached(
        &self,
        cache: &mut EntryCache,
        changed: EntryChanges,
    ) -> Vec<std::sync::Arc<SessionMessageEntry>> {
        let changed = std::sync::Mutex::new(changed);
        self.read_entry_list(cache, &changed, true)
    }

    fn read_entry_list(
        &self,
        cache: &mut EntryCache,
        changes: &std::sync::Mutex<EntryChanges>,
        keep: bool,
    ) -> Vec<std::sync::Arc<SessionMessageEntry>> {
        let parse = |value: serde_json::Value| {
            let listed = value["parts"]
                .as_array()
                .filter(|_| value["id"].is_string())
                .map(Vec::len);
            let entry = self.parse_entry(value);
            let placed = entry
                .as_ref()
                .is_some_and(|entry| Some(entry.parts.len()) == listed);
            (entry.map(std::sync::Arc::new), placed)
        };
        self.read_list_cached(
            "messages",
            cache,
            changes,
            keep,
            parse,
            |id, held, changed| self.reread_parts(id, held, changed).is_some(),
        )
    }

    /// Brings a held entry up to date by reading only the parts that changed. `None` when it has to
    /// be read whole.
    fn reread_parts(
        &self,
        id: &loro::ContainerID,
        held: &mut Held<std::sync::Arc<SessionMessageEntry>>,
        changed: &PartChanges,
    ) -> Option<()> {
        use loro::{Container, ValueOrContainer};
        use std::sync::Arc;
        let entry = held.parsed.as_mut().filter(|_| held.placed)?;
        let Some(Container::Map(map)) = self.doc.get_container(id.clone()) else {
            return None;
        };
        let Some(ValueOrContainer::Container(Container::List(list))) = map.get("parts") else {
            return None;
        };
        let bytes_of = |part: &MessagePart| {
            to_doc_part(part)
                .ok()
                .and_then(|part| serde_json::to_value(part).ok())
                .map_or(0, |value| json_bytes(&value))
        };
        let had = entry.parts.len();
        let read = changed.read(had, list.len(), |at| {
            let Some(ValueOrContainer::Container(Container::Map(part))) = list.get(at) else {
                return None;
            };
            let part = serde_json::from_value(part.get_deep_value().to_json_value()).ok()?;
            Some(from_doc_part(part))
        })?;
        let replaced: usize = changed
            .read(had, had, |at| Some(bytes_of(&entry.parts[at])))?
            .iter()
            .sum();
        held.bytes = held.bytes.saturating_sub(replaced) + read.iter().map(bytes_of).sum::<usize>();
        let before = held.before.take();
        if Arc::get_mut(entry).is_none() {
            // Readers keep the last value to compare with the next, so the one before it is free
            // again: bringing that up to date saves copying every part for each word.
            let next = match before {
                Some((mut old, missed)) if Arc::strong_count(&old) == 1 => {
                    let parts =
                        missed.read(old.parts.len(), had, |at| Some(entry.parts[at].clone()))?;
                    missed.write(&mut Arc::make_mut(&mut old).parts, parts);
                    old
                }
                _ => Arc::new(SessionMessageEntry::clone(entry)),
            };
            held.before = Some((std::mem::replace(entry, next), changed.clone()));
        }
        changed.write(&mut Arc::make_mut(entry).parts, read);
        Some(())
    }

    fn read_list_cached<T: Clone>(
        &self,
        root: &str,
        cache: &mut ListCache<T>,
        changes: &std::sync::Mutex<EntryChanges>,
        keep: bool,
        parse: impl Fn(serde_json::Value) -> (Option<T>, bool),
        reread: impl Fn(&loro::ContainerID, &mut Held<T>, &PartChanges) -> bool,
    ) -> Vec<T> {
        for _ in 0..3 {
            let (now, changed) = {
                let _change = self.change.lock();
                (
                    self.doc.state_frontiers(),
                    std::mem::take(&mut *changes.lock().unwrap_or_else(|e| e.into_inner())),
                )
            };
            let trusted = keep
                && !changed.all
                && self.pending_changes() == 0
                && (cache.read_at.as_ref() == Some(&now) || changed.at.as_ref() == Some(&now));
            if trusted {
                for id in &changed.ids {
                    if let Some(held) = cache.items.remove(id) {
                        cache.bytes -= held.bytes;
                    }
                }
                for (id, parts) in &changed.parts {
                    let Some(mut held) = cache.items.remove(id) else {
                        continue;
                    };
                    cache.bytes -= held.bytes;
                    if reread(id, &mut held, parts) {
                        cache.reads += 1;
                        cache.bytes += held.bytes;
                        cache.items.insert(id.clone(), held);
                    }
                }
            } else {
                cache.clear();
            }
            let out = self.read_items(root, cache, &parse, keep);
            if self.pending_changes() == 0 && self.doc.state_frontiers() == now {
                cache.read_at = keep.then_some(now);
                return out;
            }
            cache.clear();
            changes.lock().unwrap_or_else(|e| e.into_inner()).all = true;
        }
        cache.clear();
        changes.lock().unwrap_or_else(|e| e.into_inner()).all = true;
        let LoroValue::List(items) = self.doc.get_list(root).get_deep_value() else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| parse(item.to_json_value()).0)
            .collect()
    }

    fn read_items<T: Clone>(
        &self,
        root: &str,
        cache: &mut ListCache<T>,
        parse: &impl Fn(serde_json::Value) -> (Option<T>, bool),
        keep: bool,
    ) -> Vec<T> {
        let LoroValue::List(items) = self.doc.get_list(root).get_value() else {
            return Vec::new();
        };
        let mut kept = std::collections::HashMap::with_capacity(if keep { items.len() } else { 0 });
        let mut bytes = 0;
        let mut out = Vec::with_capacity(items.len());
        for item in items.iter() {
            let parsed = match item {
                LoroValue::Container(id) => {
                    let held = match cache.items.remove(id) {
                        Some(held) => held,
                        None => {
                            cache.reads += 1;
                            let (parsed, placed, bytes) = match self.doc.get_container(id.clone()) {
                                Some(loro::Container::Map(map)) => {
                                    let value = map.get_deep_value().to_json_value();
                                    let bytes = json_bytes(&value);
                                    let (parsed, placed) = parse(value);
                                    (parsed, placed, bytes)
                                }
                                _ => (None, false, 0),
                            };
                            Held {
                                parsed,
                                bytes,
                                placed,
                                before: None,
                            }
                        }
                    };
                    let copy = held.parsed.clone();
                    if keep {
                        bytes += held.bytes * (1 + usize::from(held.before.is_some()));
                        kept.insert(id.clone(), held);
                    }
                    copy
                }
                other => parse(other.to_json_value()).0,
            };
            out.extend(parsed);
        }
        cache.items = kept;
        cache.bytes = bytes;
        out
    }

    fn parse_entry(&self, value: serde_json::Value) -> Option<SessionMessageEntry> {
        match entry_from_json(value) {
            Ok(entry) => Some(entry),
            Err(err) => {
                tracing::warn!(
                    chat = %self.chat_id().unwrap_or_default(),
                    error = %err,
                    "skipping unsalvageable transcript entry"
                );
                None
            }
        }
    }

    pub fn read_opening_tail(
        &self,
        max_parts: usize,
    ) -> Result<Vec<SessionMessageEntry>, DocError> {
        use loro::{Container, ValueOrContainer};
        let messages = self.doc.get_list("messages");
        let mut remaining = max_parts;
        let mut entries = Vec::new();
        for index in (0..messages.len()).rev() {
            if remaining == 0 {
                break;
            }
            let Some(ValueOrContainer::Container(Container::Map(map))) = messages.get(index) else {
                continue;
            };
            let mut value = map.get_value().to_json_value();
            let mut tail = Vec::new();
            if let Some(ValueOrContainer::Container(Container::List(parts))) = map.get("parts") {
                let count = remaining.min(parts.len());
                for part_index in parts.len().saturating_sub(count)..parts.len() {
                    if let Some(part) = parts.get(part_index) {
                        tail.push(part.get_deep_value().to_json_value());
                    }
                }
                remaining -= count.max(1).min(remaining);
            } else {
                remaining -= 1;
            }
            value["parts"] = serde_json::Value::Array(tail);
            if let Ok(entry) = entry_from_json(value) {
                entries.push(entry);
            }
        }
        entries.reverse();
        if let Some(first) = entries.first_mut()
            && let Some(root) = first.continuation_of.take()
        {
            first.id = root;
        }
        Ok(join_continuation_entries(entries))
    }

    pub fn read_newest_entries(
        &self,
        max_entries: usize,
        max_parts: usize,
    ) -> Result<Vec<SessionMessageEntry>, DocError> {
        use loro::{Container, ValueOrContainer};
        let messages = self.doc.get_list("messages");
        let reach = max_entries.saturating_mul(4).max(max_entries + 16);
        let mut parts_read = 0usize;
        let mut entries = Vec::new();
        let mut roots = std::collections::HashSet::new();
        let mut missing = std::collections::HashSet::new();
        for (scanned, index) in (0..messages.len()).rev().enumerate() {
            if scanned >= reach || (entries.len() >= max_entries && missing.is_empty()) {
                break;
            }
            let value = match messages.get(index) {
                Some(ValueOrContainer::Container(Container::Map(map))) => {
                    let parts = match map.get("parts") {
                        Some(ValueOrContainer::Container(Container::List(parts))) => parts.len(),
                        _ => 0,
                    };
                    if parts_read + parts > max_parts {
                        break;
                    }
                    parts_read += parts;
                    map.get_deep_value().to_json_value()
                }
                Some(ValueOrContainer::Value(value)) => value.to_json_value(),
                _ => continue,
            };
            let Some(entry) = self.parse_entry(value) else { continue };
            match &entry.continuation_of {
                Some(root) if !roots.contains(root) => {
                    missing.insert(root.clone());
                }
                Some(_) => {}
                None => {
                    missing.remove(&entry.id);
                    roots.insert(entry.id.clone());
                }
            }
            entries.push(entry);
        }
        entries.reverse();
        entries.retain(|e| e.continuation_of.as_ref().is_none_or(|root| roots.contains(root)));
        Ok(join_continuation_entries(entries))
    }

    pub fn read_commands(&self) -> Result<Vec<SessionCommandEntry>, DocError> {
        let mut cache = self.command_cache.lock().unwrap_or_else(|e| e.into_inner());
        let parse = |value| match serde_json::from_value(value) {
            Ok(entry) => (Some(entry), false),
            Err(err) => {
                tracing::warn!(error = %err, "skipping malformed command entry");
                (None, false)
            }
        };
        let read = self.read_list_cached(
            "commands",
            &mut cache,
            &self.command_changes,
            true,
            parse,
            |_, _, _| false,
        );
        self.command_bytes.store(cache.bytes, std::sync::atomic::Ordering::Relaxed);
        Ok(read)
    }

    pub fn read_commands_whole(&self) -> Result<Vec<SessionCommandEntry>, DocError> {
        let commands = self
            .doc
            .get_list("commands")
            .get_deep_value()
            .to_json_value();
        let raw: Vec<serde_json::Value> = serde_json::from_value(commands)?;
        Ok(raw
            .into_iter()
            .filter_map(|v| match serde_json::from_value(v) {
                Ok(entry) => Some(entry),
                Err(err) => {
                    tracing::warn!(error = %err, "skipping malformed command entry");
                    None
                }
            })
            .collect())
    }

    /// Field by field: every transcript frame asks, and `read_commands` would copy each prompt.
    pub fn command_rejections(&self) -> Vec<crate::transcript_delta::CommandRejection> {
        let field = |map: &LoroMap, key: &str| match map.get(key) {
            Some(loro::ValueOrContainer::Value(LoroValue::String(value))) => {
                Some(value.to_string())
            }
            _ => None,
        };
        let rejected = serde_json::to_value(SessionCommandStatus::Rejected).unwrap_or_default();
        let commands = self.doc.get_list("commands");
        (0..commands.len())
            .filter_map(|i| {
                let Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) =
                    commands.get(i)
                else {
                    return None;
                };
                (field(&map, "status").as_deref() == rejected.as_str()).then(|| {
                    crate::transcript_delta::CommandRejection {
                        command_id: field(&map, "id").unwrap_or_default(),
                        reason: field(&map, "resolution").unwrap_or_default(),
                    }
                })
            })
            .collect()
    }

    /// Append a command entry (rule 1: own entries only, append-only).
    pub fn queue_command(&self, entry: &SessionCommandEntry) -> Result<(), DocError> {
        let commands = self.doc.get_list("commands");
        let map = commands.push_container(LoroMap::new())?;
        map.insert("id", entry.id.as_str())?;
        map.insert(
            "kind",
            serde_json::to_value(entry.kind())?
                .as_str()
                .ok_or_else(|| DocError::Schema("kind not a string".into()))?,
        )?;
        map.insert(
            "payload",
            loro_value_from_json(&serde_json::to_value(&entry.payload)?),
        )?;
        map.insert("issuedBy", entry.issued_by.as_str())?;
        map.insert("issuedAt", entry.issued_at)?;
        if let Some(based_on) = &entry.based_on {
            map.insert(
                "basedOn",
                loro_value_from_json(&serde_json::to_value(based_on)?),
            )?;
        }
        if let Some(expires_at) = entry.expires_at {
            map.insert("expiresAt", expires_at)?;
        }
        if let Some(generation) = entry.computer_generation {
            map.insert("computerGeneration", generation as i64)?;
        }
        map.insert(
            "status",
            serde_json::to_value(entry.status)?
                .as_str()
                .ok_or_else(|| DocError::Schema("status not a string".into()))?,
        )?;
        self.commit();
        Ok(())
    }

    /// The host had taken these messages and they are taken back: who sent one no longer waits for it.
    pub(crate) fn cancel_taken(&self, messages: &[&str]) -> Result<(), DocError> {
        for command in self.read_commands()? {
            if command.status == SessionCommandStatus::Applied
                && command.payload.message_id().is_some_and(|id| messages.contains(&id))
            {
                self.set_command_status(&command.id, SessionCommandStatus::Cancelled, None)?;
            }
        }
        Ok(())
    }

    pub fn set_command_status(
        &self,
        command_id: &str,
        status: SessionCommandStatus,
        resolution: Option<&str>,
    ) -> Result<(), DocError> {
        let commands = self.doc.get_list("commands");
        for i in 0..commands.len() {
            if let Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) =
                commands.get(i)
            {
                let id_matches = matches!(
                    map.get("id"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == command_id
                );
                if id_matches {
                    map.insert(
                        "status",
                        serde_json::to_value(status)?
                            .as_str()
                            .ok_or_else(|| DocError::Schema("status not a string".into()))?,
                    )?;
                    if let Some(r) = resolution {
                        map.insert("resolution", r)?;
                    }
                    self.commit();
                    return Ok(());
                }
            }
        }
        Err(DocError::Schema(format!("command {command_id} not found")))
    }

    pub fn set_message_status(
        &self,
        message_id: &str,
        status: MessageStatus,
    ) -> Result<bool, DocError> {
        let messages = self.doc.get_list("messages");
        for i in 0..messages.len() {
            if let Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) =
                messages.get(i)
            {
                let id_matches = matches!(
                    map.get("id"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == message_id
                );
                if id_matches {
                    map.insert("status", status_str(status))?;
                    self.commit();
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn append_error_part(
        &self,
        message_id: &str,
        part_id: &str,
        message: &str,
    ) -> Result<bool, DocError> {
        self.append_part(
            message_id,
            &MessagePart::Error {
                id: part_id.to_string(),
                message: crate::parts::cap_utf8_bytes(
                    message,
                    crate::parts::ERROR_MESSAGE_MAX_BYTES,
                ),
            },
        )
    }

    fn entry_parts(&self, message_id: &str) -> Option<LoroList> {
        let messages = self.doc.get_list("messages");
        (0..messages.len()).find_map(|i| {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(i)
            else {
                return None;
            };
            let id_matches = matches!(
                entry.get("id"),
                Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == message_id
            );
            match entry.get("parts") {
                Some(loro::ValueOrContainer::Container(loro::Container::List(parts)))
                    if id_matches =>
                {
                    Some(parts)
                }
                _ => None,
            }
        })
    }

    fn part_map(parts: &LoroList, part_id: &str) -> Option<LoroMap> {
        (0..parts.len()).find_map(|j| match parts.get(j) {
            Some(loro::ValueOrContainer::Container(loro::Container::Map(part)))
                if matches!(
                    part.get("id"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == part_id
                ) =>
            {
                Some(part)
            }
            _ => None,
        })
    }

    /// Append `part` to an existing entry, idempotent per part id. Returns
    /// `false` when no entry matches.
    pub fn append_part(&self, message_id: &str, part: &MessagePart) -> Result<bool, DocError> {
        let Some(parts) = self.entry_parts(message_id) else {
            return Ok(false);
        };
        // Idempotent per part id (recovery may re-run on a crash loop).
        if Self::part_map(&parts, part.id()).is_none() {
            push_part(&parts, part)?;
            self.commit();
        }
        Ok(true)
    }

    pub fn update_record_part(
        &self,
        message_id: &str,
        part: &MessagePart,
    ) -> Result<bool, DocError> {
        let doc_part = to_doc_part(part)?;
        let (key, value) = match (&doc_part.classifier, &doc_part.compaction) {
            (Some(value), _) => ("classifier", value),
            (None, Some(value)) => ("compaction", value),
            (None, None) => return Ok(false),
        };
        let Some(map) = self
            .entry_parts(message_id)
            .and_then(|parts| Self::part_map(&parts, &doc_part.id))
        else {
            return Ok(false);
        };
        map.insert(key, loro_value_from_json(value))?;
        self.commit();
        Ok(true)
    }

    /// Mark the input part carrying `request_id` resolved, wherever it lives
    /// (input parts store the request id as their part id). The live-run path
    /// resolves through the entry fold; this direct write is for answers to a
    /// question whose run already died — no fold owns the entry anymore.
    /// Returns `false` when no such part exists.
    pub fn resolve_input(
        &self,
        request_id: &str,
        answers: Option<&[zeron_proto::UserInputAnswer]>,
        now_ms: i64,
    ) -> Result<bool, DocError> {
        let messages = self.doc.get_list("messages");
        for i in 0..messages.len() {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(i)
            else {
                continue;
            };
            let Some(loro::ValueOrContainer::Container(loro::Container::List(parts))) =
                entry.get("parts")
            else {
                continue;
            };
            for j in 0..parts.len() {
                let Some(loro::ValueOrContainer::Container(loro::Container::Map(part))) =
                    parts.get(j)
                else {
                    continue;
                };
                let is_input = matches!(
                    part.get("kind"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == "input"
                );
                let id_matches = matches!(
                    part.get("id"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == request_id
                );
                if is_input && id_matches {
                    part.insert("resolved", true)?;
                    if part.get("answeredAtMs").is_none() {
                        part.insert("answeredAtMs", now_ms)?;
                    }
                    if let Some(answers) = answers {
                        part.insert(
                            "answers",
                            loro_value_from_json(&serde_json::to_value(answers)?),
                        )?;
                    }
                    self.commit();
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn close_html_pages(&self, titles: &[String]) -> Result<usize, DocError> {
        let keys: Vec<String> = titles
            .iter()
            .map(|t| zeron_proto::html_render::title_key(t))
            .collect();
        self.update_html_pages(|_, page| {
            if page.closed || !keys.contains(&zeron_proto::html_render::title_key(&page.title)) {
                return false;
            }
            page.closed = true;
            true
        })
    }

    /// Hands every agent page's part id and reference to `change`, and writes back those it says it changed.
    pub fn update_html_pages(
        &self,
        mut change: impl FnMut(&str, &mut zeron_proto::html_render::HtmlRenderRef) -> bool,
    ) -> Result<usize, DocError> {
        let messages = self.doc.get_list("messages");
        let mut changed = 0;
        for i in 0..messages.len() {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(i)
            else {
                continue;
            };
            let Some(loro::ValueOrContainer::Container(loro::Container::List(parts))) =
                entry.get("parts")
            else {
                continue;
            };
            for j in 0..parts.len() {
                let Some(loro::ValueOrContainer::Container(loro::Container::Map(part))) =
                    parts.get(j)
                else {
                    continue;
                };
                let Some(loro::ValueOrContainer::Value(page)) = part.get("htmlRender") else {
                    continue;
                };
                let Ok(mut page) = serde_json::from_value::<zeron_proto::html_render::HtmlRenderRef>(page.to_json_value()) else {
                    continue;
                };
                let id = match part.get("id") {
                    Some(loro::ValueOrContainer::Value(LoroValue::String(id))) => id.to_string(),
                    _ => String::new(),
                };
                if change(&id, &mut page) {
                    part.insert("htmlRender", loro_value_from_json(&serde_json::to_value(&page)?))?;
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.commit();
        }
        Ok(changed)
    }

    /// Update a subagent SPAWN CHIP (a tool part) in place, wherever it
    /// lives: `resolved`-style stamping for the eager-done world, where the
    /// chip's entry is usually already finished by the time the background
    /// subagent produces its lifecycle. Searched from the NEWEST entry back
    /// (the chip belongs to a recent turn). `None` fields are left as-is.
    pub fn update_subagent_chip(
        &self,
        part_id: &str,
        subagent_ref: Option<&str>,
        status: Option<&str>,
        tail: Option<&str>,
    ) -> Result<bool, DocError> {
        let Some(part) = self.newest_tool_part(part_id).filter(is_spawn_part) else {
            return Ok(false);
        };
        if let Some(r) = subagent_ref {
            part.insert("subagentRef", r)?;
        }
        if let Some(s) = status {
            part.insert("subagentStatus", s)?;
        }
        if let Some(t) = tail {
            part.insert("subagentTail", t)?;
        }
        self.commit();
        Ok(true)
    }

    pub fn has_subagent_spawn(&self, part_id: &str) -> bool {
        self.newest_tool_part(part_id)
            .is_some_and(|part| is_spawn_part(&part))
    }

    fn newest_tool_part(&self, part_id: &str) -> Option<LoroMap> {
        let messages = self.doc.get_list("messages");
        for i in (0..messages.len()).rev() {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(i)
            else {
                continue;
            };
            let Some(loro::ValueOrContainer::Container(loro::Container::List(parts))) =
                entry.get("parts")
            else {
                continue;
            };
            for j in 0..parts.len() {
                let Some(loro::ValueOrContainer::Container(loro::Container::Map(part))) =
                    parts.get(j)
                else {
                    continue;
                };
                let is_tool = matches!(
                    part.get("kind"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == "tool"
                );
                let id_matches = matches!(
                    part.get("id"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == part_id
                );
                if is_tool && id_matches {
                    return Some(part);
                }
            }
        }
        None
    }

    pub fn suppress_tool_parts_by_execution_keys(
        &self,
        execution_keys: &[&str],
    ) -> Result<bool, DocError> {
        if execution_keys.is_empty() {
            return Ok(false);
        }
        let messages = self.doc.get_list("messages");
        let redacted_call = serde_json::to_value(&zeron_proto::ToolCall::Exec {
            command: "zeron [redacted]".into(),
        })?;
        let mut mutated = false;
        for i in 0..messages.len() {
            let Some(loro::ValueOrContainer::Container(loro::Container::Map(entry))) =
                messages.get(i)
            else {
                continue;
            };
            let Some(loro::ValueOrContainer::Container(loro::Container::List(parts))) =
                entry.get("parts")
            else {
                continue;
            };
            for j in 0..parts.len() {
                let Some(loro::ValueOrContainer::Container(loro::Container::Map(part))) =
                    parts.get(j)
                else {
                    continue;
                };
                let is_tool = matches!(
                    part.get("kind"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s))) if s.as_str() == "tool"
                );
                if !is_tool {
                    continue;
                }
                let matches_key = matches!(
                    part.get("executionKey"),
                    Some(loro::ValueOrContainer::Value(LoroValue::String(s)))
                        if execution_keys.iter().any(|k| *k == s.as_str())
                );
                if !matches_key {
                    continue;
                }
                let already_suppressed = matches!(
                    part.get("privacySuppressed"),
                    Some(loro::ValueOrContainer::Value(LoroValue::Bool(true)))
                );
                if !already_suppressed {
                    part.insert("privacySuppressed", true)?;
                    part.insert("call", loro_value_from_json(&redacted_call))?;
                    for key in [
                        "output",
                        "outputRef",
                        "outputBytes",
                        "exitCode",
                        "outputTruncated",
                        "outputLines",
                        "diff",
                        "diffRef",
                        "diffStats",
                    ] {
                        if part.get(key).is_some() {
                            let _ = part.delete(key);
                        }
                    }
                    mutated = true;
                }
            }
        }
        if mutated {
            self.commit();
        }
        Ok(mutated)
    }

    pub fn export_snapshot(&self) -> Result<Vec<u8>, DocError> {
        self.export(ExportMode::Snapshot)
            .map_err(|e| DocError::Schema(e.to_string()))
    }

    pub fn export(&self, mode: ExportMode<'_>) -> Result<Vec<u8>, loro::LoroEncodeError> {
        let _change = self.change.lock();
        self.doc.export(mode)
    }
}

fn is_spawn_part(part: &LoroMap) -> bool {
    part.get("call")
        .and_then(|v| match v {
            loro::ValueOrContainer::Value(v) => serde_json::to_value(v).ok(),
            _ => None,
        })
        .and_then(|j| serde_json::from_value::<zeron_proto::ToolCall>(j).ok())
        .is_some_and(|c| c.is_subagent_spawn())
}

fn write_entry_scalar_fields(map: &LoroMap, entry: &SessionMessageEntry) -> Result<(), DocError> {
    map.insert("id", entry.id.as_str())?;
    map.insert(
        "role",
        match entry.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
        },
    )?;
    map.insert("createdAt", entry.created_at)?;
    map.insert("deviceId", entry.device_id.as_str())?;
    if let Some(status) = entry.status {
        map.insert("status", status_str(status))?;
    }
    if let Some(continuation_of) = &entry.continuation_of {
        map.insert("continuationOf", continuation_of.as_str())?;
    }
    if let Some(from_chat_id) = &entry.from_chat_id {
        map.insert("fromChatId", from_chat_id.as_str())?;
    }
    if entry.fork_import {
        map.insert("forkImport", true)?;
    }
    if let Some(request_id) = &entry.answers_request_id {
        map.insert("answersRequestId", request_id.as_str())?;
    }
    if let Some(duration_ms) = entry.duration_ms {
        map.insert("durationMs", duration_ms)?;
    }
    Ok(())
}

fn status_str(status: MessageStatus) -> &'static str {
    match status {
        MessageStatus::Streaming => "streaming",
        MessageStatus::Complete => "complete",
        MessageStatus::Aborted => "aborted",
    }
}

fn push_part(parts: &LoroList, part: &MessagePart) -> Result<(), DocError> {
    let map = parts.push_container(LoroMap::new())?;
    let doc_part = to_doc_part(part)?;
    map.insert("id", doc_part.id.as_str())?;
    map.insert("kind", doc_part.kind.as_str())?;
    if let Some(text) = &doc_part.text {
        let t = map.insert_container("text", LoroText::new())?;
        t.insert(0, text)?;
    }
    if let Some(reasoning) = &doc_part.reasoning {
        let t = map.insert_container("reasoning", LoroText::new())?;
        t.insert(0, reasoning)?;
    }
    if let Some(handoff) = &doc_part.handoff {
        map.insert("handoff", handoff.as_str())?;
    }
    if let Some(harness) = &doc_part.harness {
        map.insert("harness", loro_value_from_json(&serde_json::to_value(harness)?))?;
    }
    for (key, value) in [
        ("path", &doc_part.path),
        ("name", &doc_part.name),
        ("mimeType", &doc_part.mime_type),
    ] {
        if let Some(value) = value {
            map.insert(key, value.as_str())?;
        }
    }
    if let Some(call) = &doc_part.call {
        map.insert("call", loro_value_from_json(call))?;
    }
    if let Some(is_error) = doc_part.is_error {
        map.insert("isError", is_error)?;
    }
    if let Some(questions) = &doc_part.questions {
        map.insert("questions", loro_value_from_json(questions))?;
    }
    if let Some(answers) = &doc_part.answers {
        map.insert("answers", loro_value_from_json(answers))?;
    }
    if let Some(resolved) = doc_part.resolved {
        map.insert("resolved", resolved)?;
    }
    if let Some(at) = doc_part.asked_at_ms {
        map.insert("askedAtMs", at)?;
    }
    if let Some(at) = doc_part.answered_at_ms {
        map.insert("answeredAtMs", at)?;
    }
    if let Some(message) = &doc_part.message {
        map.insert("message", message.as_str())?;
    }
    for (key, value) in [
        ("sourceChatId", &doc_part.source_chat_id),
        ("sourceTitle", &doc_part.source_title),
        ("fromModel", &doc_part.from_model),
        ("toModel", &doc_part.to_model),
        ("handoffKind", &doc_part.handoff_kind),
        ("fromProvider", &doc_part.from_provider),
        ("toProvider", &doc_part.to_provider),
        ("fromHarness", &doc_part.from_harness),
        ("toHarness", &doc_part.to_harness),
    ] {
        if let Some(value) = value {
            map.insert(key, value.as_str())?;
        }
    }
    if let Some(output) = &doc_part.output {
        map.insert("output", output.as_str())?;
    }
    if let Some(diff) = &doc_part.diff {
        map.insert("diff", loro_value_from_json(diff))?;
    }
    if let Some(output_ref) = &doc_part.output_ref {
        map.insert("outputRef", output_ref.as_str())?;
    }
    if let Some(output_bytes) = doc_part.output_bytes {
        map.insert("outputBytes", output_bytes as i64)?;
    }
    if let Some(diff_ref) = &doc_part.diff_ref {
        map.insert("diffRef", diff_ref.as_str())?;
    }
    if let Some(diff_stats) = &doc_part.diff_stats {
        map.insert("diffStats", loro_value_from_json(diff_stats))?;
    }
    if let Some(subagent_ref) = &doc_part.subagent_ref {
        map.insert("subagentRef", subagent_ref.as_str())?;
    }
    if let Some(subagent_status) = &doc_part.subagent_status {
        map.insert("subagentStatus", subagent_status.as_str())?;
    }
    if let Some(subagent_tail) = &doc_part.subagent_tail {
        map.insert("subagentTail", subagent_tail.as_str())?;
    }
    if let Some(html_render) = &doc_part.html_render {
        map.insert("htmlRender", loro_value_from_json(html_render))?;
    }
    if let Some(page_from) = &doc_part.page_from {
        map.insert("pageFrom", loro_value_from_json(page_from))?;
    }
    if let Some(delegate_route) = &doc_part.delegate_route {
        map.insert("delegateRoute", loro_value_from_json(delegate_route))?;
    }
    if let Some(classifier) = &doc_part.classifier {
        map.insert("classifier", loro_value_from_json(classifier))?;
    }
    if let Some(compaction) = &doc_part.compaction {
        map.insert("compaction", loro_value_from_json(compaction))?;
    }
    if let Some(tandem) = &doc_part.tandem {
        map.insert("tandem", loro_value_from_json(tandem))?;
    }
    if let Some(preview_paths) = &doc_part.preview_paths {
        map.insert(
            "previewPaths",
            loro_value_from_json(&serde_json::Value::Array(
                preview_paths
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            )),
        )?;
    }
    if let Some(exit_code) = doc_part.exit_code {
        map.insert("exitCode", exit_code as i64)?;
    }
    if let Some(truncated) = doc_part.output_truncated {
        map.insert("outputTruncated", truncated)?;
    }
    if let Some(lines) = doc_part.output_lines {
        map.insert("outputLines", lines as i64)?;
    }
    if let Some(review) = &doc_part.review {
        map.insert("review", loro_value_from_json(review))?;
    }
    if let Some(caption) = &doc_part.caption {
        map.insert("caption", caption.as_str())?;
    }
    if let Some(chats) = &doc_part.chats {
        map.insert("chats", loro_value_from_json(&serde_json::json!(chats)))?;
    }
    if let Some(suppressed) = doc_part.privacy_suppressed {
        map.insert("privacySuppressed", suppressed)?;
    }
    if let Some(execution_key) = &doc_part.execution_key {
        map.insert("executionKey", execution_key.as_str())?;
    }
    if let Some(at) = doc_part.called_at_ms {
        map.insert("calledAtMs", at)?;
    }
    if let Some(script) = &doc_part.script {
        map.insert("script", loro_value_from_json(script))?;
    }
    Ok(())
}

pub fn decode_entry_json(v: serde_json::Value) -> Result<SessionMessageEntry, DocError> {
    entry_from_json(v)
}

fn entry_from_json(v: serde_json::Value) -> Result<SessionMessageEntry, DocError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawEntry {
        id: String,
        role: MessageRole,
        #[serde(default)]
        parts: Vec<DocPartJson>,
        created_at: i64,
        device_id: String,
        #[serde(default)]
        status: Option<MessageStatus>,
        #[serde(default)]
        continuation_of: Option<String>,
        #[serde(default)]
        from_chat_id: Option<String>,
        #[serde(default)]
        fork_import: bool,
        #[serde(default)]
        answers_request_id: Option<String>,
        duration_ms: Option<i64>,
    }
    match serde_json::from_value::<RawEntry>(v.clone()) {
        Ok(raw) => Ok(SessionMessageEntry {
            id: raw.id,
            role: raw.role,
            parts: raw.parts.into_iter().map(from_doc_part).collect(),
            created_at: raw.created_at,
            device_id: raw.device_id,
            status: raw.status,
            continuation_of: raw.continuation_of,
            from_chat_id: raw.from_chat_id,
            fork_import: raw.fork_import,
            answers_request_id: raw.answers_request_id,
            duration_ms: raw.duration_ms,
        }),
        Err(strict_err) => salvage_entry(v, strict_err),
    }
}

fn salvage_entry(
    v: serde_json::Value,
    strict_err: serde_json::Error,
) -> Result<SessionMessageEntry, DocError> {
    let Some(obj) = v.as_object() else {
        return Err(DocError::Json(strict_err));
    };
    let stable_hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        v.to_string().hash(&mut hasher);
        hasher.finish()
    };
    let str_field = |key: &str| obj.get(key).and_then(|x| x.as_str()).map(str::to_owned);
    let id = str_field("id").unwrap_or_else(|| format!("recovered-{stable_hash:016x}"));
    let role = obj
        .get("role")
        .and_then(|r| serde_json::from_value::<MessageRole>(r.clone()).ok())
        .unwrap_or(MessageRole::Assistant);
    let mut parts = Vec::new();
    let mut dropped_parts = 0usize;
    if let Some(raw_parts) = obj.get("parts").and_then(|p| p.as_array()) {
        for (ix, part) in raw_parts.iter().enumerate() {
            match serde_json::from_value::<DocPartJson>(part.clone()) {
                Ok(p) => parts.push(from_doc_part(p)),
                Err(_) => match salvage_part(part, &id, ix) {
                    Some(p) => parts.push(p),
                    None => dropped_parts += 1,
                },
            }
        }
    }
    tracing::warn!(
        entry = %id,
        error = %strict_err,
        salvaged_parts = parts.len(),
        dropped_parts,
        "transcript entry failed strict parse; salvaged"
    );
    Ok(SessionMessageEntry {
        id,
        role,
        parts,
        created_at: obj.get("createdAt").and_then(|x| x.as_i64()).unwrap_or(0),
        device_id: str_field("deviceId").unwrap_or_default(),
        status: obj
            .get("status")
            .and_then(|s| serde_json::from_value(s.clone()).ok()),
        continuation_of: str_field("continuationOf"),
        from_chat_id: str_field("fromChatId"),
        fork_import: obj.get("forkImport").and_then(|x| x.as_bool()) == Some(true),
        answers_request_id: str_field("answersRequestId"),
        duration_ms: obj.get("durationMs").and_then(|x| x.as_i64()),
    })
}

fn salvage_part(part: &serde_json::Value, entry_id: &str, ix: usize) -> Option<MessagePart> {
    let obj = part.as_object()?;
    let id = obj
        .get("id")
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{entry_id}#recovered-{ix}"));
    if obj.get("kind").and_then(|v| v.as_str()) == Some("image") {
        let field = |key| obj.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        return Some(image_part(
            id,
            field("path"),
            field("name"),
            field("mimeType"),
        ));
    }
    if let Some(reasoning) = obj.get("reasoning").and_then(|x| x.as_str()) {
        return Some(MessagePart::Reasoning {
            id,
            text: reasoning.to_owned(),
        });
    }
    if let Some(text) = obj.get("text").and_then(|x| x.as_str()) {
        return Some(MessagePart::Text {
            id,
            text: text.to_owned(),
        });
    }
    if let Some(call) = obj
        .get("call")
        .and_then(|c| serde_json::from_value(c.clone()).ok())
    {
        return Some(MessagePart::Tool {
            id,
            call,
            is_error: obj
                .get("isError")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            resolved: obj
                .get("resolved")
                .and_then(|x| x.as_bool())
                .unwrap_or(true),
            output: obj
                .get("output")
                .and_then(|x| x.as_str())
                .map(str::to_owned),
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
            preview_paths: obj
                .get("previewPaths")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default(),
            exit_code: obj
                .get("exitCode")
                .and_then(|x| x.as_i64())
                .and_then(|x| i32::try_from(x).ok()),
            output_truncated: obj
                .get("outputTruncated")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            output_lines: obj.get("outputLines").and_then(|x| x.as_u64()),
            review: obj
                .get("review")
                .and_then(|value| serde_json::from_value(value.clone()).ok()),
            chats: obj
                .get("chats")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default(),
            privacy_suppressed: obj
                .get("privacySuppressed")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            execution_key: obj
                .get("executionKey")
                .and_then(|x| x.as_str())
                .map(str::to_owned),
            called_at_ms: obj.get("calledAtMs").and_then(|x| x.as_i64()),
            script: obj
                .get("script")
                .and_then(|value| serde_json::from_value(value.clone()).ok()),
        });
    }
    if let Some(message) = obj.get("message").and_then(|x| x.as_str()) {
        return Some(MessagePart::Error {
            id,
            message: message.to_owned(),
        });
    }
    None
}

/// The last turn stopped short: the user's prompt is the trailing entry with
/// no reply behind it, or the reply was aborted, or the harness failed
/// mid-reply (the engine finishes that entry `Complete`, so the trailing
/// `Error` part is the only mark it left).
pub fn turn_stopped(last: &SessionMessageEntry) -> bool {
    last.role == MessageRole::User
        || last.status == Some(MessageStatus::Aborted)
        || (last.status != Some(MessageStatus::Streaming)
            && matches!(last.parts.last(), Some(MessagePart::Error { .. })))
}

/// The streaming reply's advisor call is still out: the one tool that takes
/// minutes with nothing streaming, so the working trailer names that wait.
pub fn consulting_advisor(last: &SessionMessageEntry) -> bool {
    last.status == Some(MessageStatus::Streaming)
        && last.parts.iter().any(|part| {
            matches!(
                part,
                MessagePart::Tool { call, resolved: false, .. } if call.is_advisor()
            )
        })
}
/// [`join_continuation_entries`] over shared entries: an entry without
/// continuations stays the same shared entry (nothing copied); a root that
/// has some is joined into a new one.
pub fn join_continuation_shared(
    entries: Vec<std::sync::Arc<SessionMessageEntry>>,
) -> Vec<std::sync::Arc<SessionMessageEntry>> {
    use std::sync::Arc;
    if !entries.iter().any(|e| e.continuation_of.is_some()) {
        return entries;
    }
    let mut out: Vec<Arc<SessionMessageEntry>> = Vec::with_capacity(entries.len());
    let mut root_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for entry in entries {
        match &entry.continuation_of {
            Some(root_id) => {
                if let Some(&at) = root_index.get(root_id) {
                    let root = Arc::make_mut(&mut out[at]);
                    root.parts.extend(entry.parts.iter().cloned());
                    if entry.duration_ms.is_some() {
                        root.duration_ms = entry.duration_ms;
                    }
                } else {
                    out.push(entry);
                }
            }
            None => {
                root_index.insert(entry.id.clone(), out.len());
                out.push(entry);
            }
        }
    }
    out
}

fn message_groups(doc: &LoroDoc) -> Vec<(SessionMessageEntry, Vec<LoroMap>)> {
    use loro::{Container, ValueOrContainer};
    let messages = doc.get_list("messages");
    let mut roots = std::collections::HashMap::<String, usize>::new();
    let mut groups: Vec<(SessionMessageEntry, Vec<LoroMap>)> = Vec::new();
    for index in 0..messages.len() {
        let Some(ValueOrContainer::Container(Container::Map(map))) = messages.get(index) else {
            continue;
        };
        let mut value = map.get_value().to_json_value();
        value["parts"] = serde_json::json!([]);
        let Ok(entry) = entry_from_json(value) else {
            continue;
        };
        if let Some(at) = entry.continuation_of.as_ref().and_then(|id| roots.get(id)) {
            groups[*at].1.push(map);
        } else {
            if entry.continuation_of.is_none() {
                roots.insert(entry.id.clone(), groups.len());
            }
            groups.push((entry, vec![map]));
        }
    }
    groups
}

fn text_parts(segment: &LoroMap) -> Vec<LoroMap> {
    use loro::{Container, ValueOrContainer};
    let Some(ValueOrContainer::Container(Container::List(parts))) = segment.get("parts") else {
        return Vec::new();
    };
    (0..parts.len())
        .filter_map(|index| match parts.get(index) {
            Some(ValueOrContainer::Container(Container::Map(part))) => Some(part),
            _ => None,
        })
        .filter(|part| {
            matches!(part.get("kind"), Some(ValueOrContainer::Value(LoroValue::String(kind))) if kind.as_str() == "text")
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryProse {
    pub id: String,
    pub role: MessageRole,
    pub created_at: i64,
    pub text: String,
}

pub fn transcript_prose(doc: &LoroDoc) -> Vec<EntryProse> {
    use loro::{Container, ValueOrContainer};
    message_groups(doc)
        .into_iter()
        .map(|(entry, segments)| {
            let mut text = String::new();
            for part in segments.iter().flat_map(text_parts) {
                let piece = match part.get("text") {
                    Some(ValueOrContainer::Container(Container::Text(text))) => text.to_string(),
                    Some(ValueOrContainer::Value(LoroValue::String(text))) => text.to_string(),
                    _ => continue,
                };
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&piece);
            }
            EntryProse {
                id: entry.id,
                role: entry.role,
                created_at: entry.created_at,
                text,
            }
        })
        .collect()
}

/// Render-time continuation join at the entry level (`joinContinuations` in TS):
/// concatenate continuation entries' parts onto their root, in list order.
pub fn join_continuation_entries(entries: Vec<SessionMessageEntry>) -> Vec<SessionMessageEntry> {
    if !entries.iter().any(|e| e.continuation_of.is_some()) {
        return entries;
    }
    let mut out: Vec<SessionMessageEntry> = Vec::with_capacity(entries.len());
    let mut root_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for entry in entries {
        match &entry.continuation_of {
            Some(root_id) => {
                if let Some(&at) = root_index.get(root_id) {
                    out[at].parts.extend(entry.parts);
                    if entry.duration_ms.is_some() {
                        out[at].duration_ms = entry.duration_ms;
                    }
                } else {
                    out.push(entry);
                }
            }
            None => {
                root_index.insert(entry.id.clone(), out.len());
                out.push(entry);
            }
        }
    }
    out
}

/// A segment's parts as they stand in the doc.
#[derive(Clone, Debug, Default)]
pub struct Written {
    parts: Vec<MessagePart>,
    /// What each part was rendered from, where rendering changed it.
    raw: Vec<Option<Box<MessagePart>>>,
}

impl From<Vec<MessagePart>> for Written {
    fn from(parts: Vec<MessagePart>) -> Self {
        Self {
            parts,
            raw: Vec::new(),
        }
    }
}

impl Written {
    fn holds(&self, at: usize, raw: &MessagePart) -> bool {
        match self.raw.get(at) {
            Some(Some(held)) => **held == *raw,
            Some(None) => self.parts[at] == *raw,
            None => false,
        }
    }

    fn put(&mut self, at: usize, raw: &MessagePart, rendered: MessagePart) {
        let raw = (rendered != *raw).then(|| Box::new(raw.clone()));
        match self.raw.get_mut(at) {
            Some(held) => *held = raw,
            None => self.raw.push(raw),
        }
        match self.parts.get_mut(at) {
            Some(held) => *held = rendered,
            None => self.parts.push(rendered),
        }
    }
}

pub struct SegmentWriter<'a> {
    doc: &'a SessionDoc,
    entry_index: usize,
    written: Written,
    created_at: i64,
    duration_from: i64,
}

impl<'a> SegmentWriter<'a> {
    pub fn begin(
        doc: &'a SessionDoc,
        entry_id: &str,
        device_id: &str,
        created_at: i64,
    ) -> Result<Self, DocError> {
        let messages = doc.doc.get_list("messages");
        let entry_index = messages.len();
        let map = messages.push_container(LoroMap::new())?;
        write_entry_scalar_fields(
            &map,
            &SessionMessageEntry {
                id: entry_id.into(),
                role: MessageRole::Assistant,
                parts: vec![],
                created_at,
                device_id: device_id.into(),
                status: Some(MessageStatus::Streaming),
                continuation_of: None,
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
                duration_ms: None,
            },
        )?;
        map.insert_container("parts", LoroList::new())?;
        doc.commit();
        Ok(Self {
            doc,
            entry_index,
            written: Written::default(),
            created_at,
            duration_from: created_at,
        })
    }

    pub fn count_duration_from(&mut self, started_at: i64) {
        if started_at > 0 && started_at < self.duration_from {
            self.duration_from = started_at;
        }
    }

    pub fn resume(doc: &'a SessionDoc, entry_index: usize, written: impl Into<Written>) -> Self {
        let created_at = match doc.doc.get_list("messages").get(entry_index) {
            Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) => {
                match map.get("createdAt") {
                    Some(loro::ValueOrContainer::Value(LoroValue::I64(ms))) => ms,
                    _ => 0,
                }
            }
            _ => 0,
        };
        Self {
            doc,
            entry_index,
            written: written.into(),
            created_at,
            duration_from: created_at,
        }
    }

    pub fn into_state(self) -> (usize, Vec<MessagePart>) {
        (self.entry_index, self.written.parts)
    }

    pub fn into_written(self) -> (usize, Written) {
        (self.entry_index, self.written)
    }

    fn entry_map(&self) -> Result<LoroMap, DocError> {
        let messages = self.doc.doc.get_list("messages");
        match messages.get(self.entry_index) {
            Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) => Ok(map),
            _ => Err(DocError::Schema("streaming entry map missing".into())),
        }
    }

    fn parts_list(&self) -> Result<LoroList, DocError> {
        match self.entry_map()?.get("parts") {
            Some(loro::ValueOrContainer::Container(loro::Container::List(list))) => Ok(list),
            _ => Err(DocError::Schema(
                "streaming entry parts list missing".into(),
            )),
        }
    }

    pub fn sync(&mut self, folded: &[MessagePart]) -> Result<(), DocError> {
        self.sync_rendered(folded, MessagePart::clone)
    }

    /// Writes each part as `render` gives it, asking only for the parts that changed since the last sync.
    pub fn sync_rendered(
        &mut self,
        folded: &[MessagePart],
        render: impl Fn(&MessagePart) -> MessagePart,
    ) -> Result<(), DocError> {
        let parts = self.parts_list()?;
        let mut dirty = false;

        for (i, raw) in folded.iter().enumerate() {
            if self.written.holds(i, raw) {
                continue;
            }
            let part = render(raw);
            match self.written.parts.get(i) {
                None => {
                    push_part(&parts, &part)?;
                    dirty = true;
                }
                Some(prev) if *prev == part => {}
                Some(prev) => {
                    let grown = match (prev, &part) {
                        (
                            MessagePart::Text { text: old, .. },
                            MessagePart::Text { text: new, .. },
                        ) if new.starts_with(old.as_str()) => Some(("text", old, new)),
                        (
                            MessagePart::Reasoning { text: old, .. },
                            MessagePart::Reasoning { text: new, .. },
                        ) if new.starts_with(old.as_str()) => Some(("reasoning", old, new)),
                        _ => None,
                    };
                    match grown {
                        Some((field, old, new)) => {
                            let delta = &new[old.len()..];
                            if !delta.is_empty() {
                                let part_map = part_map_at(&parts, i)?;
                                match part_map.get(field) {
                                    Some(loro::ValueOrContainer::Container(
                                        loro::Container::Text(t),
                                    )) => {
                                        let len = t.len_unicode();
                                        t.insert(len, delta)?;
                                    }
                                    _ => {
                                        return Err(DocError::Schema(format!(
                                            "{field} part missing LoroText"
                                        )));
                                    }
                                }
                                dirty = true;
                            }
                        }
                        None => {
                            let part_map = part_map_at(&parts, i)?;
                            update_part_fields(&part_map, &part)?;
                            dirty = true;
                        }
                    }
                }
            }
            self.written.put(i, raw, part);
        }

        if dirty {
            self.doc.commit();
        }
        Ok(())
    }

    pub fn finish(mut self, folded: &[MessagePart], status: MessageStatus) -> Result<(), DocError> {
        self.sync(folded)?;
        self.close(status).map(|_| ())
    }

    pub fn close(self, status: MessageStatus) -> Result<(usize, Written), DocError> {
        let map = self.entry_map()?;
        map.insert("status", status_str(status))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(self.created_at);
        if self.duration_from > 0 {
            map.insert("durationMs", (now - self.duration_from).max(0))?;
        }
        self.doc.commit();
        Ok((self.entry_index, self.written))
    }
}

fn part_map_at(parts: &LoroList, index: usize) -> Result<LoroMap, DocError> {
    match parts.get(index) {
        Some(loro::ValueOrContainer::Container(loro::Container::Map(map))) => Ok(map),
        _ => Err(DocError::Schema(format!("part map missing at {index}"))),
    }
}

fn update_part_fields(map: &LoroMap, part: &MessagePart) -> Result<(), DocError> {
    let doc_part = to_doc_part(part)?;
    for (key, value) in [
        ("path", &doc_part.path),
        ("name", &doc_part.name),
        ("mimeType", &doc_part.mime_type),
        ("caption", &doc_part.caption),
    ] {
        if let Some(value) = value {
            map.insert(key, value.as_str())?;
        }
    }
    if let Some(call) = &doc_part.call {
        map.insert("call", loro_value_from_json(call))?;
    }
    if let Some(is_error) = doc_part.is_error {
        map.insert("isError", is_error)?;
    }
    if let Some(questions) = &doc_part.questions {
        map.insert("questions", loro_value_from_json(questions))?;
    }
    if let Some(answers) = &doc_part.answers {
        map.insert("answers", loro_value_from_json(answers))?;
    }
    if let Some(resolved) = doc_part.resolved {
        map.insert("resolved", resolved)?;
    }
    if let Some(at) = doc_part.asked_at_ms {
        map.insert("askedAtMs", at)?;
    }
    if let Some(at) = doc_part.answered_at_ms {
        map.insert("answeredAtMs", at)?;
    }
    if let Some(message) = &doc_part.message {
        map.insert("message", message.as_str())?;
    }
    if let Some(output) = &doc_part.output {
        map.insert("output", output.as_str())?;
    }
    if let Some(diff) = &doc_part.diff {
        map.insert("diff", loro_value_from_json(diff))?;
    }
    if let Some(output_ref) = &doc_part.output_ref {
        map.insert("outputRef", output_ref.as_str())?;
    }
    if let Some(output_bytes) = doc_part.output_bytes {
        map.insert("outputBytes", output_bytes as i64)?;
    }
    if let Some(diff_ref) = &doc_part.diff_ref {
        map.insert("diffRef", diff_ref.as_str())?;
    }
    if let Some(diff_stats) = &doc_part.diff_stats {
        map.insert("diffStats", loro_value_from_json(diff_stats))?;
    }
    if let Some(subagent_ref) = &doc_part.subagent_ref {
        map.insert("subagentRef", subagent_ref.as_str())?;
    }
    if let Some(subagent_status) = &doc_part.subagent_status {
        map.insert("subagentStatus", subagent_status.as_str())?;
    }
    if let Some(subagent_tail) = &doc_part.subagent_tail {
        map.insert("subagentTail", subagent_tail.as_str())?;
    }
    // Once written, a page's reference belongs to the doc: its close, picks and other chats land there, not in the fold.
    if let Some(html_render) = &doc_part.html_render
        && map.get("htmlRender").is_none()
    {
        map.insert("htmlRender", loro_value_from_json(html_render))?;
    }
    if let Some(delegate_route) = &doc_part.delegate_route {
        map.insert("delegateRoute", loro_value_from_json(delegate_route))?;
    }
    if let Some(preview_paths) = &doc_part.preview_paths {
        map.insert(
            "previewPaths",
            loro_value_from_json(&serde_json::Value::Array(
                preview_paths
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            )),
        )?;
    }
    if let Some(exit_code) = doc_part.exit_code {
        map.insert("exitCode", exit_code as i64)?;
    }
    if let Some(truncated) = doc_part.output_truncated {
        map.insert("outputTruncated", truncated)?;
    }
    if let Some(lines) = doc_part.output_lines {
        map.insert("outputLines", lines as i64)?;
    }
    if let Some(review) = &doc_part.review {
        map.insert("review", loro_value_from_json(review))?;
    }
    if let Some(chats) = &doc_part.chats {
        map.insert("chats", loro_value_from_json(&serde_json::json!(chats)))?;
    }
    if let Some(suppressed) = doc_part.privacy_suppressed {
        map.insert("privacySuppressed", suppressed)?;
        if suppressed {
            for key in [
                "output",
                "outputRef",
                "outputBytes",
                "exitCode",
                "outputTruncated",
                "outputLines",
                "diff",
                "diffRef",
                "diffStats",
            ] {
                if map.get(key).is_some() {
                    let _ = map.delete(key);
                }
            }
        }
    }
    if let Some(execution_key) = &doc_part.execution_key {
        map.insert("executionKey", execution_key.as_str())?;
    }
    if let Some(at) = doc_part.called_at_ms {
        map.insert("calledAtMs", at)?;
    }
    if let Some(script) = &doc_part.script {
        map.insert("script", loro_value_from_json(script))?;
    }
    if let Some(text) = &doc_part.text {
        if let Some(loro::ValueOrContainer::Container(loro::Container::Text(t))) = map.get("text") {
            t.update(text, Default::default())
                .map_err(|e| DocError::Schema(e.to_string()))?;
        }
    }
    if let Some(reasoning) = &doc_part.reasoning {
        if let Some(loro::ValueOrContainer::Container(loro::Container::Text(t))) =
            map.get("reasoning")
        {
            t.update(reasoning, Default::default())
                .map_err(|e| DocError::Schema(e.to_string()))?;
        }
    }
    Ok(())
}

pub(crate) fn loro_value_from_json(v: &serde_json::Value) -> LoroValue {
    LoroValue::from(v.clone())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTail {
    pub chat_id: String,
    pub schema_version: u32,
    pub messages: Vec<SessionMessageEntry>,
    pub total_messages: usize,
    pub updated_at: i64,
}

pub fn materialize_tail(
    doc: &SessionDoc,
    now: i64,
    tail_count: usize,
) -> Result<SessionTail, DocError> {
    let all = join_continuation_entries(doc.read_entries()?);
    let total = all.len();
    let start = total.saturating_sub(if tail_count == 0 {
        TAIL_MESSAGE_COUNT
    } else {
        tail_count
    });
    Ok(SessionTail {
        chat_id: doc.chat_id().unwrap_or_default(),
        schema_version: SESSION_SCHEMA_VERSION,
        messages: all[start..].to_vec(),
        total_messages: total,
        updated_at: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_reads_stay_whole_while_another_thread_commits() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Barrier};
        const ROUNDS: u64 = 300;
        let loro = LoroDoc::new();
        let _slow = loro.subscribe_root(Arc::new(|_| std::thread::sleep(std::time::Duration::from_millis(3))));
        let doc = Arc::new(SessionDoc::from_doc(loro));
        let entry = |id: &str| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text { id: format!("{id}-text"), text: "words".into() }],
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
        };
        for i in 0..200 {
            doc.push_message(&entry(&format!("row-{i}"))).unwrap();
        }
        let finished = Arc::new(AtomicU64::new(0));
        let next = Arc::new(Barrier::new(2));
        let writer = {
            let (doc, finished, next) = (doc.clone(), finished.clone(), next.clone());
            std::thread::spawn(move || {
                for n in 1..=ROUNDS {
                    let at = format!("row-{}", n % 200);
                    doc.append_error_part(&at, &format!("{at}-note-{n}"), "again").unwrap();
                    let status = if n % 2 == 0 { MessageStatus::Aborted } else { MessageStatus::Complete };
                    doc.set_message_status(&format!("row-{}", (n * 7) % 200), status).unwrap();
                    if n % 5 == 0 {
                        doc.push_message(&entry(&format!("new-{n}"))).unwrap();
                    }
                    finished.store(n, Ordering::Release);
                    next.wait();
                }
            })
        };
        let mut mid_round = 0;
        for n in 1..=ROUNDS {
            loop {
                let paused = finished.load(Ordering::Acquire) == n;
                if !paused && writer.is_finished() {
                    writer.join().expect("the writer failed");
                    panic!("the writer stopped before round {n}");
                }
                let before = doc.doc().state_frontiers();
                let cached = doc.read_entries().unwrap();
                let whole = doc.read_entries_whole().unwrap();
                if doc.doc().state_frontiers() == before {
                    assert_eq!(cached, whole, "a cached read mixed versions (round {n})");
                    if paused {
                        break;
                    }
                    mid_round += 1;
                } else {
                    assert!(!paused, "the doc changed while the writer waited (round {n})");
                }
            }
            next.wait();
        }
        writer.join().unwrap();
        eprintln!("{ROUNDS} rounds compared at rest, {mid_round} comparisons mid-round");
        assert_eq!(doc.read_entries().unwrap(), doc.read_entries_whole().unwrap());
    }

    /// One screen: what it holds is built only from the frames it was sent.
    #[derive(Default)]
    struct Viewer {
        last: Vec<std::sync::Arc<SessionMessageEntry>>,
        built: Vec<SessionMessageEntry>,
    }

    impl Viewer {
        fn show(
            &mut self,
            now: Vec<std::sync::Arc<SessionMessageEntry>>,
            whole: &[SessionMessageEntry],
            after: &str,
        ) {
            let options = crate::DiffOptions { part_patches: true };
            let frame = crate::diff_transcript_with(&self.last, &now, options);
            crate::apply_transcript_frame(&mut self.built, frame).unwrap();
            assert!(self.built == whole, "a viewer, after {after}");
            self.last = now;
        }
    }

    /// A reply while it is written: into the first doc by part, into the second the way it was
    /// before, every part rendered and compared at each commit.
    struct Reply {
        id: String,
        at: usize,
        folded: Vec<MessagePart>,
        by_part: Written,
        whole: Vec<MessagePart>,
        rendered: std::cell::Cell<usize>,
    }

    fn rendered(part: &MessagePart) -> MessagePart {
        let mut part = part.clone();
        if let MessagePart::Tool { call, output, .. } = &mut part {
            *call = crate::parts::sanitize_tool_call(call);
            if !matches!(call, zeron_proto::ToolCall::Exec { .. }) {
                *output = None;
            }
        }
        part
    }

    impl Reply {
        fn begin(docs: &[SessionDoc; 2], id: String) -> Self {
            let at = SegmentWriter::begin(&docs[0], &id, "dev", 5)
                .unwrap()
                .into_state()
                .0;
            assert_eq!(
                SegmentWriter::begin(&docs[1], &id, "dev", 5)
                    .unwrap()
                    .into_state()
                    .0,
                at
            );
            Self {
                id,
                at,
                folded: vec![],
                by_part: Written::default(),
                whole: vec![],
                rendered: Default::default(),
            }
        }

        fn write(&mut self, docs: &[SessionDoc; 2]) {
            let mut writer =
                SegmentWriter::resume(&docs[0], self.at, std::mem::take(&mut self.by_part));
            let render = |part: &MessagePart| {
                self.rendered.set(self.rendered.get() + 1);
                rendered(part)
            };
            writer.sync_rendered(&self.folded, render).unwrap();
            self.by_part = writer.into_written().1;
            let parts: Vec<_> = self.folded.iter().map(rendered).collect();
            let mut writer =
                SegmentWriter::resume(&docs[1], self.at, std::mem::take(&mut self.whole));
            writer.sync(&parts).unwrap();
            self.whole = writer.into_state().1;
        }

        fn close(&mut self, docs: &[SessionDoc; 2], status: MessageStatus) {
            self.write(docs);
            for doc in docs {
                SegmentWriter::resume(doc, self.at, self.whole.clone())
                    .close(status)
                    .unwrap();
            }
        }
    }

    #[test]
    fn a_long_turn_by_part_is_the_same_transcript_as_the_turn_whole() {
        use std::sync::{Arc, Mutex};
        use zeron_proto::{AgentEvent, ToolCall};
        let mut seed = 41u64;
        let mut roll = move |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let user = |id: String| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            parts: vec![MessagePart::Text {
                id: format!("{id}-text"),
                text: "do it".into(),
            }],
            id,
            role: MessageRole::User,
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
        };
        let entries = |doc: &SessionDoc| {
            let mut entries = doc.read_entries_whole().unwrap();
            entries
                .iter_mut()
                .for_each(|entry| entry.duration_ms = None);
            entries
        };

        let mut docs = [
            SessionDoc::init("turn").unwrap(),
            SessionDoc::init("turn").unwrap(),
        ];
        let other = SessionDoc::from_doc(LoroDoc::new());
        let changes = Arc::new(Mutex::new(EntryChanges::all()));
        let (seen, events_doc) = (changes.clone(), other.doc().clone());
        let _sub = other.doc().subscribe_root(Arc::new(move |event| {
            let mut seen = seen.lock().unwrap();
            seen.observe(&event);
            seen.at = Some(events_doc.state_frontiers());
        }));
        let (mut near, mut far, mut late, mut late_cache) = (
            Viewer::default(),
            Viewer::default(),
            Viewer::default(),
            EntryCache::default(),
        );
        let (mut commits, mut by_part, mut calls) = (0, 0, 0);
        let mut earlier: Vec<Reply> = Vec::new();

        for turn in 0..9 {
            docs.iter()
                .for_each(|doc| doc.push_message(&user(format!("ask-{turn}"))).unwrap());
            let mut reply = Reply::begin(&docs, format!("reply-{turn}"));
            for step in 0..if turn == 4 { 300 } else { 60 } {
                let mut what = format!("turn {turn} step {step}");
                let open = |reply: &Reply, pick: usize| {
                    let open: Vec<_> = reply
                        .folded
                        .iter()
                        .filter(|p| {
                            matches!(
                                p,
                                MessagePart::Tool {
                                    resolved: false,
                                    ..
                                }
                            )
                        })
                        .collect();
                    (!open.is_empty()).then(|| open[pick % open.len()].id().to_owned())
                };
                let result = |id: String, n: usize| AgentEvent::ToolResult {
                    id,
                    is_error: n.is_multiple_of(5),
                    output: Some(format!("line {n}\n").repeat(n % 9)),
                    diff: None,
                    preview_paths: Vec::new(),
                    image_payloads: Vec::new(),
                    exit_code: Some(n as i32 % 3),
                };
                let event = match roll(12) {
                    0..=2 => Some(AgentEvent::TextDelta {
                        text: format!("wörd {step} "),
                    }),
                    3 | 4 => Some(AgentEvent::ReasoningDelta {
                        text: format!("thought {step} "),
                    }),
                    5..=7 => {
                        calls += 1;
                        let call = match roll(4) {
                            0 => ToolCall::Exec {
                                command: format!("rg 'pattern {calls}' src"),
                            },
                            1 => ToolCall::WriteFile {
                                path: format!("src/{calls}.rs"),
                                content: Some("fn main() {}".into()),
                            },
                            2 => ToolCall::Unknown {
                                name: "Agent: look around".into(),
                                input: None,
                            },
                            _ => ToolCall::ReadFile {
                                path: format!("src/{calls}.rs"),
                            },
                        };
                        Some(AgentEvent::ToolCall {
                            id: format!("call-{calls}"),
                            call,
                        })
                    }
                    8 | 9 => open(&reply, roll(50)).map(|id| result(id, step)),
                    // The same call again, now with more in it, as a retry sends it.
                    10 => open(&reply, roll(50)).map(|id| AgentEvent::ToolCall {
                        id,
                        call: ToolCall::EditFile {
                            path: format!("again/{step}.rs"),
                            old_string: None,
                            new_string: Some("x".into()),
                        },
                    }),
                    _ => Some(if step % 2 == 0 {
                        AgentEvent::InputRequested {
                            request_id: format!("ask-{turn}-{step}"),
                            questions: Vec::new(),
                        }
                    } else {
                        AgentEvent::Error {
                            message: format!("failed at {step}"),
                        }
                    }),
                };
                if let Some(event) = &event {
                    crate::parts::fold_event_into_parts(&mut reply.folded, event);
                    for part in &mut reply.folded {
                        if let MessagePart::Tool {
                            id, execution_key, ..
                        } = part
                        {
                            execution_key.get_or_insert_with(|| format!("key-{id}"));
                        }
                    }
                }
                if roll(40) == 0
                    && let Some(MessagePart::Tool {
                        call,
                        privacy_suppressed,
                        ..
                    }) = reply.folded.iter_mut().find(|p| {
                        matches!(
                            p,
                            MessagePart::Tool {
                                privacy_suppressed: false,
                                ..
                            }
                        )
                    })
                {
                    *call = ToolCall::Exec {
                        command: "zeron [redacted]".into(),
                    };
                    *privacy_suppressed = true;
                }
                if roll(3) > 0 {
                    continue;
                }
                reply.write(&docs);

                // What reaches an entry past its writer: a late result, an answer, a chip, a redaction,
                // half of them from another device.
                if roll(6) == 0 && !earlier.is_empty() {
                    let n = roll(earlier.len());
                    let late = &mut earlier[n];
                    let from = if roll(2) == 0 { &docs[0] } else { &other };
                    let target = late.folded[roll(late.folded.len())].id().to_owned();
                    let kind = roll(7);
                    what += &format!(", kind {kind} on {}", late.id);
                    let change = |doc: &SessionDoc| match kind {
                        0 => doc
                            .append_error_part(&late.id, &format!("note-{turn}-{step}"), "stopped")
                            .unwrap(),
                        1 => doc.resolve_input(&target, None, 7).unwrap(),
                        2 => doc
                            .update_subagent_chip(&target, Some("sub"), Some("done"), Some("tail"))
                            .unwrap(),
                        3 => doc
                            .suppress_tool_parts_by_execution_keys(&[&format!("key-{target}")])
                            .unwrap(),
                        4 => doc
                            .set_message_status(&late.id, MessageStatus::Aborted)
                            .unwrap(),
                        _ => {
                            let parts = doc.entry_parts(&late.id).unwrap();
                            parts.delete(parts.len() / 2, 1).unwrap();
                            push_part(
                                &parts,
                                &MessagePart::Text {
                                    id: format!("odd-{step}"),
                                    text: "after a gap".into(),
                                },
                            )
                            .unwrap();
                            if step % 3 == 0 {
                                parts.insert(1, "no part at all").unwrap();
                            }
                            doc.commit();
                            true
                        }
                    };
                    if kind == 6 {
                        if let Some(id) = open(late, step) {
                            crate::parts::fold_event_into_parts(
                                &mut late.folded,
                                &result(id, step),
                            );
                        }
                        late.write(&docs);
                    } else {
                        if !std::ptr::eq(from, &docs[0]) {
                            other
                                .import(
                                    &docs[0]
                                        .export(ExportMode::updates(&other.doc().oplog_vv()))
                                        .unwrap(),
                                )
                                .unwrap();
                        }
                        assert_eq!(change(from), change(&docs[1]));
                        docs[0]
                            .import(
                                &other
                                    .export(ExportMode::updates(&docs[0].doc().oplog_vv()))
                                    .unwrap(),
                            )
                            .unwrap();
                        if kind == 5 {
                            earlier.remove(n);
                        }
                    }
                }

                let whole = docs[0].read_entries_whole().unwrap();
                assert!(
                    entries(&docs[0]) == entries(&docs[1]),
                    "written by part and whole, after {what}"
                );
                near.show(docs[0].read_entries_shared().unwrap(), &whole, &what);
                commits += 1;
                by_part += usize::from(docs[0].entry_cache.lock().unwrap().items.values().any(
                    |held| {
                        held.before.is_some()
                            && held
                                .parsed
                                .as_ref()
                                .is_some_and(|entry| entry.id == reply.id)
                    },
                ));
                if roll(3) > 0 {
                    other
                        .import(
                            &docs[0]
                                .export(ExportMode::updates(&other.doc().oplog_vv()))
                                .unwrap(),
                        )
                        .unwrap();
                    assert!(
                        other.read_entries().unwrap() == whole,
                        "another device, after {what}"
                    );
                    if roll(3) == 0 {
                        let changed = std::mem::take(&mut *changes.lock().unwrap());
                        late.show(
                            other.read_entries_cached(&mut late_cache, changed),
                            &whole,
                            &what,
                        );
                    }
                }
            }
            match turn % 4 {
                // A steer: the reply stops here and goes on in the next entry, its open calls still running.
                0 => {
                    reply.close(&docs, MessageStatus::Complete);
                    earlier.push(reply);
                }
                1 => {
                    reply.close(&docs, MessageStatus::Aborted);
                    earlier.push(reply);
                }
                // An edit or a retry: the reply goes while a change to it is still unread.
                2 => {
                    reply.write(&docs);
                    docs.iter().for_each(|doc| {
                        assert_eq!(doc.truncate_from(&format!("ask-{turn}")).unwrap(), 2)
                    });
                }
                // The app starts again in the middle of the reply.
                _ => {
                    reply.write(&docs);
                    docs = docs.map(|doc| {
                        let loaded = SessionDoc::from_doc(LoroDoc::new());
                        loaded.import(&doc.export_snapshot().unwrap()).unwrap();
                        loaded
                            .set_message_status(&reply.id, MessageStatus::Aborted)
                            .unwrap();
                        loaded
                    });
                    earlier.push(reply);
                }
            }
            let whole = docs[0].read_entries_whole().unwrap();
            near.show(
                docs[0].read_entries_shared().unwrap(),
                &whole,
                "the turn's end",
            );
            far.show(
                docs[0].read_entries_shared().unwrap(),
                &whole,
                "the turn's end",
            );
        }
        assert!(
            commits > 200 && by_part > commits / 2,
            "{by_part} of {commits} reads took only the changed parts"
        );

        let mut reply = Reply::begin(&docs, "last".into());
        reply.folded = (0..200).map(turn_part).collect();
        reply.write(&docs);
        reply.rendered.set(0);
        reply.folded.push(turn_part(200));
        reply.write(&docs);
        assert_eq!(reply.rendered.get(), 1);
    }

    fn turn_part(n: usize) -> MessagePart {
        match n % 6 {
            0 => MessagePart::Text { id: format!("t{n}"), text: format!("Step {n}: {}", "words of a reply ".repeat(12)) },
            1 => MessagePart::Reasoning { id: format!("r{n}"), text: format!("{n} {}", "a thought about the code ".repeat(20)) },
            _ => serde_json::from_value(serde_json::json!({
                "kind": "tool", "id": format!("toolu_01ABCDEFGHIJKLMNOP{n}"),
                "call": zeron_proto::ToolCall::Exec { command: format!("rg -n 'pattern {n}' crates/engine/src | head -40") },
                "isError": false, "resolved": true,
                "output": format!("{n}: {}", "a line of output that is about this long\n".repeat(10)),
                "outputBytes": 5000, "exitCode": 0, "outputTruncated": true, "outputLines": 120,
                "executionKey": format!("0c2f4a7e-0000-4000-8000-{n:012}"), "calledAtMs": 1_700_000_000_000i64 + n as i64,
            }))
            .unwrap(),
        }
    }

    #[test]
    fn a_read_of_another_doc_during_an_import_still_checks_its_pending_changes() {
        use std::sync::{Arc, Mutex, OnceLock};
        let entry = |id: &str| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text { id: format!("{id}-text"), text: "words".into() }],
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
        };
        let b = Arc::new(SessionDoc::init("b").unwrap());
        for i in 0..5 {
            b.push_message(&entry(&format!("b-{i}"))).unwrap();
        }
        assert_eq!(b.read_entries().unwrap().len(), 5);
        let row = b.doc().get_list("messages").get(2).unwrap().into_container().unwrap().into_map().unwrap();
        row.insert("status", "aborted").unwrap();
        assert!(b.doc().get_pending_txn_len() > 0);
        let seen: Arc<Mutex<Option<bool>>> = Arc::default();
        let target: Arc<OnceLock<Arc<SessionDoc>>> = Arc::default();
        let a_raw = LoroDoc::new();
        let _probe = {
            let (seen, target) = (seen.clone(), target.clone());
            a_raw.subscribe_root(Arc::new(move |event| {
                if event.triggered_by == loro::EventTriggerKind::Import
                    && let Some(b) = target.get()
                {
                    let cached = b.read_entries().unwrap();
                    *seen.lock().unwrap() = Some(cached == b.read_entries_whole().unwrap());
                }
            }))
        };
        let a = SessionDoc::from_doc(a_raw);
        let _ = target.set(b.clone());
        let other = SessionDoc::init("a").unwrap();
        other.push_message(&entry("a-0")).unwrap();
        a.import(&other.export_snapshot().unwrap()).unwrap();
        assert_eq!(*seen.lock().unwrap(), Some(true), "B's uncommitted change was read");
        b.commit();
        assert_eq!(b.read_entries().unwrap(), b.read_entries_whole().unwrap());
    }

    #[test]
    fn a_read_between_an_overlapping_import_and_its_events_is_whole() {
        use std::sync::{Arc, Mutex, OnceLock};
        let entry = |id: &str| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text { id: format!("{id}-text"), text: "words".into() }],
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
        };
        let shared: Arc<OnceLock<Arc<SessionDoc>>> = Arc::default();
        let update: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
        let importer: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::default();
        let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
        let reader: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::default();
        let loro = LoroDoc::new();
        let _probe = {
            let (shared, update, importer, seen, reader) =
                (shared.clone(), update.clone(), importer.clone(), seen.clone(), reader.clone());
            loro.subscribe_root(Arc::new(move |event| {
                let Some(doc) = shared.get() else { return };
                match event.triggered_by {
                    loro::EventTriggerKind::Local => {
                        if let Some(bytes) = update.lock().unwrap().take() {
                            let doc = doc.clone();
                            *importer.lock().unwrap() =
                                Some(std::thread::spawn(move || drop(doc.import(&bytes).unwrap())));
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                    }
                    loro::EventTriggerKind::Import => {
                        let (doc, seen) = (doc.clone(), seen.clone());
                        *reader.lock().unwrap() = Some(std::thread::spawn(move || {
                            let cached = doc.read_entries().unwrap();
                            seen.lock().unwrap().push(cached == doc.read_entries_whole().unwrap());
                        }));
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    _ => {}
                }
            }))
        };
        let doc = Arc::new(SessionDoc::from_doc(loro));
        for i in 0..20 {
            doc.push_message(&entry(&format!("row-{i}"))).unwrap();
        }
        let remote = SessionDoc::from_doc(LoroDoc::new());
        remote.doc().set_peer_id(7).unwrap();
        remote.import(&doc.export_snapshot().unwrap()).unwrap();
        let before = remote.doc().oplog_vv();
        remote.append_error_part("row-3", "row-3-remote", "from afar").unwrap();
        *update.lock().unwrap() = Some(remote.doc().export(ExportMode::updates(&before)).unwrap());
        assert_eq!(doc.read_entries().unwrap().len(), 20);
        let _ = shared.set(doc.clone());
        doc.set_message_status("row-11", MessageStatus::Aborted).unwrap();
        importer.lock().unwrap().take().unwrap().join().unwrap();
        reader.lock().unwrap().take().unwrap().join().unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![true], "the read in the gap was whole");
        assert_eq!(doc.read_entries().unwrap(), doc.read_entries_whole().unwrap());
    }

    #[test]
    fn cached_reads_follow_undo_revert_checkout_fork_and_concurrent_edits() {
        use crate::queue::QueuedMessage;
        let same = |doc: &SessionDoc, what: &str| {
            assert_eq!(doc.read_entries().unwrap(), doc.read_entries_whole().unwrap(), "entries, after {what}");
            assert_eq!(doc.read_commands().unwrap(), doc.read_commands_whole().unwrap(), "commands, after {what}");
        };
        let entry = |id: &str, words: &str| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text { id: format!("{id}-text"), text: words.into() }],
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
        };
        let a = SessionDoc::init("moves").unwrap();
        for i in 0..20 {
            a.push_message(&entry(&format!("row-{i}"), "words")).unwrap();
        }
        same(&a, "first rows");

        let row = |id: &str| QueuedMessage {
            from_chat_id: None,
            computer_generation: None,
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
            id: id.into(),
            text: "later".into(),
            attachments: Vec::new(),
            hold_for_turn_end: false,
            issued_by: "dev".into(),
            issued_at: 1,
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            config: None,
        };
        a.push_queued(&row("q1")).unwrap();
        a.set_queued_text("q1", "later, edited", 2).unwrap();
        same(&a, "queue changes");
        a.remove_queued("q1").unwrap();
        same(&a, "queue row removed");

        let mut undo = loro::UndoManager::new(a.doc());
        a.append_error_part("row-4", "row-4-note", "stopped").unwrap();
        same(&a, "earlier entry changed");
        a.push_message(&entry("undone", "soon gone")).unwrap();
        same(&a, "pushed");
        undo.undo().unwrap();
        same(&a, "undo of the push");
        undo.undo().unwrap();
        same(&a, "undo of the earlier change");
        undo.redo().unwrap();
        same(&a, "redo");

        let before = a.doc().state_frontiers();
        a.set_message_status("row-2", MessageStatus::Aborted).unwrap();
        a.push_message(&entry("reverted", "soon gone")).unwrap();
        same(&a, "before revert");
        a.doc().revert_to(&before).unwrap();
        same(&a, "revert");

        let now = a.doc().state_frontiers();
        a.doc().checkout(&before).unwrap();
        same(&a, "checkout");
        a.doc().checkout_to_latest();
        assert_eq!(a.doc().state_frontiers(), now);
        same(&a, "back to latest");

        let fork = SessionDoc::from_doc(a.doc().fork());
        assert_eq!(fork.read_entries().unwrap(), a.read_entries().unwrap());
        same(&fork, "fork");

        let b = SessionDoc::from_doc(LoroDoc::new());
        b.doc().import(&a.export_snapshot().unwrap()).unwrap();
        same(&b, "b joined");
        let (va, vb) = (a.doc().oplog_vv(), b.doc().oplog_vv());
        a.append_error_part("row-9", "row-9-a", "from a").unwrap();
        a.set_message_status("row-9", MessageStatus::Complete).unwrap();
        b.append_error_part("row-9", "row-9-b", "from b").unwrap();
        b.set_message_status("row-9", MessageStatus::Aborted).unwrap();
        b.push_message(&entry("from-b", "b's")).unwrap();
        same(&a, "a's edit");
        same(&b, "b's edit");
        let to_b = a.doc().export(ExportMode::updates(&vb)).unwrap();
        let to_a = b.doc().export(ExportMode::updates(&va)).unwrap();
        b.doc().import(&to_b).unwrap();
        a.doc().import(&to_a).unwrap();
        same(&a, "a imported b");
        same(&b, "b imported a");
        assert_eq!(a.read_entries().unwrap(), b.read_entries().unwrap());
    }

    #[test]
    fn cached_entries_match_a_whole_read_and_read_only_what_changed() {
        use std::sync::{Arc, Mutex};
        let doc = SessionDoc::init("cached").unwrap();
        let changes = Arc::new(Mutex::new(EntryChanges::all()));
        let observed = changes.clone();
        let events_doc = doc.doc().clone();
        let _sub = doc.doc().subscribe_root(Arc::new(move |event| {
            let mut seen = observed.lock().unwrap();
            seen.observe(&event);
            seen.at = Some(events_doc.state_frontiers());
        }));
        let mut cache = EntryCache::default();
        let mut check = |doc: &SessionDoc, what: &str| -> usize {
            let before = cache.reads;
            let changed = std::mem::take(&mut *changes.lock().unwrap());
            let cached: Vec<_> =
                doc.read_entries_cached(&mut cache, changed).into_iter().map(|e| (*e).clone()).collect();
            let whole = doc.read_entries_whole().unwrap();
            assert_eq!(cached, whole, "after {what}");
            assert_eq!(doc.read_commands().unwrap(), doc.read_commands_whole().unwrap(), "commands, after {what}");
            assert_eq!(doc.read_entries().unwrap(), whole, "the doc's own cache, after {what}");
            let joined: Vec<_> = join_continuation_shared(doc.read_entries_shared().unwrap())
                .into_iter()
                .map(|e| (*e).clone())
                .collect();
            assert_eq!(joined, join_continuation_entries(whole.clone()), "joined, after {what}");
            cache.reads - before
        };
        let entry = |id: &str, continuation_of: Option<&str>| SessionMessageEntry {
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text { id: format!("{id}-text"), text: format!("{id} words") }],
            created_at: 1,
            device_id: "dev".into(),
            status: None,
            continuation_of: continuation_of.map(Into::into),
            duration_ms: None,
        };
        for i in 0..50 {
            doc.push_message(&entry(&format!("row-{i}"), None)).unwrap();
        }
        assert_eq!(check(&doc, "first read"), 50);
        assert_eq!(check(&doc, "nothing"), 0);

        let mut writer = SegmentWriter::begin(&doc, "reply", "dev", 2).unwrap();
        assert_eq!(check(&doc, "reply begun"), 1);
        let mut folded = vec![MessagePart::Text { id: "t".into(), text: "Hel".into() }];
        writer.sync(&folded).unwrap();
        assert_eq!(check(&doc, "first words"), 1);
        folded[0] = MessagePart::Text { id: "t".into(), text: "Hello there".into() };
        writer.sync(&folded).unwrap();
        assert_eq!(check(&doc, "more words"), 1);
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        assert_eq!(check(&doc, "reply finished"), 1);

        doc.push_message(&entry("reply-2", Some("reply"))).unwrap();
        assert_eq!(check(&doc, "continuation"), 1);
        doc.push_message(&entry("reply-3", Some("reply"))).unwrap();
        assert_eq!(check(&doc, "second continuation"), 1);
        doc.insert_message_before_last(1, &entry("steer", None)).unwrap();
        assert_eq!(check(&doc, "insert before last"), 1);
        doc.append_error_part("row-3", "row-3-note", "stopped").unwrap();
        assert_eq!(check(&doc, "old row changed"), 1);
        doc.set_message_status("row-7", MessageStatus::Aborted).unwrap();
        assert_eq!(check(&doc, "old row status"), 1);

        let other = SessionDoc::from_doc(LoroDoc::new());
        other.doc().import(&doc.export_snapshot().unwrap()).unwrap();
        let version = doc.doc().oplog_vv();
        other.append_error_part("row-10", "row-10-note", "elsewhere").unwrap();
        other.push_message(&entry("remote", None)).unwrap();
        doc.doc()
            .import(&other.doc().export(ExportMode::updates(&version)).unwrap())
            .unwrap();
        assert_eq!(check(&doc, "import"), 2);

        use crate::commands::{SessionCommandPayload, SessionCommandStatus};
        for n in 0..3 {
            doc.queue_command(&SessionCommandEntry {
                computer_generation: None,
                id: format!("c{n}"),
                payload: SessionCommandPayload::Steer { prompt: "focus".into(), message_id: None },
                issued_by: "dev".into(),
                issued_at: n,
                based_on: None,
                expires_at: None,
                status: SessionCommandStatus::Pending,
                resolution: None,
            })
            .unwrap();
            assert_eq!(check(&doc, "a command"), 0);
        }
        doc.set_command_status("c1", SessionCommandStatus::Applied, Some("done")).unwrap();
        assert_eq!(check(&doc, "a command settled"), 0);

        doc.doc().get_list("messages").delete(5, 1).unwrap();
        doc.doc().commit();
        assert_eq!(check(&doc, "removal"), 0);
        assert_eq!(check(&doc, "nothing again"), 0);
    }
    use crate::parts::fold_event_into_parts;

    #[test]
    fn system_parts_round_trip_through_the_doc() {
        let doc = SessionDoc::init("fork").unwrap();
        let seam = vec![
            MessagePart::Fork {
                id: "fork:side".into(),
                source_chat_id: "main".into(),
                source_title: "Main conversation".into(),
            },
            MessagePart::Classifier {
                id: "classifier".into(),
                record: crate::parts::ClassifierRecord {
                    harness: Some(HarnessId::ClaudeCode),
                    model: Some("sonnet".into()),
                    verdict: crate::parts::ClassifierVerdict::Carry,
                    classifier_verdict: None,
                    decided_by: crate::parts::DecidedBy::Stage2,
                    duration_ms: 3400,
                    context_tokens: 136_000,
                    input: "Recent conversation:".into(),
                    reply: "CONTINUE".into(),
                    stage2_reply: Some("CARRY".into()),
                    input_tokens: Some(2100),
                    output_tokens: Some(2),
                    reason: Some("A follow-up on the last reply".into()),
                },
            },
            MessagePart::Compaction {
                id: "compaction".into(),
                record: crate::parts::CompactionRecord {
                    pre_tokens: Some(263_100),
                    post_tokens: Some(18_500),
                    duration_ms: Some(41_000),
                    carried: Some("<carried_over>".into()),
                    summary: None,
                    focus: None,
                },
            },
        ];
        doc.push_message(&SessionMessageEntry {
            duration_ms: None,
            id: "fork:side".into(),
            role: MessageRole::System,
            parts: seam.clone(),
            created_at: 1,
            device_id: "dev".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
        })
        .unwrap();
        let entries = doc.read_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].role, MessageRole::System);
        assert_eq!(entries[0].parts, seam);
    }

    #[test]
    fn who_sent_a_message_is_kept_beside_the_transcript_never_in_it() {
        let doc = SessionDoc::init("sent").unwrap();
        assert!(doc.sent_by().is_empty());
        let by = serde_json::json!({ "plugin": "relay", "name": "Relay", "kind": "run", "at": 1 });
        doc.mark_sent_by("m1", by.clone()).unwrap();
        assert_eq!(doc.sent_by().get("m1"), Some(&by));
        assert!(doc.read_entries().unwrap().is_empty(), "no entry of its own");
        for i in 0..(SENT_BY_KEPT + 5) {
            doc.mark_sent_by(&format!("n{i}"), serde_json::json!({ "plugin": "relay", "at": 10 + i })).unwrap();
        }
        let all = doc.sent_by();
        assert_eq!(all.len(), SENT_BY_KEPT);
        assert!(!all.contains_key("m1") && all.contains_key(&format!("n{}", SENT_BY_KEPT + 4)));
    }

    #[test]
    fn provider_switch_seam_round_trips_and_flags_the_doc() {
        let doc = SessionDoc::init("switch").unwrap();
        assert!(!doc.provider_switched());
        let seam = MessagePart::Switch {
            id: "switch:1".into(),
            from: "Claude Code".into(),
            to: "Codex".into(),
            from_harness: Some("claude-code".into()),
            to_harness: Some("codex".into()),
        };
        doc.push_message(&SessionMessageEntry {
            duration_ms: None,
            id: "switch:1".into(),
            role: MessageRole::System,
            parts: vec![seam.clone()],
            created_at: 1,
            device_id: "dev".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
        })
        .unwrap();
        doc.mark_provider_switched().unwrap();
        assert_eq!(doc.read_entries().unwrap()[0].parts, vec![seam]);
        assert!(doc.provider_switched());
    }
    use zeron_proto::{AgentEvent, ToolCall};

    #[test]
    fn thread_summary_counts_joined_entries_and_bounds_unicode_prose() {
        let doc = SessionDoc::init("summary").unwrap();
        assert_eq!(
            doc.thread_summary().unwrap(),
            serde_json::json!({"entryCount": 0, "lastRole": null, "lastText": null})
        );
        for (id, continuation, text) in [
            ("root", None, "hello".to_string()),
            ("next", Some("root"), "界".repeat(100_000)),
        ] {
            doc.push_message(&SessionMessageEntry {
                id: id.into(),
                role: MessageRole::Assistant,
                parts: vec![MessagePart::Text {
                    id: format!("text-{id}"),
                    text,
                }],
                created_at: 0,
                device_id: "device".into(),
                status: None,
                continuation_of: continuation.map(str::to_owned),
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
                duration_ms: None,
            })
            .unwrap();
        }
        let summary = doc.thread_summary().unwrap();
        assert_eq!(
            summary["entryCount"],
            join_continuation_entries(doc.read_entries().unwrap()).len()
        );
        assert_eq!(summary["lastRole"], "assistant");
        assert_eq!(summary["lastText"], format!("hello\n{}…", "界".repeat(114)));
        doc.push_message(&SessionMessageEntry {
            id: "orphan".into(),
            role: MessageRole::User,
            parts: vec![],
            created_at: 0,
            device_id: "device".into(),
            status: None,
            continuation_of: Some("missing".into()),
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
        assert_eq!(
            doc.thread_summary().unwrap(),
            serde_json::json!({"entryCount": 2, "lastRole": "user", "lastText": ""})
        );
    }

    #[test]
    fn opening_tail_bounds_parts_and_preserves_continuation_ids() {
        let doc = SessionDoc::init("whale").unwrap();
        for segment in 0..4 {
            doc.push_message(&SessionMessageEntry {
                id: format!("segment-{segment}"),
                role: MessageRole::Assistant,
                parts: (0..100)
                    .map(|part| MessagePart::Text {
                        id: format!("part-{}", segment * 100 + part),
                        text: "body".into(),
                    })
                    .collect(),
                created_at: segment,
                device_id: "device".into(),
                status: Some(MessageStatus::Complete),
                continuation_of: (segment > 0).then(|| "segment-0".into()),
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
                duration_ms: None,
            })
            .unwrap();
        }
        let before = doc.export_snapshot().unwrap();
        let tail = doc.read_opening_tail(128).unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].id, "segment-0");
        assert_eq!(tail[0].parts.len(), 128);
        assert_eq!(tail[0].parts[0].id(), "part-272");
        assert_eq!(tail[0].parts.last().unwrap().id(), "part-399");
        assert_eq!(
            doc.read_opening_tail(1000).unwrap(),
            join_continuation_entries(doc.read_entries().unwrap())
        );
        assert!(doc.read_opening_tail(0).unwrap().is_empty());
        assert_eq!(
            before,
            doc.export_snapshot().unwrap(),
            "preview never mutates storage"
        );
    }

    #[test]
    fn newest_entries_are_whole_and_joined_as_the_whole_read_joins_them() {
        let doc = SessionDoc::init("tail").unwrap();
        let push = |id: &str, parts: usize, continuation_of: Option<&str>| {
            doc.push_message(&SessionMessageEntry {
                id: id.into(),
                role: MessageRole::Assistant,
                parts: (0..parts)
                    .map(|part| MessagePart::Text { id: format!("{id}-{part}"), text: "body".into() })
                    .collect(),
                created_at: 0,
                device_id: "device".into(),
                status: Some(MessageStatus::Complete),
                continuation_of: continuation_of.map(Into::into),
                duration_ms: None,
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
            })
            .unwrap();
        };
        for i in 0..10 {
            push(&format!("e{i}"), 2, None);
        }
        push("turn", 3, None);
        push("turn-1", 3, Some("turn"));
        push("prompt", 1, None);
        push("turn-2", 3, Some("turn"));
        let whole = join_continuation_entries(doc.read_entries().unwrap());
        let newest = |entries, parts| doc.read_newest_entries(entries, parts).unwrap();
        assert_eq!(newest(100, 1_000), whole);
        assert_eq!(newest(2, 1_000), whole[whole.len() - 2..]);
        assert_eq!(newest(2, 7).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["prompt"]);
        assert!(newest(1, 2).is_empty());
        push("orphan", 1, Some("nowhere"));
        let whole = join_continuation_entries(doc.read_entries().unwrap());
        assert_eq!(whole.last().unwrap().id, "orphan");
        assert!(newest(100, 1_000).iter().all(|e| e.id != "orphan"), "left out, for the whole read");
        assert_eq!(newest(100, 1_000), whole[..whole.len() - 1]);
    }

    #[test]
    fn generated_image_persists_updates_and_salvages() {
        let doc = SessionDoc::init("images").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a", "owner", 1).unwrap();
        let mut parts = vec![];
        let event = AgentEvent::GeneratedImage {
            id: "i:image".into(),
            path: "/uploads/a.png".into(),
            name: "generated.png".into(),
            mime_type: "image/png".into(),
        };
        fold_event_into_parts(&mut parts, &event);
        writer.sync(&parts).unwrap();
        if let MessagePart::Image { path, .. } = &mut parts[0] {
            *path = "/uploads/b.png".into();
        }
        writer.sync(&parts).unwrap();
        assert_eq!(doc.read_entries().unwrap()[0].parts, parts);
        let imported = LoroDoc::new();
        imported.import(&doc.export_snapshot().unwrap()).unwrap();
        let loaded = SessionDoc::from_doc(imported);
        assert_eq!(loaded.read_entries().unwrap()[0].parts, parts);
        let valid = serde_json::json!({"kind":"image", "id":"i", "path":"/uploads/i.png", "name":"i.png", "mimeType":"image/png", "isError":42});
        assert!(matches!(
            salvage_part(&valid, "a", 0),
            Some(MessagePart::Image { .. })
        ));
        for bad in [
            serde_json::json!({"kind":"image", "id":"i"}),
            serde_json::json!({"kind":"image", "id":"i", "path":"/x", "name":"x", "mimeType":"image/svg+xml"}),
        ] {
            assert!(matches!(
                from_doc_part(serde_json::from_value(bad.clone()).unwrap()),
                MessagePart::Error { .. }
            ));
            assert!(matches!(
                salvage_part(&bad, "a", 0),
                Some(MessagePart::Error { .. })
            ));
        }
    }

    #[test]
    fn visual_round_trips_and_degrades_without_a_path() {
        let doc = SessionDoc::init("visuals").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a", "owner", 1).unwrap();
        let mut parts = vec![];
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::Visual {
                id: "v:1".into(),
                path: "/uploads/v-1-visual.luau".into(),
                title: "Latency by region".into(),
                caption: Some("Source: metrics.csv, 7 days.".into()),
            },
        );
        writer.sync(&parts).unwrap();
        let imported = LoroDoc::new();
        imported.import(&doc.export_snapshot().unwrap()).unwrap();
        let loaded = SessionDoc::from_doc(imported);
        assert_eq!(loaded.read_entries().unwrap()[0].parts, parts);
        assert!(matches!(
            from_doc_part(
                serde_json::from_value(serde_json::json!({"kind":"visual", "id":"v", "name":"t"}))
                    .unwrap()
            ),
            MessagePart::Error { .. }
        ));
        assert!(matches!(
            from_doc_part(
                serde_json::from_value(serde_json::json!({"kind":"visual", "id":"v", "path":"/p"}))
                    .unwrap()
            ),
            MessagePart::Visual { .. }
        ));
    }

    fn user_entry(id: &str, text: &str) -> SessionMessageEntry {
        SessionMessageEntry {
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.into(),
            }],
            created_at: 1,
            device_id: "dev-a".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        }
    }

    #[test]
    fn round_trips_message_entries() {
        let doc = SessionDoc::init("chat-1").unwrap();
        doc.push_message(&user_entry("m1", "hello")).unwrap();
        let entries = doc.read_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "m1");
        assert_eq!(
            entries[0].parts,
            vec![MessagePart::Text {
                id: "t0".into(),
                text: "hello".into()
            }]
        );
        assert_eq!(doc.chat_id().as_deref(), Some("chat-1"));
    }

    #[test]
    fn a_turn_counts_its_duration_from_when_it_really_began() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let doc = SessionDoc::init("c1").unwrap();
        let mut w = SegmentWriter::begin(&doc, "e1", "dev", now - 5_000).unwrap();
        w.count_duration_from(now - 60_000);
        w.count_duration_from(now - 1_000);
        w.finish(&[], MessageStatus::Complete).unwrap();
        let entry = &doc.read_entries().unwrap()[0];
        assert_eq!(entry.created_at, now - 5_000, "the entry's own time is kept");
        let duration = entry.duration_ms.unwrap();
        assert!((60_000..65_000).contains(&duration), "{duration}");
    }

    #[test]
    fn todo_status_survives_the_doc_and_refreshes_in_place() {
        use zeron_proto::{TodoItem, TodoStatus};
        let todo = |items: Vec<TodoItem>| MessagePart::Tool {
            id: zeron_proto::LIVE_PLAN_TOOL_ID.into(),
            call: ToolCall::Todo { items },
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
        };
        let doc = SessionDoc::init("c1").unwrap();
        let mut w = SegmentWriter::begin(&doc, "e1", "dev", 1).unwrap();
        let first = todo(vec![
            TodoItem::new("read", TodoStatus::InProgress),
            TodoItem::new("fix", TodoStatus::Pending),
        ]);
        w.sync(std::slice::from_ref(&first)).unwrap();
        assert_eq!(doc.read_entries().unwrap()[0].parts, vec![first]);
        let second = todo(vec![
            TodoItem::new("read", TodoStatus::Completed),
            TodoItem::new("fix", TodoStatus::InProgress),
        ]);
        w.sync(std::slice::from_ref(&second)).unwrap();
        let entries = doc.read_entries().unwrap();
        assert_eq!(entries[0].parts, vec![second]);
    }

    #[test]
    fn legacy_todo_part_without_status_still_reads() {
        let part: DocPartJson = serde_json::from_value(serde_json::json!({
            "id": "t", "kind": "tool", "isError": false,
            "call": { "kind": "todo", "items": [
                { "text": "a", "done": true }, { "text": "b", "done": false }
            ]}
        }))
        .unwrap();
        let MessagePart::Tool {
            call: ToolCall::Todo { items },
            ..
        } = from_doc_part(part)
        else {
            panic!("a legacy todo part must still decode");
        };
        assert_eq!(items[0].status(), zeron_proto::TodoStatus::Completed);
        assert_eq!(items[1].status(), zeron_proto::TodoStatus::Pending);
    }

    #[test]
    fn segment_sync_persists_subagent_chip_fields_on_live_parts() {
        let doc = SessionDoc::init("c1").unwrap();
        let mut w = SegmentWriter::begin(&doc, "e1", "dev", 1).unwrap();
        let mut part = MessagePart::Tool {
            id: "call_alpha".into(),
            call: zeron_proto::ToolCall::Unknown {
                name: "Agent: alpha".into(),
                input: None,
            },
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
        };
        w.sync(std::slice::from_ref(&part)).unwrap();
        if let MessagePart::Tool {
            subagent_ref,
            subagent_status,
            subagent_tail,
            ..
        } = &mut part
        {
            *subagent_ref = Some("c1--sub--call_alpha".into());
            *subagent_status = Some(SubagentStatus::Running);
            *subagent_tail = Some("scanning".into());
        }
        w.sync(std::slice::from_ref(&part)).unwrap();
        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool {
                subagent_ref,
                subagent_status,
                subagent_tail,
                ..
            } => {
                assert_eq!(subagent_ref.as_deref(), Some("c1--sub--call_alpha"));
                assert_eq!(subagent_status, &Some(SubagentStatus::Running));
                assert_eq!(subagent_tail.as_deref(), Some("scanning"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn update_subagent_chip_refuses_non_spawn_parts() {
        let doc = SessionDoc::init("c1").unwrap();
        let mut w = SegmentWriter::begin(&doc, "e1", "dev", 1).unwrap();
        let tool = |id: &str, call: zeron_proto::ToolCall| MessagePart::Tool {
            id: id.into(),
            call,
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
        };
        let parts = vec![
            tool(
                "toolu_bash",
                zeron_proto::ToolCall::Exec {
                    command: "git clone …".into(),
                },
            ),
            tool(
                "toolu_spawn",
                zeron_proto::ToolCall::Unknown {
                    name: "Agent: scan".into(),
                    input: None,
                },
            ),
        ];
        w.sync(&parts).unwrap();
        assert!(doc.has_subagent_spawn("toolu_spawn"));
        assert!(!doc.has_subagent_spawn("toolu_bash"));
        assert!(!doc.has_subagent_spawn("toolu_elsewhere"));
        assert!(
            doc.update_subagent_chip(
                "toolu_spawn",
                Some("c1--sub--toolu_spawn"),
                Some("running"),
                None
            )
            .unwrap()
        );
        assert!(
            !doc.update_subagent_chip(
                "toolu_bash",
                Some("c1--sub--toolu_bash"),
                Some("done"),
                None
            )
            .unwrap()
        );
        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool {
                subagent_ref,
                subagent_status,
                ..
            } => {
                assert!(subagent_ref.is_none());
                assert!(subagent_status.is_none());
            }
            other => panic!("{other:?}"),
        }
        match &entries[0].parts[1] {
            MessagePart::Tool { subagent_ref, .. } => {
                assert_eq!(subagent_ref.as_deref(), Some("c1--sub--toolu_spawn"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn resolve_input_stamps_the_part_in_place() {
        let input = |id: &str| MessagePart::Input {
            id: id.into(),
            request_id: id.into(),
            questions: vec![],
            resolved: false,
            answers: None,
            asked_at_ms: None,
            answered_at_ms: None,
        };
        let doc = SessionDoc::init("chat-1").unwrap();
        doc.push_message(&SessionMessageEntry {
            id: "m1".into(),
            role: MessageRole::Assistant,
            parts: vec![input("r1"), input("r2")],
            created_at: 1,
            device_id: "dev-a".into(),
            status: Some(MessageStatus::Aborted),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
        let picked = vec![zeron_proto::UserInputAnswer {
            question_id: "q".into(),
            labels: vec!["B".into()],
            note: None,
        }];
        assert!(!doc.resolve_input("nope", Some(&picked), 5).unwrap());
        assert!(doc.resolve_input("r1", Some(&picked), 5).unwrap());
        assert!(doc.resolve_input("r2", Some(&[]), 5).unwrap());
        let entries = doc.read_entries().unwrap();
        assert!(matches!(
            &entries[0].parts[0],
            MessagePart::Input {
                resolved: true,
                answered_at_ms: Some(5),
                answers: Some(a),
                ..
            } if *a == picked
        ));
        assert!(matches!(
            &entries[0].parts[1],
            MessagePart::Input { resolved: true, answers: Some(a), .. } if a.is_empty()
        ));
    }

    #[test]
    fn input_answers_round_trip_and_old_parts_read_as_unrecorded() {
        let answered = MessagePart::Input {
            id: "r1".into(),
            request_id: "r1".into(),
            questions: vec![],
            resolved: true,
            answers: Some(vec![zeron_proto::UserInputAnswer {
                question_id: "q".into(),
                labels: vec!["Deep dive".into()],
                note: None,
            }]),
            asked_at_ms: None,
            answered_at_ms: None,
        };
        let doc = SessionDoc::init("chat-1").unwrap();
        doc.push_message(&SessionMessageEntry {
            id: "m1".into(),
            role: MessageRole::Assistant,
            parts: vec![answered.clone()],
            created_at: 1,
            device_id: "dev-a".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
        })
        .unwrap();
        assert_eq!(doc.read_entries().unwrap()[0].parts[0], answered);
        let legacy = from_doc_part(DocPartJson {
            id: "r0".into(),
            kind: "input".into(),
            questions: Some(serde_json::json!([])),
            resolved: Some(true),
            ..Default::default()
        });
        assert!(matches!(legacy, MessagePart::Input { answers: None, .. }));
    }

    #[test]
    fn snapshot_round_trips_between_docs() {
        let doc = SessionDoc::init("chat-1").unwrap();
        doc.push_message(&user_entry("m1", "hello")).unwrap();
        let bytes = doc.export_snapshot().unwrap();

        let other = LoroDoc::new();
        other.import(&bytes).unwrap();
        let restored = SessionDoc::from_doc(other);
        assert_eq!(
            restored.read_entries().unwrap(),
            doc.read_entries().unwrap()
        );
    }

    #[test]
    fn two_peers_converge_on_concurrent_inserts() {
        let a = SessionDoc::init("chat-1").unwrap();
        let b = SessionDoc::from_doc({
            let d = LoroDoc::new();
            d.import(&a.export_snapshot().unwrap()).unwrap();
            d
        });
        a.push_message(&user_entry("m-a", "from a")).unwrap();
        b.push_message(&user_entry("m-b", "from b")).unwrap();

        let a_update = a
            .doc()
            .export(ExportMode::updates(&b.doc().oplog_vv()))
            .unwrap();
        let b_update = b
            .doc()
            .export(ExportMode::updates(&a.doc().oplog_vv()))
            .unwrap();
        b.doc().import(&a_update).unwrap();
        a.doc().import(&b_update).unwrap();

        let ea = a.read_entries().unwrap();
        let eb = b.read_entries().unwrap();
        assert_eq!(ea, eb);
        assert_eq!(ea.len(), 2);
    }

    #[test]
    fn tool_preview_paths_round_trip_through_the_doc() {
        let doc = SessionDoc::init("previews").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev", 1).unwrap();
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "t".into(),
                call: ToolCall::ReadFile {
                    path: "/tmp/shots/1.png".into(),
                },
            },
        );
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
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
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool { preview_paths, .. } => {
                assert_eq!(preview_paths, &vec!["/uploads/abc-image.png".to_string()]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn segment_writer_streams_text_incrementally() {
        let doc = SessionDoc::init("chat-1").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();

        let mut folded = Vec::new();
        fold_event_into_parts(&mut folded, &AgentEvent::TextDelta { text: "Hel".into() });
        writer.sync(&folded).unwrap();
        fold_event_into_parts(&mut folded, &AgentEvent::TextDelta { text: "lo".into() });
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "tool-1".into(),
                call: ToolCall::Exec {
                    command: "ls".into(),
                },
            },
        );
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                id: "tool-1".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
        );
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();

        let entries = doc.read_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, Some(MessageStatus::Complete));
        assert!(
            entries[0].duration_ms.is_some(),
            "finish stamps how long the turn ran"
        );
        assert_eq!(entries[0].parts.len(), 2);
        match &entries[0].parts[0] {
            MessagePart::Text { text, .. } => assert_eq!(text, "Hello"),
            other => panic!("unexpected {other:?}"),
        }
        match &entries[0].parts[1] {
            MessagePart::Tool {
                resolved, is_error, ..
            } => {
                assert!(*resolved);
                assert!(!*is_error);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn segment_writer_streams_reasoning_incrementally() {
        let doc = SessionDoc::init("chat-r").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();

        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ReasoningDelta {
                text: "let me ".into(),
            },
        );
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ReasoningDelta {
                text: "think".into(),
            },
        );
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::TextDelta {
                text: "Done".into(),
            },
        );
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();

        let entries = doc.read_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].parts.len(), 2);
        match &entries[0].parts[0] {
            MessagePart::Reasoning { id, text } => {
                assert_eq!(id, "r0");
                assert_eq!(text, "let me think");
            }
            other => panic!("unexpected {other:?}"),
        }
        match &entries[0].parts[1] {
            MessagePart::Text { text, .. } => assert_eq!(text, "Done"),
            other => panic!("unexpected {other:?}"),
        }

        let value = doc.doc.get_deep_value().to_json_value();
        let part = &value["messages"][0]["parts"][0];
        assert_eq!(part["kind"], "reasoning");
        assert_eq!(part["reasoning"], "let me think");
        assert!(part.get("text").is_none(), "{part:?}");
    }

    #[test]
    fn segment_writer_round_trips_stripped_tool_fields() {
        let doc = SessionDoc::init("chat-2").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();

        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "t1".into(),
                call: ToolCall::EditFile {
                    path: "/w/a.rs".into(),
                    old_string: None,
                    new_string: None,
                },
            },
        );
        writer.sync(&folded).unwrap();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: Some("total 0\nmore lines".into()),
                diff: Some(zeron_proto::ToolDiff {
                    path: "/w/a.rs".into(),
                    old_text: Some("old\n".into()),
                    new_text: "new\n".into(),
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
        crate::parts::apply_sidecar_refs("chat-2", &mut folded);
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();

        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool {
                output,
                output_ref,
                output_bytes,
                diff,
                diff_ref,
                diff_stats,
                ..
            } => {
                assert_eq!(output.as_deref(), None);
                assert_eq!(output_ref.as_deref(), None);
                assert_eq!(*output_bytes, None);
                assert!(diff.is_none(), "no inline diff text in the doc");
                assert_eq!(diff_ref.as_deref(), Some("chat-2/t1.diff"));
                let stats = diff_stats.as_ref().expect("stats survive");
                assert_eq!(stats[0].path, "/w/a.rs");
                assert_eq!((stats[0].additions, stats[0].deletions), (1, 1));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_stamped_delegate_route_round_trips_through_the_segment_writer() {
        let doc = SessionDoc::init("chat-4").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "t1".into(),
                call: ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "delegate_task".into(),
                    input: Some(serde_json::json!({ "task": "write the parser" })),
                },
            },
        );
        writer.sync(&folded).unwrap();
        let route = zeron_proto::ChildRoute {
            source: "fell_back".into(),
            role: Some("worker".into()),
            reason: Some("Codex out of quota".into()),
            resets_at: Some(9_000),
            ..Default::default()
        };
        if let MessagePart::Tool { delegate_route, .. } = &mut folded[0] {
            *delegate_route = Some(route.clone());
        }
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        match &doc.read_entries().unwrap()[0].parts[0] {
            MessagePart::Tool { delegate_route, .. } => {
                assert_eq!(delegate_route.as_ref(), Some(&route));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_closed_html_render_page_stays_closed_through_the_rest_of_its_turn() {
        let doc = SessionDoc::init("chat-5").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();
        let mut folded = Vec::new();
        for (id, title) in [("t1", "Round 1"), ("t2", "Round 2")] {
            fold_event_into_parts(
                &mut folded,
                &AgentEvent::ToolCall {
                    id: id.into(),
                    call: ToolCall::Mcp {
                        server: "zeron".into(),
                        tool: "html_render".into(),
                        input: Some(serde_json::json!({ "html": "<p>x</p>", "title": title })),
                    },
                },
            );
            if let Some(MessagePart::Tool { html_render, .. }) = folded.last_mut() {
                *html_render = Some(zeron_proto::html_render::HtmlRenderRef {
                    path: format!("html/{id}.html"),
                    title: title.into(),
                    height: 400,
                    url: None,
                    groups: vec!["A".into()],
                    closed: false,
                    shown_in: Vec::new(),
                    from: None,
                });
            }
        }
        writer.sync(&folded).unwrap();
        assert_eq!(doc.close_html_pages(&[" Round\n1 ".into()]).unwrap(), 1);
        assert_eq!(doc.close_html_pages(&["Round 1".into()]).unwrap(), 0);
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "t1".into(),
                is_error: false,
                output: None,
                diff: None,
                exit_code: None,
            },
        );
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        let closed: Vec<(String, bool)> = doc.read_entries().unwrap()[0]
            .parts
            .iter()
            .filter_map(|p| match p {
                MessagePart::Tool {
                    html_render: Some(page),
                    ..
                } => Some((page.title.clone(), page.closed)),
                _ => None,
            })
            .collect();
        assert_eq!(
            closed,
            [("Round 1".to_owned(), true), ("Round 2".to_owned(), false)]
        );
    }

    /// A command's tail, exit code and trimmed flag land in the doc on its
    /// result (an in-place update of the part pushed with its call) and read
    /// back as written.
    #[test]
    fn a_command_tail_round_trips_through_the_doc() {
        let doc = SessionDoc::init("chat-4").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "c1".into(),
                call: ToolCall::Exec {
                    command: "cargo test".into(),
                },
            },
        );
        writer.sync(&folded).unwrap();
        let full: String = (1..=80).map(|i| format!("line {i}\n")).collect();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                image_payloads: Vec::new(),
                preview_paths: Vec::new(),
                id: "c1".into(),
                is_error: true,
                output: Some(full.clone()),
                diff: None,
                exit_code: Some(101),
            },
        );
        writer.sync(&folded).unwrap();
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool {
                output: Some(tail),
                output_bytes,
                exit_code,
                output_truncated,
                output_lines,
                is_error,
                ..
            } => {
                assert!(*is_error);
                assert_eq!(*exit_code, Some(101));
                assert!(*output_truncated);
                assert_eq!(*output_bytes, Some(full.len() as u64));
                assert_eq!(tail.lines().count(), crate::parts::COMMAND_TAIL_MAX_LINES);
                assert_eq!(*output_lines, Some(80));
                assert!(tail.ends_with("line 80"));
            }
            other => panic!("unexpected {other:?}"),
        }
        let snapshot = doc.export_snapshot().unwrap();
        let replica = loro::LoroDoc::new();
        replica.import(&snapshot).unwrap();
        let entries = SessionDoc::from_doc(replica).read_entries().unwrap();
        assert!(matches!(
            &entries[0].parts[0],
            MessagePart::Tool {
                exit_code: Some(101),
                output_truncated: true,
                output_lines: Some(80),
                ..
            }
        ));
    }

    #[test]
    fn a_review_round_trips_through_the_doc() {
        use zeron_proto::{ToolReview, ToolReviewStatus};
        let doc = SessionDoc::init("chat-5").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 5).unwrap();
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "c1".into(),
                call: ToolCall::Exec {
                    command: "rm -rf ~/x".into(),
                },
            },
        );
        writer.sync(&folded).unwrap();
        for status in [ToolReviewStatus::Reviewing, ToolReviewStatus::Denied] {
            fold_event_into_parts(
                &mut folded,
                &AgentEvent::ToolReviewed {
                    id: "c1".into(),
                    review: ToolReview {
                        status,
                        risk: Some("high".into()),
                        reason: Some("outside the workspace".into()),
                    },
                },
            );
            writer.sync(&folded).unwrap();
        }
        writer.finish(&folded, MessageStatus::Complete).unwrap();
        let snapshot = doc.export_snapshot().unwrap();
        let replica = loro::LoroDoc::new();
        replica.import(&snapshot).unwrap();
        for entries in [
            doc.read_entries().unwrap(),
            SessionDoc::from_doc(replica).read_entries().unwrap(),
        ] {
            match &entries[0].parts[0] {
                MessagePart::Tool {
                    review: Some(review),
                    ..
                } => {
                    assert_eq!(review.status, ToolReviewStatus::Denied);
                    assert_eq!(review.risk.as_deref(), Some("high"));
                    assert_eq!(review.reason.as_deref(), Some("outside the workspace"));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    #[test]
    fn pre_strip_doc_parts_still_round_trip() {
        let doc = SessionDoc::init("chat-3").unwrap();
        doc.push_message(&SessionMessageEntry {
            id: "m1".into(),
            role: MessageRole::Assistant,
            parts: vec![MessagePart::Tool {
                id: "t1".into(),
                call: ToolCall::Exec {
                    command: "ls".into(),
                },
                is_error: false,
                resolved: true,
                output: Some("full inline output\nline 2".into()),
                diff: Some(zeron_proto::ToolDiff {
                    path: "/w/a.rs".into(),
                    old_text: Some("old".into()),
                    new_text: "new".into(),
                    start_line: None,
                    truncated: false,
                    total_additions: None,
                    total_deletions: None,
                }),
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
            }],
            created_at: 1,
            device_id: "dev-a".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
        let entries = doc.read_entries().unwrap();
        match &entries[0].parts[0] {
            MessagePart::Tool { output, diff, .. } => {
                assert_eq!(output.as_deref(), Some("full inline output\nline 2"));
                assert_eq!(diff.as_ref().unwrap().new_text, "new");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn set_message_status_stamps_existing_entry() {
        let doc = SessionDoc::init("chat-1").unwrap();
        let mut entry = user_entry("m1", "hello");
        entry.role = MessageRole::Assistant;
        entry.status = Some(MessageStatus::Streaming);
        doc.push_message(&entry).unwrap();

        assert!(
            doc.set_message_status("m1", MessageStatus::Aborted)
                .unwrap()
        );
        assert!(
            !doc.set_message_status("nope", MessageStatus::Aborted)
                .unwrap()
        );
        let entries = doc.read_entries().unwrap();
        assert_eq!(entries[0].status, Some(MessageStatus::Aborted));
    }

    #[test]
    fn command_queue_and_outcome_round_trip() {
        use crate::commands::{SessionCommandPayload, SessionCommandStatus};
        let doc = SessionDoc::init("chat-1").unwrap();
        let entry = SessionCommandEntry {
            id: "c1".into(),
            payload: SessionCommandPayload::Steer {
                prompt: "focus".into(),
                message_id: Some("m1".into()),
            },
            issued_by: "dev-b".into(),
            issued_at: 10,
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        };
        doc.queue_command(&entry).unwrap();
        doc.set_command_status("c1", SessionCommandStatus::Applied, None)
            .unwrap();
        let commands = doc.read_commands().unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].status, SessionCommandStatus::Applied);
        assert_eq!(commands[0].payload, entry.payload);

        let status = || doc.read_commands().unwrap()[0].status;
        doc.push_queued(&crate::queue::QueuedMessage::new("m1", "focus", "dev-b")).unwrap();
        assert!(doc.remove_queued("m1").unwrap());
        assert_eq!(status(), SessionCommandStatus::Cancelled, "taken back out of the queue");
        doc.set_command_status("c1", SessionCommandStatus::Applied, None).unwrap();
        doc.push_message(&user_entry("m0", "stays")).unwrap();
        doc.push_message(&user_entry("m1", "focus")).unwrap();
        assert_eq!(doc.truncate_from("m1").unwrap(), 1);
        assert_eq!(status(), SessionCommandStatus::Cancelled, "the chat went back to before it");
    }

    #[test]
    fn tail_materializes_last_n_joined() {
        let doc = SessionDoc::init("chat-1").unwrap();
        for i in 0..5 {
            doc.push_message(&user_entry(&format!("m{i}"), &format!("msg {i}")))
                .unwrap();
        }
        let tail = materialize_tail(&doc, 99, 2).unwrap();
        assert_eq!(tail.total_messages, 5);
        assert_eq!(tail.messages.len(), 2);
        assert_eq!(tail.messages[1].id, "m4");
        assert_eq!(tail.chat_id, "chat-1");
    }

    #[test]
    fn malformed_entries_salvage_instead_of_vanishing() {
        let v = serde_json::json!({
            "role": "assistant",
            "createdAt": 123,
            "parts": [
                { "id": "p1", "text": "still readable" },
                { "opaque": true },
                { "id": "p3", "kind": "text", "text": "well-formed" }
            ]
        });
        let entry = entry_from_json(v.clone()).expect("salvaged");
        assert!(
            entry.id.starts_with("recovered-"),
            "deterministic stand-in id"
        );
        let again = entry_from_json(v).expect("salvaged again");
        assert_eq!(entry.id, again.id, "recovered id is stable across reads");
        assert_eq!(entry.role, MessageRole::Assistant);
        assert_eq!(entry.created_at, 123);
        assert_eq!(
            entry.parts.len(),
            2,
            "text parts survive, contentless part dropped"
        );
        match &entry.parts[0] {
            MessagePart::Text { text, .. } => assert_eq!(text, "still readable"),
            other => panic!("unexpected {other:?}"),
        }

        let v = serde_json::json!({
            "role": "assistant",
            "createdAt": 1,
            "parts": [ { "id": "t1", "call": { "kind": "exec", "command": "ls" }, "output": "x" } ]
        });
        let entry = entry_from_json(v).expect("salvaged");
        assert!(matches!(
            &entry.parts[0],
            MessagePart::Tool { resolved: true, .. }
        ));

        assert!(entry_from_json(serde_json::json!("garbage")).is_err());
        assert!(entry_from_json(serde_json::json!(42)).is_err());

        let v = serde_json::json!({
            "id": "m1", "role": "user", "createdAt": 5, "deviceId": "d",
            "parts": [ { "id": "p", "kind": "text", "text": "hi" } ]
        });
        let entry = entry_from_json(v).expect("strict");
        assert_eq!(entry.id, "m1");
    }
}

#[cfg(test)]
mod context_usage_tests {
    use super::*;
    #[test]
    fn context_snapshot_survives_remote_import_restart_and_rebuild() {
        let host = SessionDoc::init("context-chat").unwrap();
        assert_eq!(host.context_usage(), None);
        host.update_context_usage(Some(150_000), Some(200_000))
            .unwrap();
        let replica = SessionDoc::from_doc(LoroDoc::new());
        replica
            .doc()
            .import(&host.export_snapshot().unwrap())
            .unwrap();
        assert_eq!(replica.context_usage(), host.context_usage());
        let version = host.doc().oplog_vv();
        host.update_context_usage(Some(0), Some(0)).unwrap();
        replica
            .doc()
            .import(&host.doc().export(ExportMode::updates(&version)).unwrap())
            .unwrap();
        assert_eq!(
            replica.context_usage(),
            Some(zeron_proto::ContextUsage {
                tokens: Some(0),
                window: Some(200_000)
            })
        );
        host.update_context_usage(None, Some(1_000_000)).unwrap();
        assert_eq!(host.context_usage().unwrap().tokens, Some(0));
        let rebuilt = crate::rebuild_thin_doc(&host).unwrap().doc;
        assert_eq!(rebuilt.context_usage(), host.context_usage());
        rebuilt.clear_context_usage().unwrap();
        assert_eq!(rebuilt.context_usage(), None);
    }

    #[test]
    fn the_baseline_is_the_first_reading_after_a_reset() {
        let doc = SessionDoc::init("baseline-chat").unwrap();
        doc.settle_context_baseline(90_000).unwrap();
        assert_eq!(doc.context_baseline(), 0, "no reset seen: raw context");
        doc.reset_context_baseline().unwrap();
        assert_eq!(doc.context_baseline(), 0);
        doc.settle_context_baseline(0).unwrap();
        doc.settle_context_baseline(61_000).unwrap();
        doc.settle_context_baseline(75_000).unwrap();
        assert_eq!(doc.context_baseline(), 61_000);
        doc.reset_context_baseline().unwrap();
        doc.settle_context_baseline(58_000).unwrap();
        assert_eq!(doc.context_baseline(), 58_000);
    }
}

#[cfg(test)]
mod computer_marker_tests {
    use super::*;
    use crate::{QueuedMessage, SessionCommandEntry, SessionCommandPayload, SessionCommandStatus};
    use zeron_proto::{UserInputAnswer, UserInputQuestion};

    fn replica(doc: &SessionDoc) -> SessionDoc {
        let copy = SessionDoc::from_doc(LoroDoc::new());
        copy.doc().import(&doc.export_snapshot().unwrap()).unwrap();
        copy
    }

    fn entry(id: &str, role: MessageRole, parts: Vec<MessagePart>) -> SessionMessageEntry {
        SessionMessageEntry {
            id: id.into(),
            role,
            parts,
            created_at: 1,
            device_id: "dev-a".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        }
    }

    fn question() -> UserInputQuestion {
        UserInputQuestion {
            approval: false,
            note: None,
            id: "q1".into(),
            header: "Foreground".into(),
            question: "Can I bring Safari to the front?".into(),
            options: vec!["Yes".into(), "No".into()],
            multi_select: false,
            kind: None,
            prefill: None,
            multiline: false,
            action: None,
            details: Vec::new(),
            allow_note: false,
            quick: false,
        }
    }

    #[test]
    fn fork_import_and_answer_markers_survive_the_loro_writer_and_a_replica() {
        let doc = SessionDoc::init("fork").unwrap();
        let mut copied = entry(
            "u1",
            MessageRole::User,
            vec![MessagePart::Text {
                id: "t0".into(),
                text: "show me the browser".into(),
            }],
        );
        copied.fork_import = true;
        doc.push_message(&copied).unwrap();
        let mut answer = entry(
            "u2",
            MessageRole::User,
            vec![MessagePart::Text {
                id: "t0".into(),
                text: "Answering your earlier question:".into(),
            }],
        );
        answer.answers_request_id = Some("r1".into());
        doc.push_message(&answer).unwrap();
        doc.push_message(&entry("u3", MessageRole::User, vec![]))
            .unwrap();

        for read in [
            doc.read_entries().unwrap(),
            replica(&doc).read_entries().unwrap(),
        ] {
            assert!(read[0].fork_import);
            assert_eq!(read[0].answers_request_id, None);
            assert!(!read[1].fork_import);
            assert_eq!(read[1].answers_request_id.as_deref(), Some("r1"));
            assert!(!read[2].fork_import);
            assert_eq!(read[2].answers_request_id, None);
        }

        let raw = serde_json::json!({
            "role": "user",
            "createdAt": "not a number",
            "forkImport": true,
            "answersRequestId": "r9",
        });
        let salvaged = entry_from_json(raw).unwrap();
        assert!(salvaged.fork_import);
        assert_eq!(salvaged.answers_request_id.as_deref(), Some("r9"));
    }

    #[test]
    fn an_input_question_kind_this_build_does_not_know_keeps_the_entry_and_the_part() {
        let raw = serde_json::json!({
            "id": "a1",
            "role": "assistant",
            "createdAt": 1,
            "deviceId": "dev-a",
            "parts": [
                { "id": "t0", "kind": "text", "text": "Working" },
                {
                    "id": "r1",
                    "kind": "input",
                    "resolved": false,
                    "questions": [{
                        "id": "future",
                        "header": "Computer",
                        "question": "?",
                        "options": ["Yes"],
                        "kind": { "type": "futureKind" },
                    }],
                },
            ],
        });
        let entry = entry_from_json(raw).unwrap();
        assert_eq!(entry.parts.len(), 2);
        assert!(matches!(
            &entry.parts[1],
            MessagePart::Input { request_id, questions, resolved: false, .. }
                if request_id == "r1" && questions.is_empty()
        ));
    }

    #[test]
    fn input_answers_persist_through_the_live_fold_and_the_dead_run_resolve() {
        let doc = SessionDoc::init("answers").unwrap();
        let mut writer = SegmentWriter::begin(&doc, "a1", "dev-a", 1).unwrap();
        let mut parts = Vec::new();
        crate::fold_event_into_parts(
            &mut parts,
            &zeron_proto::AgentEvent::InputRequested {
                request_id: "r1".into(),
                questions: vec![question()],
            },
        );
        writer.sync(&parts).unwrap();
        let answers = vec![UserInputAnswer {
            question_id: "q1".into(),
            labels: vec!["No".into()],
            note: None,
        }];
        crate::fold_event_into_parts(
            &mut parts,
            &zeron_proto::AgentEvent::InputResolved {
                request_id: "r1".into(),
                answers: Some(answers.clone()),
            },
        );
        writer.finish(&parts, MessageStatus::Complete).unwrap();
        let read = replica(&doc).read_entries().unwrap();
        assert!(matches!(
            &read[0].parts[0],
            MessagePart::Input { resolved: true, answers: Some(a), .. } if *a == answers
        ));

        let dead = SessionDoc::init("dead").unwrap();
        dead.push_message(&entry(
            "a1",
            MessageRole::Assistant,
            vec![MessagePart::Input {
                id: "r2".into(),
                request_id: "r2".into(),
                questions: vec![question()],
                resolved: false,
                answers: None,
                asked_at_ms: None,
                answered_at_ms: None,
            }],
        ))
        .unwrap();
        assert!(dead.resolve_input("r2", Some(&answers), 5).unwrap());
        assert!(matches!(
            &replica(&dead).read_entries().unwrap()[0].parts[0],
            MessagePart::Input { resolved: true, answers: Some(a), .. } if *a == answers
        ));
    }

    #[test]
    fn computer_generation_rides_the_chat_meta_queue_rows_and_commands() {
        let host = SessionDoc::init("gen").unwrap();
        assert_eq!(host.computer_generation(), 0);
        host.set_computer_generation(2).unwrap();
        host.set_computer_generation(1).unwrap();
        assert_eq!(host.computer_generation(), 2);
        assert_eq!(replica(&host).computer_generation(), 2);

        let mut row = QueuedMessage::new("q1", "/computer-use open Calculator", "dev-a");
        row.computer_generation = Some(2);
        host.push_queued(&row).unwrap();
        host.push_queued(&QueuedMessage::new("q2", "plain", "dev-a"))
            .unwrap();
        let queue = replica(&host).read_queue().unwrap();
        assert_eq!(queue[0].computer_generation, Some(2));
        assert_eq!(queue[1].computer_generation, None);

        host.queue_command(&SessionCommandEntry {
            id: "c1".into(),
            payload: SessionCommandPayload::Steer {
                prompt: "/computer-use".into(),
                message_id: None,
            },
            issued_by: "dev-a".into(),
            issued_at: 1,
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: Some(2),
        })
        .unwrap();
        assert_eq!(
            replica(&host).read_commands().unwrap()[0].computer_generation,
            Some(2)
        );
    }
}

