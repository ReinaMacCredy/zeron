//! The demo Mac's browser and app runs: a site it asks for first, the run itself, a page that wants a
//! sign-in, and an app at work.

use std::sync::Arc;

use serde_json::{Value, json};
use zeron_doc::{MessagePart, MessageRole, SessionMessageEntry};
use zeron_proto::computer::cards::site_always_label;
use zeron_proto::computer::presentation::{computer_action_label, computer_call};
use zeron_proto::computer::{ComputerConsentApp, ComputerConsentScope};
use zeron_proto::control::{
    ControlPicture, ControlPlace, ControlSession, ControlState, ControlStep, StepOutcome,
};
use zeron_proto::{SignIn, SignInField, ToolCall, UserInputKind, UserInputQuestion};

use super::transcripts::{self, Step};
use super::{COMPUTER_CHAT, DemoHost, png};
use crate::session::SessionCore;
use crate::{lock, now_ms};

pub(super) const CHAT: &str = "chat-browser";
const SHOP: &str = "https://shop.example";
const ASK: &str = "browser-consent-demo";

fn browse(action: &str, args: Value) -> ToolCall {
    let mut input = json!({ "action": action });
    for (key, value) in args.as_object().into_iter().flatten() {
        input[key] = value.clone();
    }
    ToolCall::Mcp {
        server: "zeron".into(),
        tool: "browser".into(),
        input: Some(input),
    }
}

fn step(action: &str, args: Value) -> Step {
    Step::Tool {
        call: browse(action, args),
        output: None,
        is_error: false,
        run_ms: 1400,
    }
}

/// The run once the site is allowed.
pub(super) fn run() -> Vec<Step> {
    vec![
        step("open", json!({ "url": SHOP })),
        step("state", json!({})),
        step("click", json!({ "label": "Ceramic mug" })),
        step("click", json!({ "label": "One more" })),
        step("click", json!({ "label": "Add to cart" })),
        step("open", json!({ "url": format!("{SHOP}/cart") })),
        Step::Text("Three mugs are in the cart, $54.00 in total. I stopped before payment.".into()),
    ]
}

/// A page that wants a sign-in (prompts containing "?signin").
pub(super) fn sign_in() -> Vec<Step> {
    vec![
        Step::Text("I'll check the last order.".into()),
        step("open", json!({ "url": format!("{SHOP}/orders") })),
        step("state", json!({})),
        Step::Question(vec![question(
            "signIn",
            "Sign in to shop.example",
            "Zeron fills in that page itself. The agent never sees what you type.",
            Vec::new(),
            UserInputKind::Secret {
                placeholder: None,
                sign_in: Some(SignIn {
                    origin: SHOP.into(),
                    fields: vec![SignInField::Account, SignInField::Password],
                    account: None,
                    posts_to: None,
                    digits: None,
                }),
            },
        )]),
    ]
}

fn question(
    id: &str,
    header: &str,
    text: &str,
    options: Vec<String>,
    kind: UserInputKind,
) -> UserInputQuestion {
    UserInputQuestion {
        note: None,
        approval: false,
        id: id.into(),
        header: header.into(),
        question: text.into(),
        options,
        multi_select: false,
        kind: Some(kind),
        prefill: None,
        multiline: false,
        action: None,
        details: Vec::new(),
        allow_note: false,
        quick: false,
    }
}

fn part(id: &str, call: ToolCall) -> MessagePart {
    transcripts::tool(id, call, false, None)
}

