use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use zeron_proto::computer::presentation::{
    app_name, computer_action_label, zeron_browser_safe_label,
};
use zeron_proto::computer::{McpContent, McpToolResult, web_origin};
use zeron_proto::control::{ControlPlace, ControlState, StepOutcome};

use super::consent_target;
use crate::computer::backend::ComputerCaptureRequest;
use crate::computer::manager::{COMPUTER_USER_REVOKED, ComputerConsentTarget, ComputerManager};
use crate::computer::tools::native_browser;
use crate::computer::tools::results::tool_result_payload;
use crate::computer::tools::{ComputerStep, StepCall, StepPicture, ToolArgs, refusal_code};
use crate::control::{ControlSessions, PICTURE_MAX_SIDE, StepGuard, step_jpeg};

pub const BROWSER_USER_STOPPED: &str = "The user stopped the browser for the rest of this turn; nothing was sent. Do not call the browser or computer tools again this turn. Tell the user what you finished and what is left.";
const STOPPED_CODE: &str = "user_revoked";
const HELD_CODE: &str = "user_has_control";
/// What an app is called until one is known.
const SOME_APP: &str = "Mac";
const CANCELLED_CODE: &str = "cancelled";
const CANCELLED: &str = "The call was cancelled before it was sent; nothing was done.";

/// Calls that act on no app and show nothing: one `cua.getApp()` makes several. A batch is not a
/// step either, its entries are.
const NOT_STEPS: [&str; 7] = [
    "computer_get_cursor_position",
    "computer_get_screen_size",
    "computer_help",
    "computer_list_apps",
    "computer_list_windows",
    "computer_run",
    "computer_spaces",
];

/// What a label may be made of. Typed text, scripts and the words of a window stay out of a session.
const LABEL_FIELDS: [&str; 8] = [
    "allow_launch",
    "delta_x",
    "delta_y",
    "duration_ms",
    "hidden",
    "minimized",
    "replace",
    "windowed",
];

pub(super) struct Refusal {
    pub code: &'static str,
    pub message: String,
}

pub(super) fn stopped_text(tool: &str) -> &'static str {
    if tool == native_browser::NAME {
        BROWSER_USER_STOPPED
    } else {
        COMPUTER_USER_REVOKED
    }
}

/// The steps of one call: whose they are, and how long they may wait on the person.
pub(super) struct Steps {
    pub control: Arc<ControlSessions>,
    pub manager: Weak<ComputerManager>,
    pub chat: String,
    pub turn: Option<String>,
    pub signal: CancellationToken,
    pub wait: Duration,
}

pub(super) struct Step {
    steps: Arc<Steps>,
    guard: StepGuard,
    tool: String,
    args: Map<String, Value>,
    window: Option<String>,
    app: Mutex<String>,
    waited: bool,
}

impl Steps {
    /// Opens the step of a call, once the person lets it go on.
    pub async fn open(self: &Arc<Self>, call: StepCall<'_>) -> Result<Option<Step>, Refusal> {
        let waited = self.admit(call.tool, call.waits).await?;
        let tool = match call.args.get("tool").and_then(Value::as_str) {
            Some(inspected) if call.tool == "computer_inspect" => inspected,
            _ => call.tool,
        };
        let Some(turn) = self.turn.as_deref().filter(|_| !NOT_STEPS.contains(&tool)) else {
            return Ok(None);
        };
        let place = self.place(&call).await;
        // The turn may be over by now: a step would open its session again.
        if self.signal.is_cancelled() {
            return Err(Refusal {
                code: CANCELLED_CODE,
                message: CANCELLED.into(),
            });
        }
        let args = label_args(call.tool, call.args);
        let label = |done| computer_action_label(call.tool, Some(&args), Some(place.name()), done);
        let guard = (call.tool == "computer_scroll")
            .then(|| {
                self.control
                    .go_on(&self.chat, turn, &label(true), &label(false))
            })
            .flatten()
            .unwrap_or_else(|| {
                self.control
                    .begin(&self.chat, turn, place.clone(), &label(false))
            });
        Ok(Some(Step {
            steps: self.clone(),
            guard,
            tool: call.tool.to_owned(),
            window: call.window_id.map(str::to_owned).or_else(|| {
                let window = call.args.get("window_id").and_then(Value::as_str);
                window.map(str::to_owned)
            }),
            app: Mutex::new(place.name().to_owned()),
            args,
            waited,
        }))
    }

