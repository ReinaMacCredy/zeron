//! What each chat's agent does in the browser or in the Mac's apps, as the engine records it
//! (zeron_proto::control), for the cards on screen (ui/ds/control_card).
//!
//!   control.follow({ chat, turns, place })  (invoke) a card came up: its chat watched until
//!                                     `control.unfollow(chat)` was said as often, and its
//!                                     turn's record read. Shared `control_sessions`[chat] =
//!                                     { heard, live = the running turn, away = on another
//!                                     device, outdated = an engine without any,
//!                                     turns = { [turn] = its ControlSession, or false } }
//!   control.picture({ chat, turn, seq, ended })  (invoke) a step's picture, decoded off the window's
//!                                     thread and shown as `host:control/<chat>/<turn>/<seq>/<ended>`:
//!                                     a scroll that goes on is one step with a new picture at each
//!                                     end. Shared `control_pictures`[that name] = { w, h }, or
//!                                     { failed = true }. The last few asked for are kept.
//!   control.stop(chat), control.hold({ chat, held })
//!
//! `ZERON_ZGX_MOCK=1` (a mock Dev): no engine is asked. The first turn followed in a chat plays a run
//! (`Mock`): it waits on a question, takes its steps, can be held and stopped, and ends.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value as Json, json};
use zeron_proto::control::{ControlPlace, ControlSession, ControlState, ControlStep, StepOutcome};
use zgx::image::ImageData;
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::auth::text;
use crate::device::said;
use crate::engine;
use crate::plugins::json_value;

/// A picture is up to 1000 px a side, 4 MB decoded.
const PICTURES_KEPT: usize = 12;
const CHATS_KEPT: usize = 16;
/// A watch on another device ends when that device goes; it is asked again while a card is up.
const WATCH_AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Chat {
    cards: usize,
    watch: Option<engine::rpc::Watch>,
    heard: bool,
    live: Option<String>,
    away: bool,
    outdated: bool,
    /// What the cards up now are of.
    wanted: HashSet<String>,
    turns: HashMap<String, Turn>,
    used: u64,
}

struct Turn {
    /// `false` where the engine has no record of it.
    value: Value,
    over: bool,
    /// The engine said so. One it could not be asked about, or had no record of when the watch ended, is
    /// asked about again.
    known: bool,
}

impl Turn {
    fn recorded(&self) -> bool {
        self.value != Value::Bool(false)
    }
}

impl Chat {
    fn unread(&self) -> Vec<String> {
        self.wanted.iter().filter(|turn| self.turns.get(*turn).is_none_or(|t| !t.known)).cloned().collect()
    }

    /// The answer to a read, unless the watch has said more since it was asked.
    fn read(&mut self, turn: String, answer: Result<&Json, &str>) {
        if self.turns.get(&turn).is_some_and(Turn::recorded) {
            return;
        }
        let session = answer.unwrap_or(&Json::Null);
        let value = if session.is_object() { json_value(session) } else { Value::Bool(false) };
        self.outdated |= answer.is_err_and(|why| said(why) == "outdated");
        self.turns.insert(turn, Turn { value, over: over(session), known: answer.is_ok() });
    }

    /// The watch ended: a turn without a record may only have been before its first step.
    fn unwatched(&mut self) {
        for turn in self.turns.values_mut() {
            turn.known &= turn.recorded();
        }
    }