pub(super) fn transcript(host: &str, now: i64) -> Vec<SessionMessageEntry> {
    let mut opening = part("k0", browse("open", json!({ "url": SHOP })));
    if let MessagePart::Tool { resolved, .. } = &mut opening {
        *resolved = false;
    }
    vec![
        transcripts::user(
            "m1",
            now - 400_000,
            "What does a ceramic mug cost at shop.example?",
        ),
        transcripts::assistant(
            "m2",
            host,
            now - 380_000,
            vec![
                part("b0", browse("open", json!({ "url": SHOP }))),
                part("b1", browse("state", json!({}))),
                part("b2", browse("click", json!({ "label": "Ceramic mug" }))),
                transcripts::text("t0", "A ceramic mug is $18.00."),
            ],
        ),
        transcripts::user(
            "m3",
            now - 20_000,
            "Order 3 ceramic mugs. Stop before paying.",
        ),
        transcripts::assistant(
            "m4",
            host,
            now - 10_000,
            vec![
                transcripts::text("t0", "I'll open the shop and fill the cart."),
                opening,
                MessagePart::Input {
                    id: ASK.into(),
                    request_id: ASK.into(),
                    questions: vec![question(
                        "consent",
                        "Browser",
                        "It acts as you there, with your sign-in. Passwords and card numbers still wait for you.",
                        vec!["Allow".into(), site_always_label(SHOP), "Deny".into()],
                        UserInputKind::Consent {
                            scope: ComputerConsentScope::Call,
                            app: Some(ComputerConsentApp {
                                name: "shop.example".into(),
                                bundle_id: None,
                                pid: None,
                            }),
                            tool: Some("browser".into()),
                            params: Some(json!({ "kind": "origin", "origin": SHOP }).to_string()),
                        },
                    )],
                    resolved: false,
                    answers: None,
                    asked_at_ms: None,
                    answered_at_ms: None,
                },
            ],
        ),
    ]
}