    /// True when it waited for the person to hand the tab or the app back.
    async fn admit(&self, tool: &str, waits: bool) -> Result<bool, Refusal> {
        let waited = if waits {
            tokio::select! {
                waited = self.control.wait_until_free(&self.chat) => waited,
                () = self.signal.cancelled() => {
                    return Err(Refusal { code: CANCELLED_CODE, message: CANCELLED.into() });
                }
                () = tokio::time::sleep(self.wait) => return Err(self.held()),
            }
        } else if self.control.taken(&self.chat) {
            return Err(self.held());
        } else {
            false
        };
        let state = self
            .turn
            .as_deref()
            .and_then(|turn| self.control.state(&self.chat, turn));
        if state == Some(ControlState::Stopped) {
            return Err(Refusal {
                code: STOPPED_CODE,
                message: stopped_text(tool).into(),
            });
        }
        Ok(waited)
    }

    /// The app says the person has the tab: waits until they hand it back. False when no session of
    /// this turn can say so.
    pub async fn wait_for_tab(&self) -> Result<bool, Refusal> {
        self.control.tab_taken(&self.chat);
        self.admit(native_browser::NAME, true).await
    }

    fn held(&self) -> Refusal {
        let place = self
            .control
            .current(&self.chat)
            .and_then(|now| now.place.clone());
        let what = match &place {
            Some(ControlPlace::App { name, .. }) => name.as_str(),
            _ => "the browser",
        };
        Refusal {
            code: HELD_CODE,
            message: format!(
                "The user has control of {what} and has not handed it back, so nothing was sent. Do not try again in this turn: tell the user what is done and what is left."
            ),
        }
    }

    async fn place(&self, call: &StepCall<'_>) -> ControlPlace {
        let now = self
            .control
            .current(&self.chat)
            .filter(|session| Some(&session.turn) == self.turn.as_ref())
            .and_then(|session| session.place.clone());
        if call.tool == native_browser::NAME {
            let asked = call.args.get("tab_id").and_then(Value::as_str);
            return match now {
                Some(ControlPlace::Browser { tab, origin }) if asked.is_none_or(|id| id == tab) => {
                    ControlPlace::Browser { tab, origin }
                }
                _ => ControlPlace::Browser {
                    tab: asked.unwrap_or_default().to_owned(),
                    origin: None,
                },
            };
        }
        let target = match call.window_id {
            Some(window) => ComputerConsentTarget::Window(window.to_owned()),
            None => consent_target(call.args),
        };
        if let Some(app) = self.app(&target).await {
            return app;
        }
        now.filter(|place| matches!(place, ControlPlace::App { .. }))
            .unwrap_or_else(|| ControlPlace::App {
                name: SOME_APP.into(),
                bundle_id: None,
            })
    }

    async fn app(&self, target: &ComputerConsentTarget) -> Option<ControlPlace> {
        let manager = self.manager.upgrade()?;
        // A name without a bundle id may be the window's title.
        if let (Some(app), _) = manager.foreground_app(target).await
            && app.bundle_id.is_some()
        {
            return Some(ControlPlace::App {
                name: app.name,
                bundle_id: app.bundle_id,
            });
        }
        let name = match target {
            ComputerConsentTarget::Window(window) => manager.window_app_name(window),
            ComputerConsentTarget::App(app) => app_name(Some(app)),
            _ => None,
        }?;
        Some(ControlPlace::App {
            name,
            bundle_id: None,
        })
    }

    fn keep_picture(self: Arc<Self>, seq: u32, ended_ms: i64, picture: StepPicture) {
        if matches!(picture, StepPicture::None) {
            return;
        }
        // The answer does not wait for it.
        tokio::spawn(async move {
            let Some(turn) = self.turn.as_deref() else {
                return;
            };
            let encoded = match picture {
                StepPicture::None => return,
                StepPicture::Image(encoded) => encoded,
                StepPicture::Window(window_id) => {
                    // Once the person has the app it would show what they do there.
                    let state = self.control.state(&self.chat, turn);
                    if matches!(
                        state,
                        None | Some(ControlState::Held | ControlState::Stopped)
                    ) {
                        return;
                    }
                    let Some(manager) = self.manager.upgrade() else {
                        return;
                    };
                    let request = ComputerCaptureRequest::Window {
                        window_id,
                        max_dimension: Some(PICTURE_MAX_SIDE),
                    };
                    match manager.capture_screenshot(request).await {
                        Ok(shot) => shot.bytes_base64,
                        Err(error) => {
                            tracing::debug!(chat = %self.chat, %error, "no picture of a step");
                            // A failed capture marks the computer unavailable until it is probed again.
                            manager.get_status().await;
                            return;
                        }
                    }
                }
            };
            let jpeg = tokio::task::spawn_blocking(move || step_jpeg(&encoded)).await;
            if let Ok(Some(jpeg)) = jpeg {
                self.control
                    .add_picture(&self.chat, turn, seq, ended_ms, &jpeg);
            }
        });
    }
}

