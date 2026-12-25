use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug)]
pub(crate) enum Frame {
    System(SystemFrame),
    StreamEvent(StreamEventFrame),
    Assistant(MessageFrame),
    User(MessageFrame),
    RateLimit(RateLimitFrame),
    Result(ResultFrame),
    ControlRequest(ControlRequestFrame),
    ControlResponse(ControlResponseFrame),
    CommandLifecycle(CommandLifecycleFrame),
    PromptSuggestion(String),
    /// control_cancel_request / anything unknown.
    Other,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ControlResponseFrame {
    #[serde(default)]
    pub response: ControlResponseBody,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ControlResponseBody {
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub error: Option<Value>,
}

impl ControlResponseBody {
    pub fn error_message(&self) -> Option<String> {
        if self.subtype != "error" {
            return None;
        }
        Some(match &self.error {
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
            Some(other @ Value::Object(_)) => other
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| other.to_string()),
            _ => "the request failed".to_owned(),
        })
    }
}

/// `{"type":"command_lifecycle","command_uuid":…,"state":…}` — emitted for
/// every stdin user message carrying a `uuid` (verified live against CLI
/// 2.1.286): `queued` when read, `started` when a turn takes it up (a `next`
/// steer starts mid-turn, at the step boundary it folds into), then
/// `completed` or `cancelled` (its turn was aborted by an interrupt). Background-task wake turns carry no command at all.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct CommandLifecycleFrame {
    #[serde(default)]
    pub command_uuid: String,
    #[serde(default)]
    pub state: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SystemFrame {
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default, alias = "toolUseId")]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, alias = "taskId")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub owned_by_subagent: bool,
    #[serde(default)]
    pub subagent_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub prompt: Option<Value>,
    #[serde(default)]
    pub spawn_depth: Option<u32>,
    #[serde(default)]
    pub is_backgrounded: Option<bool>,
    /// `compact_boundary`: the CLI's own measurement of the compaction it
    /// just performed.
    #[serde(default)]
    pub compact_metadata: Option<CompactMetadata>,
    /// `background_tasks_changed`: every background task the session holds
    /// now (agents and shells) — the authoritative set, not a delta.
    #[serde(default)]
    pub tasks: Option<Vec<Value>>,
    #[serde(default)]
    pub attempt: Option<u64>,
    #[serde(default)]
    pub max_retries: Option<u64>,
    #[serde(default)]
    pub retry_delay_ms: Option<f64>,
    #[serde(default)]
    pub error_status: Option<u64>,
    #[serde(default)]
    pub error: Option<Value>,
    #[serde(default)]
    pub usage: Option<Value>,
    #[serde(default)]
    pub memory_paths: Option<Value>,
    /// `init` and `status`: the permission mode the CLI is in now. A `status`
    /// follows every change, ours or its own (leaving plan mode).
    #[serde(default, rename = "permissionMode")]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub text: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BackgroundTaskFrame {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub task_type: String,
    #[serde(default)]
    pub description: String,
}