fn place(call: &ToolCall, before: Option<&ControlPlace>) -> ControlPlace {
    let args = computer_call(call).and_then(|call| call.args);
    let word = |key: &str| args.and_then(|args| args.get(key)).and_then(Value::as_str);
    if let Some(app) = word("app").or_else(|| word("name")) {
        return ControlPlace::App {
            name: app.into(),
            bundle_id: None,
        };
    }
    let origin = word("url").map(|url| url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/"));
    match (origin, before) {
        (None, Some(before)) => before.clone(),
        (origin, _) => ControlPlace::Browser {
            tab: "t1".into(),
            origin,
        },
    }
}

fn label(call: &ToolCall, place: &ControlPlace, done: bool) -> String {
    let Some(call) = computer_call(call) else {
        return String::new();
    };
    let app = matches!(place, ControlPlace::App { .. }).then(|| place.name());
    computer_action_label(call.tool, call.args, app, done)
}

fn recorded(
    chat: &str,
    turn: &str,
    state: ControlState,
    calls: &[ToolCall],
    finished: usize,
) -> ControlSession {
    let start = now_ms() - 30_000;
    let mut session = ControlSession {
        chat_id: chat.into(),
        turn: turn.into(),
        version: 1,
        state,
        place: None,
        asks: None,
        steps: Vec::new(),
        dropped: 0,
    };
    for (i, call) in calls.iter().enumerate() {
        let at = place(call, session.place.as_ref());
        let done = i < finished;
        session.steps.push(ControlStep {
            seq: i as u32,
            label: label(call, &at, done),
            at: at.name().to_owned(),
            outcome: if done {
                StepOutcome::Ok
            } else {
                StepOutcome::Running
            },
            started_ms: start + i as i64 * 3_000,
            ended_ms: done.then_some(start + i as i64 * 3_000 + 2_400),
            picture: done,
        });
        session.place = Some(at);
    }
    session
}

fn app_calls() -> Vec<ToolCall> {
    let call = |tool: &str| ToolCall::Mcp {
        server: "zeron".into(),
        tool: tool.into(),
        input: Some(json!({ "app": "Calculator" })),
    };
    [
        "computer_get_state",
        "computer_click",
        "computer_click",
        "computer_press_key",
        "computer_click",
    ]
    .map(call)
    .to_vec()
}

fn seeded(chat: &str) -> Vec<ControlSession> {
    let open = browse("open", json!({ "url": SHOP }));
    match chat {
        CHAT => {
            let read = [
                open.clone(),
                browse("state", json!({})),
                browse("click", json!({ "label": "Ceramic mug" })),
            ];
            let mut asking = recorded(chat, "m3", ControlState::Asking, &[open], 0);
            asking.asks = Some(ASK.into());
            vec![recorded(chat, "m1", ControlState::Done, &read, 3), asking]
        }
        COMPUTER_CHAT => vec![recorded(chat, "m1", ControlState::Running, &app_calls(), 4)],
        _ => Vec::new(),
    }
}

impl DemoHost {
    fn change_control<T>(
        &self,
        core: &Arc<SessionCore>,
        change: impl FnOnce(&mut Vec<ControlSession>) -> Option<T>,
    ) -> Option<T> {
        let (out, live) = {
            let mut all = lock(&self.control);
            let sessions = all.entry(core.chat_id.clone()).or_insert_with(|| {
                if self.options.computer_still {
                    seeded(&core.chat_id)
                } else {
                    Vec::new()
                }
            });
            let out = change(sessions);
            if out.is_some()
                && let Some(live) = sessions.last_mut()
            {
                live.version += 1;
            }
            (out, sessions.last().cloned())
        };
        if core.view_attached() {
            core.set_control(live);
        }
        out
    }

    pub(crate) fn watch_control(&self, core: &Arc<SessionCore>) {
        self.change_control(core, |_| None::<()>);
    }

    pub(super) fn control_begins(&self, core: &Arc<SessionCore>, call: &ToolCall) {
        if computer_call(call).is_none() {
            return;
        }
        let snapshot = core.snapshot();
        let Some(turn) = snapshot
            .transcript()
            .iter()
            .rev()
            .find(|entry| entry.role() == MessageRole::User)
        else {
            return;
        };
        let turn = turn.id.clone();
        self.change_control(core, |sessions| {
            if sessions.last().is_none_or(|session| session.turn != turn) {
                sessions.push(recorded(
                    &core.chat_id,
                    &turn,
                    ControlState::Running,
                    &[],
                    0,
                ));
            }
            let session = sessions.last_mut()?;
            let at = place(call, session.place.as_ref());
            session.steps.push(ControlStep {
                seq: session.steps.len() as u32,
                label: label(call, &at, false),
                at: at.name().to_owned(),
                outcome: StepOutcome::Running,
                started_ms: now_ms(),
                ended_ms: None,
                picture: false,
            });
            if !session.state.over() {
                session.state = ControlState::Running;
            }
            session.place = Some(at);
            Some(())
        });
    }

    pub(super) fn control_finishes(&self, core: &Arc<SessionCore>, call: &ToolCall) {
        self.change_control(core, |sessions| {
            computer_call(call)?;
            let session = sessions.last_mut()?;
            let done = label(call, session.place.as_ref()?, true);
            let step = session.steps.last_mut()?;
            step.outcome = StepOutcome::Ok;
            step.ended_ms = Some(now_ms());
            step.label = done;
            step.picture = true;
            Some(())
        });
    }

    pub(super) fn control_asks(&self, core: &Arc<SessionCore>, request: &str) {
        self.change_control(core, |sessions| {
            let session = sessions
                .last_mut()
                .filter(|session| !session.state.over())?;
            session.state = ControlState::Asking;
            session.asks = Some(request.to_owned());
            Some(())
        });
    }

    /// The first step waited on the question; the answer lets it go on or ends it.
    pub(super) fn control_answered(&self, core: &Arc<SessionCore>, request: &str) {
        self.change_control(core, |sessions| {
            let session = sessions
                .last_mut()
                .filter(|session| session.asks.as_deref() == Some(request))?;
            session.asks = None;
            session.state = ControlState::Running;
            session
                .steps
                .retain(|step| step.outcome != StepOutcome::Running);
            Some(())
        });
    }

    pub(super) fn control_ends(&self, core: &Arc<SessionCore>, state: ControlState) -> bool {
        self.change_control(core, |sessions| {
            let session = sessions
                .last_mut()
                .filter(|session| !session.state.over())?;
            session.state = state;
            session.asks = None;
            for step in &mut session.steps {
                if step.outcome == StepOutcome::Running {
                    step.outcome = StepOutcome::Failed;
                    step.ended_ms = Some(now_ms());
                }
            }
            Some(())
        })
        .is_some()
    }

    pub(super) fn control_session(&self, params: &Value) -> Value {
        let (chat, turn) = (params["chatId"].as_str(), params["turn"].as_str());
        let all = lock(&self.control);
        let session = chat.and_then(|chat| all.get(chat)).and_then(|sessions| {
            sessions
                .iter()
                .find(|session| Some(session.turn.as_str()) == turn)
        });
        json!({ "session": session })
    }

    pub(super) fn control_picture(&self, params: &Value) -> Value {
        let app = params["chatId"] == COMPUTER_CHAT;
        let seq = params["seq"].as_u64().unwrap_or(0) as usize;
        let bytes = if app { calculator(seq) } else { shop(seq) };
        json!({ "picture": ControlPicture {
            mime: "image/png".into(),
            data: crate::live::b64::encode(&bytes),
        } })
    }
}

type Rect = (u32, u32, u32, u32, u32);

fn shop(seq: usize) -> Vec<u8> {
    let mut boxes: Vec<Rect> = vec![
        (0, 0, 480, 44, 0xffffff),
        (20, 16, 52, 12, 0x222226),
        (400, 12, 60, 20, 0xe6e4dc),
    ];
    match seq {
        0 | 1 => {
            for (i, color) in [0xe6d9c4, 0xcbd6cd, 0xd8d1e6, 0xe4d2d0, 0xd4dbe4, 0xe2e0cd]
                .into_iter()
                .enumerate()
            {
                let (x, y) = (20 + (i as u32 % 3) * 150, 62 + (i as u32 / 3) * 150);
                boxes.extend([
                    (x, y, 140, 100, color),
                    (x, y + 108, 80, 8, 0x222226),
                    (x, y + 122, 40, 8, 0x8b897f),
                ]);
            }
        }
        2..=4 => {
            boxes.extend([
                (20, 66, 190, 210, 0xd8d1e6),
                (232, 72, 150, 14, 0x222226),
                (232, 96, 96, 9, 0x8b897f),
            ]);
            for i in 0..(seq as u32 - 1) {
                boxes.push((232 + i * 22, 122, 16, 16, 0xd9d7ce));
            }
            boxes.push((
                232,
                160,
                170,
                38,
                if seq == 4 { 0x3a7d54 } else { 0x222226 },
            ));
        }
        _ => boxes.extend([
            (20, 64, 90, 14, 0x222226),
            (20, 94, 52, 52, 0xd8d1e6),
            (86, 104, 110, 10, 0x222226),
            (410, 114, 50, 10, 0x222226),
            (20, 166, 440, 1, 0xe6e4dc),
            (400, 184, 60, 14, 0x222226),
            (20, 220, 440, 38, 0xe8e6de),
        ]),
    }
    png::boxes(480, 300, 0xfaf9f5, &boxes)
}

fn calculator(seq: usize) -> Vec<u8> {
    let mut boxes: Vec<Rect> = vec![
        (0, 0, 240, 28, 0x3a3a3d),
        (10, 10, 9, 9, 0xff5f57),
        (25, 10, 9, 9, 0xfebc2e),
        (40, 10, 9, 9, 0x28c840),
    ];
    for i in 0..seq as u32 {
        boxes.push((208 - i * 22, 52, 14, 26, 0xffffff));
    }
    for row in 0..5u32 {
        for col in 0..4u32 {
            let color = if col == 3 {
                0xff9f0a
            } else if row == 0 {
                0x5c5c5f
            } else {
                0x7c7c80
            };
            boxes.push((10 + col * 57, 100 + row * 48, 50, 41, color));
        }
    }
    png::boxes(240, 346, 0x2b2b2e, &boxes)
}