impl Step {
    fn app(&self) -> String {
        self.app
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The end of a computer call, read from its answer.
    pub fn settle(self, result: &McpToolResult) {
        let payload = tool_result_payload(result).unwrap_or_default();
        let window = payload
            .get("windowId")
            .or_else(|| payload.get("window").and_then(|window| window.get("id")))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| self.window.clone());
        let named = || {
            let manager = self.steps.manager.upgrade()?;
            manager.window_app_name(window.as_deref()?)
        };
        if self.app() == SOME_APP
            && let Some(name) = named()
        {
            self.set_place(ControlPlace::App {
                name,
                bundle_id: None,
            });
        }
        let image = result.content.iter().find_map(|part| match part {
            McpContent::Image { data, .. } => Some(data.clone()),
            McpContent::Text { .. } => None,
        });
        let picture = image
            .map(StepPicture::Image)
            .or(window.map(StepPicture::Window))
            .unwrap_or(StepPicture::None);
        Box::new(self).finish(outcome(result, &payload), picture);
    }
}

impl ComputerStep for Step {
    fn waited(&self) -> bool {
        self.waited
    }

    fn set_place(&self, place: ControlPlace) {
        *self.app.lock().unwrap_or_else(PoisonError::into_inner) = place.name().to_owned();
        self.guard.set_place(place);
    }

    fn finish(self: Box<Self>, outcome: StepOutcome, picture: StepPicture) {
        let app = self.app();
        // "Clicked" would be untrue of a click that did not happen.
        let done = outcome == StepOutcome::Ok;
        let label = computer_action_label(&self.tool, Some(&self.args), Some(&app), done);
        let seq = self.guard.seq();
        let ended_ms = self.guard.finish(outcome, &label, None);
        if outcome != StepOutcome::Refused {
            self.steps.keep_picture(seq, ended_ms, picture);
        }
    }
}

fn outcome(result: &McpToolResult, payload: &Map<String, Value>) -> StepOutcome {
    let code = payload
        .get("error")
        .and_then(|error| error.as_str().or_else(|| error["code"].as_str()));
    let status = result
        .structured_content
        .as_ref()
        .and_then(|structured| structured["status"].as_str());
    if code.is_some_and(refusal_code) || status == Some("refused") {
        StepOutcome::Refused
    } else if result.is_error {
        StepOutcome::Failed
    } else {
        StepOutcome::Ok
    }
}

fn label_args(tool: &str, args: &ToolArgs) -> Map<String, Value> {
    let mut shown = Map::new();
    for field in LABEL_FIELDS {
        if let Some(value) = args.get(field) {
            shown.insert(field.into(), value.clone());
        }
    }
    if let Some(origin) = args.get("url").and_then(Value::as_str).and_then(web_origin) {
        shown.insert("url".into(), json!(origin));
    }
    if tool == native_browser::NAME {
        if let Some(label) = zeron_browser_safe_label(args) {
            shown.insert("label".into(), json!(label));
        }
    } else if let Some(inner) = args.get("arguments").and_then(Value::as_object) {
        shown.insert("arguments".into(), Value::Object(label_args("", inner)));
        shown.extend(args.get("tool").map(|tool| ("tool".into(), tool.clone())));
    }
    if tool == native_browser::NAME || tool.starts_with("computer_browser_") {
        shown.extend(
            args.get("action")
                .map(|action| ("action".into(), action.clone())),
        );
    }
    if let Some(app) = args
        .get("app")
        .and_then(Value::as_str)
        .and_then(|app| app_name(Some(app)))
        && tool == "computer_launch_app"
    {
        shown.insert("app".into(), json!(app));
    }
    shown
}