/// `system`/`compact_boundary` `compact_metadata` — only the occupancy fields
/// the context meter needs (`trigger`, `cumulative_dropped_tokens` and
/// `duration_ms` ride the same object and are ignored).
#[derive(Debug, Default, Deserialize)]
pub(crate) struct CompactMetadata {
    #[serde(default)]
    pub pre_tokens: Option<u64>,
    #[serde(default)]
    pub post_tokens: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct StreamEventFrame {
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default)]
    pub event: StreamEventBody,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct StreamEventBody {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub delta: Delta,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Delta {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub stop_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct MessageFrame {
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default)]
    pub message: MessageBody,
    /// The CLI's own id for this message in its transcript — the handle
    /// `--resume-session-at` cuts at. User frames carry it only under
    /// `--replay-user-messages`.
    #[serde(default)]
    pub uuid: Option<String>,
    /// Terse assistant-level error code (`rate_limit`, `billing_error`, …).
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, rename = "isMeta", alias = "is_meta")]
    pub is_meta: bool,
    #[serde(default, rename = "toolUseResult", alias = "tool_use_result")]
    pub tool_use_result: Option<Value>,
    #[serde(default, rename = "isSynthetic", alias = "is_synthetic")]
    pub is_synthetic: bool,
    #[serde(default)]
    pub local_command_run: Option<LocalCommandRun>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LocalCommandRun {
    #[serde(default)]
    pub command: Value,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct MessageBody {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<Value>,
    #[serde(default)]
    pub content: Value,
}

impl MessageBody {
    pub fn blocks(&self) -> impl Iterator<Item = ContentBlock> + '_ {
        self.content
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|b| serde_json::from_value(b.clone()).ok())
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ContentBlock {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub tool_use_id: String,
    #[serde(default)]
    pub is_error: Option<bool>,
    #[serde(default)]
    pub content: Value,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RateLimitFrame {
    #[serde(default)]
    pub rate_limit_info: RateLimitInfo,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RateLimitInfo {
    #[serde(default)]
    pub status: String,
    #[serde(rename = "rateLimitType", default)]
    pub rate_limit_type: Option<String>,
    #[serde(rename = "overageStatus", default)]
    pub overage_status: Option<String>,
    #[serde(rename = "isUsingOverage", default)]
    pub is_using_overage: bool,
    #[serde(rename = "overageInUse", default)]
    pub overage_in_use: bool,
    #[serde(rename = "resetsAt", default)]
    pub resets_at: Option<i64>,
}

impl RateLimitInfo {
    pub fn blocks(&self) -> bool {
        self.status == "rejected"
            && !matches!(
                self.overage_status.as_deref(),
                Some("allowed" | "allowed_warning")
            )
            && !self.is_using_overage
            && !self.overage_in_use
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ResultFrame {
    #[serde(default, rename = "modelUsage")]
    pub model_usage: std::collections::BTreeMap<String, Value>,
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub errors: Vec<Value>,
    #[serde(default)]
    pub usage: UsageBody,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub total_cost_usd: Option<f64>,
    /// Set on API failures the CLI still files under `subtype: "success"`
    /// (an invalid key, an overloaded or rate-limited API): the turn did no
    /// real work.
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub terminal_reason: Option<String>,
    #[serde(default)]
    pub api_error_status: Option<u64>,
    #[serde(default)]
    pub queued_turn_count: Option<u64>,
    #[serde(skip)]
    pub unreadable: bool,
}

impl ResultFrame {
    fn unreadable(line: &str) -> Self {
        Self {
            is_error: line.contains("\"is_error\":true"),
            unreadable: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct UsageBody {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    #[serde(default)]
    pub cache_creation: CacheCreation,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct CacheCreation {
    #[serde(default)]
    pub ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    pub ephemeral_1h_input_tokens: u64,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ControlRequestFrame {
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub request: ControlRequestBody,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ControlRequestBody {
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub callback_id: String,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub input: Value,
}

pub(crate) fn parse_frame(line: &str) -> Result<Frame, serde_json::Error> {
    let error = match parse_value(line).and_then(typed_frame) {
        Ok(frame) => return Ok(frame),
        Err(error) => error,
    };
    if let Ok(mut value) = parse_value(line) {
        strip_nulls(&mut value);
        if let Ok(frame) = typed_frame(value) {
            return Ok(frame);
        }
    }
    match top_level_string(line, "type") {
        Some("result") => Ok(Frame::Result(ResultFrame::unreadable(line))),
        // The CLI waits for an answer to it.
        Some("control_request") => match top_level_string(line, "request_id") {
            Some(id) => Ok(Frame::ControlRequest(ControlRequestFrame {
                request_id: id.to_owned(),
                request: ControlRequestBody {
                    subtype: "unreadable".to_owned(),
                    ..Default::default()
                },
            })),
            None => Err(error),
        },
        _ => Err(error),
    }
}

fn top_level_string<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1)?,
            b'"' => {
                let start = i + 1;
                let end = string_end(bytes, start)?;
                i = end + 1;
                if depth == 1
                    && &line[start..end] == key
                    && let Some(value) = line[i..].trim_start().strip_prefix(':')
                {
                    let value = value.trim_start().strip_prefix('"')?;
                    return Some(&value[..string_end(value.as_bytes(), 0)?]);
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn parse_value(line: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(line).or_else(|error| match repair_lone_surrogates(line) {
        Some(repaired) => serde_json::from_str(&repaired),
        None => Err(error),
    })
}

fn typed_frame(value: Value) -> Result<Frame, serde_json::Error> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let frame = match kind {
        "system" => Frame::System(serde_json::from_value(value)?),
        "stream_event" => Frame::StreamEvent(serde_json::from_value(value)?),
        "assistant" => Frame::Assistant(serde_json::from_value(value)?),
        "user" => Frame::User(serde_json::from_value(value)?),
        "rate_limit_event" => Frame::RateLimit(serde_json::from_value(value)?),
        "result" => Frame::Result(serde_json::from_value(value)?),
        "control_request" => Frame::ControlRequest(serde_json::from_value(value)?),
        "control_response" => Frame::ControlResponse(serde_json::from_value(value)?),
        "command_lifecycle" => Frame::CommandLifecycle(serde_json::from_value(value)?),
        "prompt_suggestion" => Frame::PromptSuggestion(
            value["suggestion"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned(),
        ),
        _ => Frame::Other,
    };
    Ok(frame)
}

fn strip_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(strip_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

fn repair_lone_surrogates(line: &str) -> Option<String> {
    fn unit(bytes: &[u8], at: usize) -> Option<u16> {
        if bytes.get(at..at + 2)? != b"\\u" {
            return None;
        }
        let hex = std::str::from_utf8(bytes.get(at + 2..at + 6)?).ok()?;
        u16::from_str_radix(hex, 16).ok()
    }
    let high = |u: u16| (0xD800..0xDC00).contains(&u);
    let low = |u: u16| (0xDC00..0xE000).contains(&u);
    let bytes = line.as_bytes();
    let mut out = String::new();
    let (mut at, mut copied) = (0, 0);
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let Some(u) = unit(bytes, at) else {
            at += 2;
            continue;
        };
        if high(u) && unit(bytes, at + 6).is_some_and(low) {
            at += 12;
            continue;
        }
        if high(u) || low(u) {
            out.push_str(&line[copied..at]);
            out.push_str("\\uFFFD");
            copied = at + 6;
        }
        at += 6;
    }
    (copied > 0).then(|| {
        out.push_str(&line[copied..]);
        out
    })
}

/// A stdin user turn: `{"type":"user","message":{...},"parent_tool_use_id":null}`.
/// Steering = another such line mid-run (consumed at a step boundary).
pub(crate) fn user_message_line(text: &str) -> String {
    json!({
        "type": "user",
        "message": { "role": "user", "content": text },
        "parent_tool_use_id": null,
    })
    .to_string()
}

/// A steer line, always `priority: "next"`: the CLI lets the streaming text
/// or running tool finish and folds the steer in at its next step boundary,
/// or starts it as the next turn. `now` would cut the streaming answer off
/// mid-sentence and abort an in-flight MCP tool call.
#[cfg(test)]
pub(crate) fn steer_message_line(text: &str, id: &str) -> String {
    steer_message_line_with_images(text, id, &[])
}

pub(crate) fn steer_message_line_with_images(
    text: &str,
    id: &str,
    images: &[ImageBlock],
) -> String {
    let content = if images.is_empty() {
        Value::String(text.to_owned())
    } else {
        Value::Array(content_blocks(text, images))
    };
    serde_json::json!({"type":"user", "uuid":id, "priority": "next",
        "message":{"role":"user","content":content}, "parent_tool_use_id":null})
    .to_string()
}

pub(crate) struct ImageBlock {
    pub media_type: String,
    pub data: String,
}

pub(crate) fn prompt_line(text: &str, id: &str, images: &[ImageBlock]) -> String {
    let content = if images.is_empty() {
        Value::String(text.to_owned())
    } else {
        Value::Array(content_blocks(text, images))
    };
    json!({
        "type": "user",
        "uuid": id,
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
    })
    .to_string()
}

#[cfg(test)]
pub(crate) fn user_message_line_with_images(text: &str, images: &[ImageBlock]) -> String {
    if images.is_empty() {
        return user_message_line(text);
    }
    json!({
        "type": "user",
        "message": { "role": "user", "content": content_blocks(text, images) },
        "parent_tool_use_id": null,
    })
    .to_string()
}

fn content_blocks(text: &str, images: &[ImageBlock]) -> Vec<Value> {
    let mut blocks: Vec<Value> = images
        .iter()
        .map(|img| {
            json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": img.media_type,
                    "data": img.data,
                },
            })
        })
        .collect();
    blocks.push(json!({ "type": "text", "text": text }));
    blocks
}

pub(crate) const AFTER_TOOL_HOOK: &str = "zeron_post_tool";

pub(crate) fn initialize_request_line(request_id: &str, after_tool: bool) -> String {
    let mut request = json!({ "subtype": "initialize", "perTaskStopAffordance": true });
    if after_tool {
        request["hooks"] = json!({
            "PostToolUse": [{ "matcher": "*", "hookCallbackIds": [AFTER_TOOL_HOOK], "timeout": 30 }],
        });
    }
    json!({ "type": "control_request", "request_id": request_id, "request": request }).to_string()
}

pub(crate) fn set_model_request_line(request_id: &str, model: Option<&str>) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "set_model", "model": model },
    })
    .to_string()
}

pub(crate) fn apply_flag_settings_line(request_id: &str, settings: Value) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "apply_flag_settings", "settings": settings },
    })
    .to_string()
}

pub(crate) fn set_permission_mode_line(request_id: &str, mode: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "set_permission_mode", "mode": mode },
    })
    .to_string()
}