    /// The last card went. What still runs goes on without us, so it is forgotten and read again.
    fn let_go(&mut self) {
        self.watch = None;
        self.heard = false;
        self.wanted.clear();
        self.turns.retain(|_, turn| turn.over);
        self.unwatched();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Picture {
    Coming,
    Shown(u32, u32),
    Failed,
}

struct Window {
    host: ScriptHost,
    sessions: Shared,
    pictures: Shared,
    rpc: RefCell<Option<engine::rpc::Rpc>>,
    chats: RefCell<HashMap<String, Chat>>,
    /// Least recently asked for first.
    shown: RefCell<Vec<(String, Picture)>>,
    clock: Cell<u64>,
    mock: RefCell<HashMap<String, ControlSession>>,
}

fn mock() -> bool {
    std::env::var("ZERON_ZGX_MOCK").is_ok_and(|v| v == "1")
}

fn params(chat: &str) -> Json {
    let mut params = json!({ "chatId": chat });
    if let Some(host) = crate::chat::host_of(chat) {
        params["targetDeviceId"] = host.into();
    }
    params
}

fn picture_name(chat: &str, turn: &str, seq: u64, ended: u64) -> String {
    format!("control/{chat}/{turn}/{seq}/{ended}")
}

fn decoded(data: &str) -> Option<ImageData> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    let picture = crate::device_video::decode_still(&bytes)?;
    ImageData::new(picture.width, picture.height, picture.pixels).ok()
}

impl Window {
    fn new(host: &ScriptHost) -> Rc<Self> {
        let empty = || Value::record(std::iter::empty::<(&str, Value)>());
        Rc::new(Window {
            host: host.clone(),
            sessions: host.shared("control_sessions", empty()),
            pictures: host.shared("control_pictures", empty()),
            rpc: RefCell::default(),
            chats: RefCell::default(),
            shown: RefCell::default(),
            clock: Cell::new(0),
            mock: RefCell::default(),
        })
    }

    // (Told with nothing borrowed: a card may answer at once.)
    fn publish(&self) {
        let sessions = Value::record(self.chats.borrow().iter().map(|(id, chat)| {
            let turns = Value::record(chat.turns.iter().map(|(turn, kept)| (turn.as_str(), kept.value.clone())));
            (
                id.as_str(),
                Value::record([
                    ("heard", Value::Bool(chat.heard)),
                    ("live", chat.live.as_deref().map_or(Value::Nil, Value::from)),
                    ("away", Value::Bool(chat.away)),
                    ("outdated", Value::Bool(chat.outdated)),
                    ("turns", turns),
                ]),
            )
        }));
        self.sessions.set(sessions);
    }

    fn follow(self: &Rc<Self>, id: &str, turns: Vec<String>, place: &str) {
        self.clock.set(self.clock.get() + 1);
        let first = {
            let mut chats = self.chats.borrow_mut();
            let chat = chats.entry(id.to_owned()).or_default();
            chat.cards += 1;
            chat.used = self.clock.get();
            chat.away = crate::chat::host_of(id).is_some();
            chat.wanted.extend(turns.iter().cloned());
            chat.cards == 1
        };
        if mock() {
            if let Some(turn) = turns.into_iter().next() {
                self.play(id, turn, place == "browser");
            }
            return;
        }
        if first {
            self.watch(id);
        }
        self.read_unread(id);
    }

    fn unfollow(&self, id: &str) {
        let mut chats = self.chats.borrow_mut();
        let Some(chat) = chats.get_mut(id) else { return };
        chat.cards = chat.cards.saturating_sub(1);
        if chat.cards > 0 || mock() {
            return;
        }
        chat.let_go();
        while chats.len() > CHATS_KEPT {
            let Some(oldest) = chats.iter().filter(|(_, c)| c.cards == 0).min_by_key(|(_, c)| c.used).map(|(id, _)| id.clone()) else { break };
            chats.remove(&oldest);
        }
    }

    fn connected(self: &Rc<Self>, rpc: &engine::rpc::Rpc) {
        *self.rpc.borrow_mut() = Some(rpc.clone());
        let followed: Vec<String> = {
            let mut chats = self.chats.borrow_mut();
            for chat in chats.values_mut() {
                chat.outdated = false;
                chat.unwatched();
            }
            chats.iter().filter(|(_, c)| c.cards > 0).map(|(id, _)| id.clone()).collect()
        };
        for id in followed {
            self.watch(&id);
            self.read_unread(&id);
        }
    }

    fn watch(self: &Rc<Self>, id: &str) {
        let Some(rpc) = self.rpc.borrow().clone().filter(|rpc| !rpc.is_closed()) else { return };
        let (me, heard) = (Rc::downgrade(self), id.to_owned());
        let (us, ended) = (Rc::downgrade(self), id.to_owned());
        let watch = rpc.watch_ending(
            "WatchControl",
            params(id),
            move |item| {
                if let Some(window) = me.upgrade() {
                    window.heard(&heard, &item["session"]);
                }
            },
            move |why| {
                if let Some(window) = us.upgrade().filter(|_| why != "closed") {
                    window.ended(&ended, &why);
                }
            },
        );
        if let Some(chat) = self.chats.borrow_mut().get_mut(id) {
            chat.watch = Some(watch);
        }
    }

