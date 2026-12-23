use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::driver::{CuaComputerTask, CuaReply};
use crate::control::HoldControlParams;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerHostMethod {
    Call,
    Probe,
    Setup,
    Stop,
    EndTask,
    Shield,
    EndBrowserThread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComputerDeliveryMode {
    Background,
    Foreground,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerHostCall {
    pub correlation_id: String,
    pub method: ComputerHostMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub args: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<CuaComputerTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_mode: Option<ComputerDeliveryMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_observation: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchComputerHostRequestsParams {
    pub bundle_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerHostRequest {
    pub host_token: String,
    #[serde(flatten)]
    pub call: ComputerHostCall,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ComputerHostStreamItem {
    #[serde(rename_all = "camelCase")]
    Registered {
        host_token: String,
    },
    #[serde(rename_all = "camelCase")]
    Refused {
        retry_after_ms: u64,
    },
    Request(ComputerHostRequest),
    #[serde(rename_all = "camelCase")]
    Cancel {
        host_token: String,
        correlation_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStillFrame {
    pub sequence: u64,
    pub timestamp_ms: f64,
    pub keyframe: bool,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RespondComputerHostRequestParams {
    pub host_token: String,
    pub correlation_id: String,
    pub result: CuaReply,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum McpRequestId {
    Number(i64),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerActionParams {
    pub chat_id: String,
    pub run_secret: String,
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
    pub request_id: McpRequestId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelComputerActionParams {
    pub chat_id: String,
    pub run_secret: String,
    pub request_id: McpRequestId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetComputerCatalogParams {
    pub chat_id: String,
    pub run_secret: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum McpContent {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolResult {
    pub content: Vec<McpContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_error: bool,
}

impl McpToolResult {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![McpContent::Text { text: text.into() }],
            ..Self::default()
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            is_error: true,
            ..Self::text(text)
        }
    }

    pub fn first_text(&self) -> Option<&str> {
        self.content.iter().find_map(|part| match part {
            McpContent::Text { text } => Some(text.as_str()),
            McpContent::Image { .. } => None,
        })
    }

    pub fn has_image(&self) -> bool {
        self.content
            .iter()
            .any(|part| matches!(part, McpContent::Image { .. }))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputerCatalog {
    pub tools: Vec<McpToolDefinition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetComputerStillFrameParams {
    pub chat_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerRevokeDesktopParams {
    pub chat_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<super::ComputerConsentApp>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComputerPreviewSize {
    #[default]
    Compact,
    Large,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComputerPreviewPlacement {
    Card,
    #[default]
    Rail,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentCursorColorMode {
    #[default]
    Stock,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComputerSettings {
    pub computer_control_enabled: bool,
    pub browser_developer_access: bool,
    pub auto_open_computer_pane: bool,
    pub computer_preview_size: ComputerPreviewSize,
    pub computer_preview_placement: ComputerPreviewPlacement,
    pub agent_cursor_color_mode: AgentCursorColorMode,
    pub agent_cursor_fill_color: String,
    pub agent_cursor_rim_color: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub always_allowed_apps: Vec<ComputerAllowedApp>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub approved_once: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerAllowedApp {
    pub bundle_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Default for ComputerSettings {
    fn default() -> Self {
        Self {
            computer_control_enabled: false,
            browser_developer_access: false,
            auto_open_computer_pane: true,
            computer_preview_size: ComputerPreviewSize::Compact,
            computer_preview_placement: ComputerPreviewPlacement::Rail,
            agent_cursor_color_mode: AgentCursorColorMode::Stock,
            agent_cursor_fill_color: String::new(),
            agent_cursor_rim_color: String::new(),
            always_allowed_apps: Vec::new(),
            approved_once: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerHostStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_native_revision: Option<u64>,
    pub status: super::contract::ComputerStatusResult,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCursorColors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rim: Option<String>,
}

pub fn normalize_cursor_hex_color(value: &str) -> String {
    let candidate = value.trim().to_ascii_lowercase();
    let valid = candidate.len() == 7
        && candidate.starts_with('#')
        && candidate[1..]
            .chars()
            .all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    if valid { candidate } else { String::new() }
}

impl ComputerSettings {
    pub fn agent_cursor_colors(&self) -> Option<AgentCursorColors> {
        if self.agent_cursor_color_mode != AgentCursorColorMode::Custom {
            return None;
        }
        let channel =
            |value: &str| Some(normalize_cursor_hex_color(value)).filter(|c| !c.is_empty());
        let colors = AgentCursorColors {
            fill: channel(&self.agent_cursor_fill_color),
            rim: channel(&self.agent_cursor_rim_color),
        };
        (colors != AgentCursorColors::default()).then_some(colors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_request_flattens_the_call_beside_the_token() {
        let wire = json!({
            "hostToken": "tok",
            "correlationId": "c1",
            "method": "call",
            "name": "click",
            "args": { "pid": 7, "window_id": 9 },
            "task": { "threadId": "chat-1", "turnId": "turn-1" },
            "deliveryMode": "background",
            "modelObservation": false,
        });
        let request: ComputerHostRequest = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(request.call.method, ComputerHostMethod::Call);
        assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        let stop =
            json!({ "hostToken": "tok", "correlationId": "c2", "method": "end_browser_thread" });
        let request: ComputerHostRequest = serde_json::from_value(stop.clone()).unwrap();
        assert_eq!(request.call.method, ComputerHostMethod::EndBrowserThread);
        assert_eq!(serde_json::to_value(&request).unwrap(), stop);
    }

    #[test]
    fn host_stream_items_are_tagged_by_kind() {
        let cases = [
            json!({ "kind": "registered", "hostToken": "tok" }),
            json!({ "kind": "refused", "retryAfterMs": 2000 }),
            json!({
                "kind": "request",
                "hostToken": "tok",
                "correlationId": "c1",
                "method": "call",
                "name": "click",
                "args": { "pid": 7 },
            }),
            json!({ "kind": "cancel", "hostToken": "tok", "correlationId": "c1" }),
        ];
        for wire in cases {
            let item: ComputerHostStreamItem = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(serde_json::to_value(&item).unwrap(), wire);
        }
        let request: ComputerHostStreamItem = serde_json::from_value(json!({
            "kind": "request",
            "hostToken": "tok",
            "correlationId": "c2",
            "method": "probe",
        }))
        .unwrap();
        let ComputerHostStreamItem::Request(request) = request else {
            panic!("expected a request item");
        };
        assert_eq!(request.host_token, "tok");
        assert_eq!(request.call.method, ComputerHostMethod::Probe);
    }

    #[test]
    fn host_reply_carries_a_full_cua_reply() {
        let wire = json!({
            "hostToken": "tok",
            "correlationId": "c1",
            "result": { "ok": false, "error": "host_lost", "effect": "not-dispatched" },
        });
        let reply: RespondComputerHostRequestParams = serde_json::from_value(wire.clone()).unwrap();
        assert!(!reply.result.ok);
        assert_eq!(serde_json::to_value(reply).unwrap(), wire);
    }

    #[test]
    fn mcp_request_ids_keep_their_json_rpc_type() {
        for id in [json!(7), json!("req-7")] {
            let params = json!({ "chatId": "c", "runSecret": "s", "requestId": id });
            let cancel: CancelComputerActionParams =
                serde_json::from_value(params.clone()).unwrap();
            assert_eq!(serde_json::to_value(cancel).unwrap(), params);
        }
        assert_ne!(McpRequestId::Number(7), McpRequestId::String("7".into()));
    }

    #[test]
    fn settings_default_like_synara_and_fill_missing_fields() {
        let settings: ComputerSettings =
            serde_json::from_value(json!({ "computerControlEnabled": true })).unwrap();
        assert_eq!(
            settings,
            ComputerSettings {
                computer_control_enabled: true,
                ..ComputerSettings::default()
            }
        );
        assert_eq!(
            serde_json::to_value(ComputerSettings::default()).unwrap(),
            json!({
                "computerControlEnabled": false,
                "browserDeveloperAccess": false,
                "autoOpenComputerPane": true,
                "computerPreviewSize": "compact",
                "computerPreviewPlacement": "rail",
                "agentCursorColorMode": "stock",
                "agentCursorFillColor": "",
                "agentCursorRimColor": "",
            })
        );
    }

    #[test]
    fn settings_without_placement_read_as_rail() {
        let old: ComputerSettings = serde_json::from_value(
            json!({ "computerControlEnabled": true, "computerPreviewSize": "large" }),
        )
        .unwrap();
        assert_eq!(
            old.computer_preview_placement,
            ComputerPreviewPlacement::Rail
        );
        let card: ComputerSettings =
            serde_json::from_value(json!({ "computerPreviewPlacement": "card" })).unwrap();
        assert_eq!(
            card.computer_preview_placement,
            ComputerPreviewPlacement::Card
        );
        assert_eq!(
            serde_json::to_value(&card).unwrap()["computerPreviewPlacement"],
            "card"
        );
    }

    #[test]
    fn always_allowed_apps_round_trip_and_old_files_load_without_them() {
        let old: ComputerSettings =
            serde_json::from_value(json!({ "computerControlEnabled": true })).unwrap();
        assert!(old.always_allowed_apps.is_empty());
        assert!(!old.browser_developer_access);
        let wire = json!({
            "browserDeveloperAccess": true,
            "computerControlEnabled": true,
            "autoOpenComputerPane": true,
            "computerPreviewSize": "compact",
            "computerPreviewPlacement": "rail",
            "agentCursorColorMode": "stock",
            "agentCursorFillColor": "",
            "agentCursorRimColor": "",
            "alwaysAllowedApps": [
                { "bundleId": "com.apple.Safari", "name": "Safari" },
                { "bundleId": "sh.paseo.desktop" },
            ],
        });
        let settings: ComputerSettings = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            settings.always_allowed_apps,
            vec![
                ComputerAllowedApp {
                    bundle_id: "com.apple.Safari".into(),
                    name: Some("Safari".into()),
                },
                ComputerAllowedApp {
                    bundle_id: "sh.paseo.desktop".into(),
                    name: None,
                },
            ]
        );
        assert_eq!(serde_json::to_value(&settings).unwrap(), wire);
    }

    #[test]
    fn cursor_colors_resolve_only_in_custom_mode_with_valid_channels() {
        let custom = ComputerSettings {
            agent_cursor_color_mode: AgentCursorColorMode::Custom,
            agent_cursor_fill_color: " #A1B2C3 ".into(),
            agent_cursor_rim_color: "red".into(),
            ..ComputerSettings::default()
        };
        assert_eq!(
            custom.agent_cursor_colors(),
            Some(AgentCursorColors {
                fill: Some("#a1b2c3".into()),
                rim: None,
            })
        );
        let stock = ComputerSettings {
            agent_cursor_color_mode: AgentCursorColorMode::Stock,
            ..custom.clone()
        };
        assert_eq!(stock.agent_cursor_colors(), None);
        let unusable = ComputerSettings {
            agent_cursor_fill_color: "#12345".into(),
            ..custom
        };
        assert_eq!(unusable.agent_cursor_colors(), None);
    }

    #[test]
    fn tool_results_carry_mcp_content_blocks() {
        let result = McpToolResult {
            content: vec![
                McpContent::Text {
                    text: "{\"ok\":true}".into(),
                },
                McpContent::Image {
                    data: "iVBOR".into(),
                    mime_type: "image/png".into(),
                },
            ],
            structured_content: None,
            is_error: true,
        };
        let wire = json!({
            "content": [
                { "type": "text", "text": "{\"ok\":true}" },
                { "type": "image", "data": "iVBOR", "mimeType": "image/png" },
            ],
            "isError": true,
        });
        assert_eq!(serde_json::to_value(&result).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<McpToolResult>(wire).unwrap(),
            result
        );
        let plain = McpToolResult {
            structured_content: Some(json!({ "ok": true })),
            ..McpToolResult::text("{\"ok\":true}")
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({
                "content": [{ "type": "text", "text": "{\"ok\":true}" }],
                "structuredContent": { "ok": true },
            })
        );
        let definition = McpToolDefinition {
            name: "computer_click".into(),
            description: "Click".into(),
            input_schema: json!({ "type": "object" }),
            annotations: Some(json!({ "title": "Click" })),
        };
        assert_eq!(
            serde_json::to_value(ComputerCatalog {
                tools: vec![definition]
            })
            .unwrap(),
            json!({ "tools": [{
                "name": "computer_click",
                "description": "Click",
                "inputSchema": { "type": "object" },
                "annotations": { "title": "Click" },
            }] })
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZeronBrowserHostKind {
    Call,
    Revoke,
    Release,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZeronBrowserHostRequest {
    pub id: String,
    pub kind: ZeronBrowserHostKind,
    pub chat_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub args: Value,
    #[serde(default)]
    pub grant: ZeronBrowserGrant,
    /// Epoch milliseconds after which the engine has given the call up: the app must not start it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after_ms: Option<i64>,
}

/// One item of `WatchZeronBrowserHost`.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum ZeronBrowserHostItem {
    Request(Box<ZeronBrowserHostRequest>),
    /// The person took the chat's tabs somewhere else in the app, or handed them back.
    Hold(HoldControlParams),
}

/// The app's refusal of a call on a tab the person has.
pub const ZERON_BROWSER_TAKEN: &str =
    "The user took over this tab. Only the user can resume agent control.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZeronBrowserGrant {
    #[serde(default)]
    pub origins: Vec<String>,
    #[serde(default)]
    pub sign_in: Vec<String>,
    #[serde(default)]
    pub developer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<ZeronBrowserUpload>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZeronBrowserUpload {
    pub origin: String,
    pub files: Vec<ZeronBrowserFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZeronBrowserFile {
    pub name: String,
    pub data: String,
}

impl ZeronBrowserGrant {
    pub fn allows(&self, origin: &str) -> bool {
        loopback_origin(origin) || self.origins.iter().any(|allowed| allowed == origin)
    }
}

pub fn web_origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

pub fn loopback_origin(origin: &str) -> bool {
    let Some((_, authority)) = origin.split_once("://") else {
        return false;
    };
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.strip_prefix("127.").is_some_and(|rest| {
            rest.split('.').count() == 3 && rest.split('.').all(|p| p.parse::<u8>().is_ok())
        })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RespondZeronBrowserParams {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<super::driver::CuaToolResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The page once the call was done: a base64 JPEG, long side at most 1000 px, masked as the
    /// agent's own screenshots are. None from a page that refuses screenshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}