pub(crate) fn stop_turn_request_line(request_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "interrupt", "cancel_queued": true },
    })
    .to_string()
}

pub(crate) fn stop_task_request_line(request_id: &str, task_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "stop_task", "task_id": task_id },
    })
    .to_string()
}

/// The call's result comes back at once and its work runs on in the background.
pub(crate) fn background_call_request_line(request_id: &str, tool_use_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "background_tasks", "tool_use_id": tool_use_id },
    })
    .to_string()
}

pub(crate) fn control_response_line(request_id: &str, response: Value) -> String {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        },
    })
    .to_string()
}

pub(crate) fn control_error_line(request_id: &str, error: &str) -> String {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": request_id,
            "error": error,
        },
    })
    .to_string()
}

pub(crate) fn allow_response(updated_input: Value) -> Value {
    json!({ "behavior": "allow", "updatedInput": updated_input })
}

pub(crate) fn exit_plan_response(updated_input: Value, mode: &str) -> Value {
    json!({
        "behavior": "allow",
        "updatedInput": updated_input,
        "updatedPermissions": [{ "type": "setMode", "mode": mode, "destination": "session" }],
    })
}

pub(crate) fn deny_response(message: &str) -> Value {
    json!({ "behavior": "deny", "message": message })
}

pub(crate) fn interrupt_request_line(request_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "interrupt" },
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steer_never_interrupts_the_streaming_step() {
        let next: serde_json::Value =
            serde_json::from_str(&steer_message_line("hi", "u2")).unwrap();
        assert_eq!(next["priority"], "next");
        assert_eq!(next["uuid"], "u2");
    }

    #[test]
    fn parses_known_and_unknown_frames() {
        let init = r#"{"type":"system","subtype":"init","model":"m","tools":["Bash"],"cwd":"/x","session_id":"s1"}"#;
        match parse_frame(init).expect("parses") {
            Frame::System(f) => {
                assert_eq!(f.subtype, "init");
                assert_eq!(f.session_id, "s1");
            }
            other => panic!("unexpected frame: {other:?}"),
        }
        assert!(matches!(
            parse_frame(r#"{"type":"mystery_frame"}"#).expect("parses"),
            Frame::Other
        ));
        assert!(parse_frame("not json").is_err());
        assert!(matches!(
            parse_frame(r#"{"type":"prompt_suggestion","suggestion":"  add tests\n","uuid":"u","session_id":"s"}"#)
                .expect("parses"),
            Frame::PromptSuggestion(text) if text == "add tests"
        ));
    }

    #[test]
    fn lone_surrogate_escapes_are_repaired() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"a\ud83d b \ude00 \\ud83d 😀"}}}"#;
        assert!(serde_json::from_str::<Value>(line).is_err());
        match parse_frame(line).expect("repaired") {
            Frame::StreamEvent(f) => {
                assert_eq!(f.event.delta.text, "a\u{FFFD} b \u{FFFD} \\ud83d 😀");
            }
            other => panic!("unexpected frame: {other:?}"),
        }
        assert_eq!(repair_lone_surrogates(r#"{"a":"😀"}"#), None);
    }

    #[test]
    fn explicit_nulls_read_as_absent_fields() {
        let result = r#"{"type":"result","subtype":"success","usage":null,"modelUsage":null,"errors":null,"result":"ok","session_id":"s"}"#;
        match parse_frame(result).expect("parses") {
            Frame::Result(f) => {
                assert_eq!(f.result.as_deref(), Some("ok"));
                assert!(!f.unreadable);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
        let init = r#"{"type":"system","subtype":"init","model":null,"cwd":null,"tools":null,"session_id":"s1"}"#;
        match parse_frame(init).expect("parses") {
            Frame::System(f) => assert_eq!(f.session_id, "s1"),
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[test]
    fn an_unreadable_result_still_ends_the_turn() {
        for line in [
            r#"{"type":"result","subtype":"success","usage":{"input_tokens":"many"}}"#,
            r#"{"type":"result","subtype":"success","is_error":true,"result":"tor"#,
        ] {
            match parse_frame(line).expect("result frame") {
                Frame::Result(f) => {
                    assert!(f.unreadable);
                    assert_eq!(f.is_error, line.contains("is_error"));
                }
                other => panic!("unexpected frame: {other:?}"),
            }
        }
        assert!(parse_frame(r#"{"type":"assistant","message":"#).is_err());
        for line in [
            r#"{"type":"user","message":{"content":[{"type":"result","text":"tor"#,
            r#"{"type":"system","subtype":"init","session_id":5,"x":{"type":"result"}}"#,
            r#"{"type":"assistant","message":"say \"type\":\"result\" {","#,
        ] {
            assert!(parse_frame(line).is_err(), "{line}");
        }
        assert!(matches!(
            parse_frame(r#"{"subtype":"success","note":"{\"type\":1}","type":"result","res"#),
            Ok(Frame::Result(f)) if f.unreadable
        ));
    }

    #[test]
    fn an_unreadable_request_can_still_be_answered() {
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        for line in [
            format!(
                r#"{{"type":"control_request","request_id":"cr-1","request":{{"input":{deep}}}}}"#
            ),
            format!(
                r#"{{"request":{{"request_id":"no","input":{deep}}},"request_id":"cr-1","type":"control_request"}}"#
            ),
            r#"{"type":"control_request","request_id":"cr-1","request":{"subtype":7}}"#.to_owned(),
        ] {
            assert!(matches!(
                parse_frame(&line),
                Ok(Frame::ControlRequest(f)) if f.request_id == "cr-1" && f.request.subtype == "unreadable"
            ));
        }
        assert!(parse_frame(&format!(r#"{{"type":"control_request","request":{deep}}}"#)).is_err());
    }

    #[test]
    fn control_response_errors_are_read() {
        let line = r#"{"type":"control_response","response":{"subtype":"error","request_id":"zeron_model_1","error":"Unknown model"}}"#;
        match parse_frame(line).expect("parses") {
            Frame::ControlResponse(f) => {
                assert_eq!(f.response.request_id, "zeron_model_1");
                assert_eq!(f.response.error_message().as_deref(), Some("Unknown model"));
            }
            other => panic!("unexpected frame: {other:?}"),
        }
        let ok = r#"{"type":"control_response","response":{"subtype":"success","request_id":"x","response":{}}}"#;
        match parse_frame(ok).expect("parses") {
            Frame::ControlResponse(f) => assert_eq!(f.response.error_message(), None),
            other => panic!("unexpected frame: {other:?}"),
        }
        let reply: Value = serde_json::from_str(&control_error_line("r1", "nope")).unwrap();
        assert_eq!(reply["response"]["subtype"], "error");
        assert_eq!(reply["response"]["request_id"], "r1");
    }

    #[test]
    fn user_line_shape_matches_protocol() {
        let line = user_message_line("hi");
        let v: Value = serde_json::from_str(&line).expect("json");
        assert_eq!(v["type"], "user");
        assert_eq!(v["message"]["content"], "hi");
        assert!(v["parent_tool_use_id"].is_null());
    }

    #[test]
    fn user_line_with_images_is_blocks_then_text() {
        let line = user_message_line_with_images(
            "what is this?",
            &[ImageBlock {
                media_type: "image/png".into(),
                data: "QUJD".into(),
            }],
        );
        let v: Value = serde_json::from_str(&line).expect("json");
        assert_eq!(v["type"], "user");
        let content = v["message"]["content"].as_array().expect("array content");
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["type"], "base64");
        assert_eq!(content[0]["source"]["media_type"], "image/png");
        assert_eq!(content[0]["source"]["data"], "QUJD");
        assert_eq!(content[1]["type"], "text");
        assert_eq!(content[1]["text"], "what is this?");
        assert_eq!(
            user_message_line_with_images("hi", &[]),
            user_message_line("hi")
        );
    }

    #[test]
    fn result_frame_parses_queued_turn_count_and_system_parses_owned_by_subagent() {
        let queued = r#"{"type":"result","subtype":"success","is_error":false,"queued_turn_count":2}"#;
        match parse_frame(queued).expect("parses") {
            Frame::Result(r) => assert_eq!(r.queued_turn_count, Some(2)),
            other => panic!("unexpected frame: {other:?}"),
        }
        let empty = r#"{"type":"result","subtype":"success","is_error":false,"queued_turn_count":0}"#;
        match parse_frame(empty).expect("parses") {
            Frame::Result(r) => assert_eq!(r.queued_turn_count, Some(0)),
            other => panic!("unexpected frame: {other:?}"),
        }
        let omitted = r#"{"type":"result","subtype":"success","is_error":false}"#;
        match parse_frame(omitted).expect("parses") {
            Frame::Result(r) => assert_eq!(r.queued_turn_count, None),
            other => panic!("unexpected frame: {other:?}"),
        }
        let started = r#"{"type":"system","subtype":"task_started","task_id":"b1","owned_by_subagent":true}"#;
        match parse_frame(started).expect("parses") {
            Frame::System(s) => assert!(s.owned_by_subagent),
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}