    fn ended(self: &Rc<Self>, id: &str, why: &str) {
        let outdated = said(why) == "outdated";
        {
            let mut chats = self.chats.borrow_mut();
            let Some(chat) = chats.get_mut(id) else { return };
            chat.outdated = outdated;
            chat.unwatched();
        }
        self.publish();
        if outdated {
            return;
        }
        let (me, id) = (Rc::downgrade(self), id.to_owned());
        engine::get().spawn(async move {
            zgx::timer::sleep(WATCH_AGAIN).await;
            if let Some(window) = me.upgrade()
                && window.chats.borrow().get(&id).is_some_and(|c| c.cards > 0)
            {
                window.watch(&id);
                window.read_unread(&id);
            }
        });
    }

    fn heard(&self, id: &str, session: &Json) {
        {
            let mut chats = self.chats.borrow_mut();
            let Some(chat) = chats.get_mut(id) else { return };
            chat.heard = true;
            chat.live = session["turn"].as_str().map(str::to_owned);
            if let Some(turn) = &chat.live {
                chat.turns.insert(turn.clone(), Turn { value: json_value(session), over: over(session), known: true });
            }
        }
        self.publish();
    }

    /// The records of turns the watch may never name: they ended before this window looked.
    fn read_unread(self: &Rc<Self>, id: &str) {
        let unread = self.chats.borrow().get(id).map(Chat::unread).unwrap_or_default();
        for turn in unread {
            let mut asked = params(id);
            asked["turn"] = turn.as_str().into();
            let (me, id) = (Rc::downgrade(self), id.to_owned());
            engine::get().spawn(async move {
                let answer = engine::get().call("GetControlSession", asked).await;
                let Some(window) = me.upgrade() else { return };
                if let Some(chat) = window.chats.borrow_mut().get_mut(&id) {
                    chat.read(turn, answer.as_ref().map(|answer| &answer["session"]).map_err(String::as_str));
                }
                window.publish();
            });
        }
    }

    fn publish_pictures(&self) {
        let pictures = Value::record(self.shown.borrow().iter().filter_map(|(name, picture)| {
            let value = match picture {
                Picture::Coming => return None,
                Picture::Shown(w, h) => Value::record([("w", Value::Num(f64::from(*w))), ("h", Value::Num(f64::from(*h)))]),
                Picture::Failed => Value::record([("failed", Value::Bool(true))]),
            };
            Some((name.as_str(), value))
        }));
        self.pictures.set(pictures);
    }

    fn picture(self: &Rc<Self>, chat: &str, turn: &str, seq: u64, ended: u64) {
        let name = picture_name(chat, turn, seq, ended);
        let gone: Vec<String> = {
            let mut shown = self.shown.borrow_mut();
            if let Some(at) = shown.iter().position(|(n, _)| *n == name) {
                let kept = shown.remove(at);
                shown.push(kept);
                return;
            }
            shown.push((name.clone(), Picture::Coming));
            let over = shown.len().saturating_sub(PICTURES_KEPT);
            shown.drain(..over).map(|(name, _)| name).collect()
        };
        for name in &gone {
            self.host.image(name, None);
        }
        if mock() {
            let browser = self.mock.borrow().get(chat).is_some_and(|s| matches!(s.place, Some(ControlPlace::Browser { .. })));
            self.show(&name, sketch(browser, seq));
            return;
        }
        let mut asked = params(chat);
        asked["turn"] = turn.into();
        asked["seq"] = seq.into();
        let me = Rc::downgrade(self);
        engine::get().spawn(async move {
            let answer = engine::get().call("GetControlPicture", asked).await;
            let data = answer.ok().and_then(|a| a["picture"]["data"].as_str().map(str::to_owned));
            let image = match data {
                Some(data) => crate::chat::off_thread(move || decoded(&data)).await.flatten(),
                None => None,
            };
            if let Some(window) = me.upgrade() {
                window.show(&name, image);
            }
        });
    }

    fn show(&self, name: &str, image: Option<ImageData>) {
        {
            let mut shown = self.shown.borrow_mut();
            // (Let go before it came.)
            let Some((_, picture)) = shown.iter_mut().find(|(n, _)| n == name) else { return };
            *picture = image.as_ref().map_or(Picture::Failed, |image| Picture::Shown(image.width(), image.height()));
        }
        if let Some(image) = image {
            self.host.image(name, Some(Arc::new(image)));
        }
        self.publish_pictures();
    }
}

fn over(session: &Json) -> bool {
    !matches!(session["state"].as_str(), Some("asking" | "running" | "held"))
}

type MockStep = (&'static str, &'static str);
const MOCK_SITE: [MockStep; 6] = [
    ("Opening shop.example", "Opened shop.example"),
    ("Reading the page", "Read the page"),
    ("Clicking “Ceramic mug”", "Clicked “Ceramic mug”"),
    ("Setting quantity to 3", "Set quantity to 3"),
    ("Clicking “Add to cart”", "Clicked “Add to cart”"),
    ("Checking the cart", "Checked the cart"),
];
const MOCK_APP: [MockStep; 6] = [
    ("Opening Budget in Numbers", "Opened Budget in Numbers"),
    ("Reading the sheet", "Read the sheet"),
    ("Clicking cell C3", "Clicked cell C3"),
    ("Typing in C3", "Typed in C3"),
    ("Clicking cell C4", "Clicked cell C4"),
    ("Typing in C4", "Typed in C4"),
];
fn mock_steps(browser: bool) -> &'static [MockStep] {
    if browser { &MOCK_SITE } else { &MOCK_APP }
}
const MOCK_ASKS: Duration = Duration::from_millis(1500);
const MOCK_STEP: Duration = Duration::from_millis(1200);

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Window {
    fn play(self: &Rc<Self>, id: &str, turn: String, browser: bool) {
        if self.mock.borrow().contains_key(id) {
            return self.mocked(id, |_| {});
        }
        let place = if browser {
            ControlPlace::Browser { tab: "t1".into(), origin: Some("https://shop.example".into()) }
        } else {
            ControlPlace::App { name: "Numbers".into(), bundle_id: Some("com.apple.Numbers".into()) }
        };
        let session = ControlSession {
            chat_id: id.to_owned(),
            turn,
            version: 1,
            state: ControlState::Asking,
            place: Some(place),
            asks: Some("mock".into()),
            steps: Vec::new(),
            dropped: 0,
        };
        self.mock.borrow_mut().insert(id.to_owned(), session);
        self.mocked(id, |_| {});
        let (me, id) = (Rc::downgrade(self), id.to_owned());
        engine::get().spawn(async move {
            zgx::timer::sleep(MOCK_ASKS).await;
            for (seq, (doing, _)) in mock_steps(browser).iter().enumerate() {
                let Some(window) = me.upgrade() else { return };
                window.mocked(&id, |session| {
                    session.state = ControlState::Running;
                    session.asks = None;
                    let at = session.place.as_ref().map_or_else(String::new, |place| place.name().to_owned());
                    session.steps.push(ControlStep {
                        seq: seq as u32,
                        label: (*doing).into(),
                        at,
                        outcome: StepOutcome::Running,
                        started_ms: now_ms(),
                        ended_ms: None,
                        picture: false,
                    });
                });
                drop(window);
                if !mock_waits(&me, &id).await {
                    return;
                }
            }
            if let Some(window) = me.upgrade() {
                window.mocked(&id, |session| session.state = ControlState::Done);
            }
        });
    }

    fn mocked(&self, id: &str, change: impl FnOnce(&mut ControlSession)) {
        let session = {
            let mut mock = self.mock.borrow_mut();
            let Some(session) = mock.get_mut(id) else { return };
            change(session);
            session.version += 1;
            serde_json::to_value(&*session).unwrap_or_default()
        };
        self.heard(id, &session);
    }
}

/// A mock step's time, longer while the person holds it; false once they stopped it.
async fn mock_waits(window: &Weak<Window>, id: &str) -> bool {
    loop {
        zgx::timer::sleep(MOCK_STEP).await;
        let Some(window) = window.upgrade() else { return false };
        let state = window.mock.borrow().get(id).map(|s| (s.state, matches!(s.place, Some(ControlPlace::Browser { .. }))));
        match state {
            Some((ControlState::Held, _)) => {}
            Some((ControlState::Running, browser)) => {
                window.mocked(id, |session| {
                    if let Some(step) = session.steps.last_mut() {
                        step.label = mock_steps(browser)[step.seq as usize].1.into();
                        step.outcome = StepOutcome::Ok;
                        step.ended_ms = Some(now_ms());
                        step.picture = true;
                    }
                });
                return true;
            }
            _ => return false,
        }
    }
}

/// A stand-in for a step's picture: a shop's page or a sheet, one thing on it moved on at each step.
fn sketch(browser: bool, seq: u64) -> Option<ImageData> {
    const W: usize = 960;
    const H: usize = 595;
    let mut pixels = vec![255u8; W * H * 4];
    let mut fill = |x: usize, y: usize, w: usize, h: usize, rgb: [u8; 3]| {
        for row in y..(y + h).min(H) {
            for px in pixels[(row * W + x) * 4..(row * W + (x + w).min(W)) * 4].chunks_exact_mut(4) {
                px[..3].copy_from_slice(&rgb);
            }
        }
    };
    let at = seq as usize;
    if browser {
        fill(0, 0, W, H, [250, 249, 245]);
        fill(0, 94, W, 2, [230, 228, 220]);
        fill(40, 32, 110, 32, [34, 34, 38]);
        for card in 0..3 {
            let picked = at >= 2 && card == 2;
            fill(40 + card * 306, 136, 268, 236, [[230, 217, 196], [203, 214, 205], [216, 209, 230]][card]);
            fill(40 + card * 306, 392, if picked { 220 } else { 150 }, 20, if picked { [139, 124, 240] } else { [108, 107, 102] });
        }
        fill(40, 520, 140 * (at + 1), 12, [34, 34, 38]);
    } else {
        fill(0, 0, W, H, [74, 66, 98]);
        fill(40, 34, W - 80, H - 68, [255, 255, 255]);
        fill(40, 34, W - 80, 68, [241, 240, 238]);
        for row in 0..6 {
            fill(40, 102 + row * 72, W - 80, 2, [231, 229, 224]);
            fill(64, 130 + row * 72, 120, 18, [90, 90, 96]);
            fill(400, 130 + row * 72, 90, 18, [150, 150, 156]);
            if row != 2 && row != 3 || row == 2 && at >= 3 || row == 3 && at >= 5 {
                fill(700, 130 + row * 72, 90, 18, [47, 124, 246]);
            }
        }
    }
    ImageData::new(W as u32, H as u32, pixels).ok()
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let window = Window::new(host);
    let heard = Rc::downgrade(&window);
    engine::get().on_connect(move |rpc| {
        if let Some(window) = heard.upgrade() {
            window.connected(rpc);
        }
    });
    let closing = window.clone();
    cx.on_closed(move || {
        closing.chats.borrow_mut().clear();
        closing.rpc.borrow_mut().take();
    });
    let field = |args: &Value, key: &str| args.field(key).map(text).unwrap_or_default();
    let w = window.clone();
    host.action("control.follow", move |args| {
        let turns = args.field("turns").map(|t| t.list().iter().map(text).collect()).unwrap_or_default();
        w.follow(&field(&args, "chat"), turns, &field(&args, "place"));
    });
    let w = window.clone();
    host.action("control.unfollow", move |chat| w.unfollow(&text(&chat)));
    let w = window.clone();
    host.action("control.picture", move |args| {
        let number = |key: &str| args.field(key).and_then(Value::as_f64).map(|n| n as u64);
        if let Some(seq) = number("seq") {
            w.picture(&field(&args, "chat"), &field(&args, "turn"), seq, number("ended").unwrap_or(0));
        }
    });
    let w = Rc::downgrade(&window);
    host.async_action("control.stop", move |chat| {
        let (w, chat) = (w.clone(), text(&chat));
        async move {
            if let Some(w) = w.upgrade().filter(|_| mock()) {
                w.mocked(&chat, |session| session.state = ControlState::Stopped);
                return Ok(Value::Nil);
            }
            engine::get().call("StopControl", params(&chat)).await.map(|_| Value::Nil).map_err(|e| said(&e))
        }
    });
    let w = Rc::downgrade(&window);
    host.async_action("control.hold", move |args| {
        let (w, chat) = (w.clone(), args.field("chat").map(text).unwrap_or_default());
        let held = args.field("held").is_some_and(Value::truthy);
        let allowed = if held { Ok(()) } else { crate::plugins::preview::refuse("control.hold") };
        async move {
            allowed?;
            if let Some(w) = w.upgrade().filter(|_| mock()) {
                w.mocked(&chat, |session| session.state = if held { ControlState::Held } else { ControlState::Running });
                return Ok(Value::Nil);
            }
            let asked = json!({ "chatId": chat, "held": held });
            engine::get().call("HoldControl", asked).await.map(|_| Value::Nil).map_err(|e| said(&e))
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_without_a_record_is_asked_again_after_a_leave_and_a_late_answer_never_covers_one() {
        let mut chat = Chat { wanted: HashSet::from(["t1".to_owned()]), ..Default::default() };
        chat.read("t1".into(), Err("offline"));
        assert_eq!((chat.turns["t1"].value.clone(), chat.unread()), (Value::Bool(false), vec!["t1".to_owned()]));
        chat.read("t1".into(), Ok(&json!({ "turn": "t1", "state": "done" })));
        assert!(chat.turns["t1"].over && chat.turns["t1"].value.field("turn").is_some() && chat.unread().is_empty());
        chat.read("t1".into(), Ok(&Json::Null));
        assert!(chat.turns["t1"].value.field("turn").is_some());
        assert!(!chat.outdated);
        chat.read("t2".into(), Err("unknown method: GetControlSession"));
        assert!(chat.outdated);

        // Asked about before its first step, and left: it ran meanwhile.
        chat.wanted.insert("t3".to_owned());
        chat.read("t3".into(), Ok(&Json::Null));
        assert!(chat.unread().is_empty(), "not again while it is watched");
        chat.let_go();
        assert_eq!(chat.turns["t3"].value, Value::Bool(false), "what it shows until the answer");
        chat.wanted.insert("t3".to_owned());
        assert_eq!(chat.unread(), ["t3"]);
        chat.read("t3".into(), Ok(&Json::Null));
        chat.read("t3".into(), Ok(&json!({ "turn": "t3", "state": "done" })));
        assert!(chat.turns["t3"].recorded(), "a late answer from before it does not cover it");
    }

    #[test]
    fn a_card_told_of_a_change_may_answer_at_once() {
        use zgx_script::testing::TestApp;
        const APP: &str = r#"
            for _, name in { "control_pictures", "control_sessions" } do
                local told = ui.shared(name, {})
                ui.effect(function()
                    if next(told:get()) ~= nil then
                        ui.invoke("answer", name)
                    end
                end)
            end
            return ui.text { "card" }
        "#;
        let window = RefCell::new(None);
        let answered = Rc::new(RefCell::new(Vec::new()));
        let app = TestApp::new(|runtime| {
            let host = ScriptHost::inline(runtime, "app", APP);
            let (w, answered) = (Window::new(&host), answered.clone());
            *window.borrow_mut() = Some(w.clone());
            host.action("answer", move |told| {
                let told = text(&told);
                if told == "control_pictures" { w.picture("c", "t", 1, 0) } else { w.unfollow("c") }
                answered.borrow_mut().push(told);
            });
            host
        });
        let window = window.take().unwrap();
        let name = picture_name("c", "t", 1, 0);
        window.shown.borrow_mut().push((name.clone(), Picture::Coming));
        window.show(&name, None);
        app.settle();
        window.chats.borrow_mut().insert("c".to_owned(), Chat::default());
        window.publish();
        app.settle();
        assert_eq!(*answered.borrow(), ["control_pictures", "control_sessions"]);
    }

    #[test]
    fn a_step_s_picture_is_decoded_and_garbage_is_not() {
        use base64::Engine as _;
        let frame = base64::engine::general_purpose::STANDARD.encode(include_bytes!("../ui/assets/device/frame-1.png"));
        assert!(decoded(&frame).is_some_and(|image| image.width() > 0));
        assert!(decoded("bm90IGEgcGljdHVyZQ==").is_none() && decoded("%").is_none());
        for (browser, seq) in [(true, 0), (true, 5), (false, 0), (false, 5)] {
            assert!(sketch(browser, seq).is_some());
        }
    }
}
