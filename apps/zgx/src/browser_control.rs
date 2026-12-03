use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::VecDeque;
use std::rc::Rc;
use std::task::{Poll, Waker};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use zeron_proto::computer::presentation::computer_action_label;
use zeron_proto::computer::{
    CuaContent, CuaToolResult, ZeronBrowserHostKind, ZeronBrowserHostRequest,
};
use zgx_script::{ScriptHost, Shared, Value};

use crate::engine::{
    self,
    rpc::{Rpc, Watch},
};
use crate::plugins::{json_value, value_json};

const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_millis(1500);
const EXEC_WAIT: Duration = Duration::from_secs(20);
const MAX_TEXT: usize = 16384;
const MAX_LABEL: usize = 200;
const NAME: &str = "computer_zeron_browser";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: Action,
    tab_id: Option<String>,
    control_token: Option<String>,
    url: Option<String>,
    #[serde(rename = "ref")]
    element: Option<String>,
    text: Option<String>,
    script: Option<String>,
    delta_y: Option<f64>,
    label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    List,
    Open,
    State,
    Navigate,
    Click,
    Type,
    Scroll,
    Screenshot,
    Evaluate,
    Diagnostics,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Open => "open",
            Self::State => "state",
            Self::Navigate => "navigate",
            Self::Click => "click",
            Self::Type => "type",
            Self::Scroll => "scroll",
            Self::Screenshot => "screenshot",
            Self::Evaluate => "evaluate",
            Self::Diagnostics => "diagnostics",
        }
    }
}

impl Request {
    fn validate(&self) -> Result<(), String> {
        if self.text.as_ref().is_some_and(|s| s.len() > MAX_TEXT)
            || self.script.as_ref().is_some_and(|s| s.len() > MAX_TEXT)
            || self
                .label
                .as_ref()
                .is_some_and(|s| s.chars().count() > MAX_LABEL)
            || self
                .delta_y
                .is_some_and(|n| !n.is_finite() || n.abs() > 4096.0)
        {
            return Err("Browser input exceeds its bounds.".into());
        }
        Ok(())
    }
}

struct Control {
    id: String,
    token: String,
    paused: bool,
    used: bool,
    chat: String,
    window: usize,
    tab: String,
    label: Option<String>,
    call: Option<Json>,
}

impl Control {
    fn new(chat: &str, window: usize, tab: &str) -> Self {
        Self {
            id: random_id(),
            token: random_id(),
            paused: false,
            used: false,
            chat: chat.to_owned(),
            window,
            tab: tab.to_owned(),
            label: None,
            call: None,
        }
    }

    fn revoke(&mut self) {
        self.paused = true;
        self.token = random_id();
    }

    fn resume(&mut self) {
        self.paused = false;
        self.token = random_id();
    }

    fn release(&mut self) {
        self.used = false;
        self.label = None;
        self.call = None;
        self.token = random_id();
    }

    fn check(&self, token: Option<&str>) -> Result<(), String> {
        if self.paused {
            return Err(
                "The user took over this tab. Only the user can resume agent control.".into(),
            );
        }
        if token != Some(self.token.as_str()) {
            return Err("Stale or missing control_token; list this task's tabs again.".into());
        }
        Ok(())
    }

    fn describe(&self, tab: &Json) -> Json {
        json!({
            "tab_id": self.id,
            "control_token": (!self.paused).then_some(&self.token),
            "url": tab["url"],
            "title": tab["title"],
            "loading": tab["loading"].as_bool().unwrap_or(false),
            "selected": tab["selected"].as_bool().unwrap_or(false),
            "paused": self.paused,
        })
    }
}

fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }
    let n = COUNT.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u64(salt);
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

#[derive(Clone)]
struct Guard {
    chat: String,
    epoch: u64,
    control: Option<(usize, String, Option<String>)>,
}

const OFF_LOOPBACK: &str = "This tab is not on a localhost or loopback page; until per-site consent lands the agent may act only there.";

const STOPPED: &str =
    "The turn ended or was stopped before this browser call ran; nothing was sent.";

struct Asked {
    guard: Option<Guard>,
    windows: Vec<usize>,
    taken: Vec<usize>,
    answers: Vec<(usize, Json)>,
    expired: bool,
    waker: Option<Waker>,
}

#[derive(Default)]
struct Pane {
    windows: RefCell<Vec<Shared>>,
    presence: RefCell<Vec<Shared>>,
    ready: RefCell<Vec<usize>>,
    controls: RefCell<Vec<Control>>,
    queue: RefCell<VecDeque<(Rpc, ZeronBrowserHostRequest, u64)>>,
    epochs: RefCell<HashMap<String, u64>>,
    busy: Cell<bool>,
    seq: Cell<u64>,
    asked: RefCell<HashMap<u64, Asked>>,
    watch: RefCell<Option<Watch>>,
    listening: Cell<bool>,
}

thread_local! {
    static PANE: Rc<Pane> = Rc::new(Pane::default());
}

pub fn install(host: &ScriptHost) {
    let pane = PANE.with(Rc::clone);
    let window = {
        let mut windows = pane.windows.borrow_mut();
        windows.push(host.shared("browser_control", Value::Nil));
        pane.presence
            .borrow_mut()
            .push(host.shared("browser_presence", Value::Nil));
        windows.len() - 1
    };
    if !pane.listening.replace(true) {
        engine::get().on_connect(|rpc| watch(rpc, RETRY_MIN));
    }
    let me = pane.clone();
    host.action("browser_control.ready", move |_| {
        let mut ready = me.ready.borrow_mut();
        if !ready.contains(&window) {
            ready.push(window);
        }
    });
    let me = pane.clone();
    host.function("browser_control.take", move |arg| {
        let seq = match arg {
            Value::Num(n) if n >= 0. => n as u64,
            _ => return Value::Bool(false),
        };
        Value::Bool(me.take(window, seq))
    });
    let me = pane.clone();
    host.function("browser_control.still", move |arg| {
        let seq = match arg {
            Value::Num(n) if n >= 0. => n as u64,
            _ => return Value::Bool(false),
        };
        Value::Bool(me.still(window, seq))
    });
    let me = pane.clone();
    host.action("browser_control.named", move |arg| {
        let named = value_json(&arg);
        if let (Some(seq), Some(tab), Some(name)) = (
            named["seq"].as_u64(),
            named["tab"].as_str(),
            named["name"].as_str(),
        ) {
            me.named(window, seq, tab, name);
        }
    });
    let me = pane.clone();
    host.action("browser_control.answer", move |arg| {
        let answer = value_json(&arg);
        if let Some(seq) = answer["seq"].as_u64() {
            me.answer(seq, window, answer);
        }
    });
    let me = pane.clone();
    host.action("browser_control.person", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.person(window, &tab);
    });
    let me = pane.clone();
    host.action("browser_control.resume", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        for control in me.controls.borrow_mut().iter_mut() {
            if control.window == window && control.tab == tab && control.paused {
                control.resume();
            }
        }
        me.publish();
    });
}

fn watch(rpc: &Rpc, backoff: Duration) {
    let (heard, again) = (rpc.clone(), rpc.clone());
    let watch = rpc.watch_ending(
        "WatchZeronBrowserHost",
        json!({}),
        move |item| {
            if let Ok(request) = serde_json::from_value::<ZeronBrowserHostRequest>(item) {
                PANE.with(|pane| pane.heard(heard.clone(), request));
            }
        },
        move |why| {
            if why == "closed" || why.starts_with("unknown method") {
                return;
            }
            eprintln!("zeron-zgx: browser pane host: {why}");
            engine::get().spawn(async move {
                zgx::timer::sleep(backoff).await;
                if !again.is_closed() && engine::get().current().is_some_and(|rpc| rpc.same(&again))
                {
                    watch(&again, (backoff * 2).min(RETRY_MAX));
                }
            });
        },
    );
    PANE.with(|pane| *pane.watch.borrow_mut() = Some(watch));
}

impl Pane {
    fn heard(self: &Rc<Self>, rpc: Rpc, request: ZeronBrowserHostRequest) {
        match request.kind {
            ZeronBrowserHostKind::Revoke => self.stop(&request.chat_id, |c| {
                if c.used {
                    c.revoke();
                }
            }),
            ZeronBrowserHostKind::Release => self.stop(&request.chat_id, Control::release),
            ZeronBrowserHostKind::Call => {
                let epoch = self.epoch(&request.chat_id);
                self.queue.borrow_mut().push_back((rpc, request, epoch));
                if self.busy.replace(true) {
                    return;
                }
                let me = self.clone();
                engine::get().spawn(async move {
                    loop {
                        let next = me.queue.borrow_mut().pop_front();
                        let Some((rpc, request, epoch)) = next else {
                            break;
                        };
                        let result = me.serve(&request, epoch).await;
                        drop(rpc.call(
                            "RespondZeronBrowser",
                            json!({ "id": request.id, "result": result }),
                        ));
                    }
                    me.busy.set(false);
                });
            }
        }
    }

    fn person(&self, window: usize, tab: &str) {
        for control in self.controls.borrow_mut().iter_mut() {
            if control.window == window && control.tab == tab {
                control.revoke();
            }
        }
        self.publish();
    }

    fn publish(&self) {
        let presence = self.presence.borrow();
        let controls = self.controls.borrow();
        for (window, shared) in presence.iter().enumerate() {
            let mut tabs = serde_json::Map::new();
            for control in controls.iter().filter(|c| c.window == window) {
                tabs.insert(
                    control.tab.clone(),
                    json!({
                        "chat": control.chat,
                        "held": control.used && !control.paused,
                        "paused": control.paused,
                        "label": control.label,
                    }),
                );
            }
            shared.set(json_value(&Json::Object(tabs)));
        }
    }

    fn epoch(&self, chat: &str) -> u64 {
        self.epochs.borrow().get(chat).copied().unwrap_or_default()
    }

    fn stop(&self, chat: &str, mut change: impl FnMut(&mut Control)) {
        *self.epochs.borrow_mut().entry(chat.to_owned()).or_default() += 1;
        for control in self.controls.borrow_mut().iter_mut() {
            if control.chat == chat {
                change(control);
            }
        }
        self.publish();
    }

    fn current(&self, chat: &str, epoch: u64) -> Result<(), String> {
        if self.epoch(chat) == epoch {
            Ok(())
        } else {
            Err(STOPPED.into())
        }
    }

    fn refusal(&self, guard: &Guard) -> Option<String> {
        if let Err(error) = self.current(&guard.chat, guard.epoch) {
            return Some(error);
        }
        let (window, tab, token) = guard.control.as_ref()?;
        let tab = Json::String(tab.clone());
        self.with_control(*window, &tab, |control| control.check(token.as_deref()))
            .err()
    }

    fn take(&self, window: usize, seq: u64) -> bool {
        let mut asked = self.asked.borrow_mut();
        let Some(asked) = asked.get_mut(&seq) else {
            return false;
        };
        if asked.expired || !asked.windows.contains(&window) || asked.taken.contains(&window) {
            return false;
        }
        if self.refused(asked) {
            return false;
        }
        asked.taken.push(window);
        true
    }

    fn refused(&self, asked: &mut Asked) -> bool {
        if !asked
            .guard
            .as_ref()
            .is_some_and(|guard| self.refusal(guard).is_some())
        {
            return false;
        }
        asked.expired = true;
        if let Some(waker) = asked.waker.take() {
            waker.wake();
        }
        true
    }

    fn still(&self, window: usize, seq: u64) -> bool {
        let mut asked = self.asked.borrow_mut();
        let Some(asked) = asked.get_mut(&seq) else {
            return false;
        };
        !asked.expired && asked.taken.contains(&window) && !self.refused(asked)
    }

    fn named(&self, window: usize, seq: u64, tab: &str, name: &str) {
        if !self.still(window, seq) {
            return;
        }
        let renamed = self.with_control(window, &Json::from(tab), |control| {
            let Some(Json::Object(mut args)) = control.call.clone() else {
                return Ok(false);
            };
            args.insert("label".into(), Json::from(name));
            control.label = Some(computer_action_label(NAME, Some(&args), None, false));
            Ok(true)
        });
        if renamed == Ok(true) {
            self.publish();
        }
    }

    fn answer(&self, seq: u64, window: usize, answer: Json) {
        let mut asked = self.asked.borrow_mut();
        let Some(asked) = asked.get_mut(&seq) else {
            return;
        };
        if !asked.taken.contains(&window) || asked.answers.iter().any(|(w, _)| *w == window) {
            return;
        }
        asked.answers.push((window, answer));
        if asked.answers.len() == asked.windows.len()
            && let Some(waker) = asked.waker.take()
        {
            waker.wake();
        }
    }

    async fn ask(
        self: &Rc<Self>,
        windows: Vec<usize>,
        message: Json,
        wait: Duration,
        guard: Option<Guard>,
    ) -> Vec<(usize, Json)> {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        self.asked.borrow_mut().insert(
            seq,
            Asked {
                guard,
                windows: windows.clone(),
                taken: Vec::new(),
                answers: Vec::new(),
                expired: false,
                waker: None,
            },
        );
        let mut message = message;
        message["seq"] = json!(seq);
        let shown = json_value(&message);
        for &window in &windows {
            if let Some(shared) = self.windows.borrow().get(window) {
                shared.set(shown.clone());
            }
        }
        let me = self.clone();
        engine::get().spawn(async move {
            zgx::timer::sleep(wait).await;
            if let Some(asked) = me.asked.borrow_mut().get_mut(&seq) {
                asked.expired = true;
                if let Some(waker) = asked.waker.take() {
                    waker.wake();
                }
            }
        });
        let me = self.clone();
        std::future::poll_fn(move |cx| {
            let mut all = me.asked.borrow_mut();
            let Some(asked) = all.get_mut(&seq) else {
                return Poll::Ready(Vec::new());
            };
            if asked.expired || asked.answers.len() == asked.windows.len() {
                let done = all.remove(&seq).map(|a| a.answers).unwrap_or_default();
                drop(all);
                for &window in &windows {
                    if let Some(shared) = me.windows.borrow().get(window) {
                        shared.set(Value::Nil);
                    }
                }
                return Poll::Ready(done);
            }
            asked.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }

    async fn serve(self: &Rc<Self>, call: &ZeronBrowserHostRequest, epoch: u64) -> CuaToolResult {
        match self.dispatch(call, epoch).await {
            Ok(value) => success(value),
            Err(error) => failure(&error),
        }
    }

    async fn dispatch(
        self: &Rc<Self>,
        call: &ZeronBrowserHostRequest,
        epoch: u64,
    ) -> Result<Json, String> {
        let request: Request = serde_json::from_value(call.args.clone())
            .map_err(|error| format!("Invalid browser request: {error}"))?;
        request.validate()?;
        let chat = call.chat_id.as_str();
        if chat.is_empty() {
            return Err("A live task identity is required.".into());
        }
        self.current(chat, epoch)?;
        if matches!(
            request.action,
            Action::Screenshot | Action::Evaluate | Action::Diagnostics
        ) {
            return Err(format!(
                "{} is not available in this Zeron build yet; use state to read the page.",
                request.action.name()
            ));
        }
        let all = self.ready.borrow().clone();
        let seen = self
            .ask(
                all,
                json!({ "op": "probe", "chat": chat }),
                PROBE_WAIT,
                None,
            )
            .await;
        self.current(chat, epoch)?;
        self.forget_closed(chat, &seen);
        match request.action {
            Action::List => {
                let mut tabs = Vec::new();
                for (window, answer) in &seen {
                    for tab in answer["tabs"].as_array().into_iter().flatten() {
                        tabs.push(self.describe(chat, *window, tab));
                    }
                }
                Ok(json!({ "tabs": tabs }))
            }
            Action::Open => {
                let url = request
                    .url
                    .as_deref()
                    .filter(|url| loopback_url(url))
                    .ok_or("open requires an http(s) localhost or loopback URL.")?;
                let shown: Vec<usize> = seen
                    .iter()
                    .filter(|(_, answer)| answer["shown"].as_bool() == Some(true))
                    .map(|(window, _)| *window)
                    .collect();
                let [window] = shown[..] else {
                    return Err("Open the task in exactly one Zeron window before creating its browser tab.".into());
                };
                let guard = Guard {
                    chat: chat.to_owned(),
                    epoch,
                    control: None,
                };
                let opened = self
                    .exec(
                        window,
                        json!({ "op": "open", "chat": chat, "url": url }),
                        guard,
                    )
                    .await?;
                let tab = opened["tab"].clone();
                Ok(self.describe(chat, window, &tab))
            }
            _ => {
                let found = self.owned(chat, request.tab_id.as_deref(), &seen).ok_or(
                    "Tab does not belong to this task or was closed. List this task's tabs.",
                )?;
                let (window, tab) = found;
                self.with_control(window, &tab["tab"], |control| {
                    control.check(request.control_token.as_deref())
                })?;
                if !tab["url"].as_str().is_some_and(loopback_url) {
                    return Err(OFF_LOOPBACK.into());
                }
                if tab["loading"].as_bool() == Some(true) && request.action != Action::State {
                    return Err(
                        "Navigation is still loading; observe the new page before acting.".into(),
                    );
                }
                let mut message = match request.action {
                    Action::Navigate => {
                        let url = request
                            .url
                            .as_deref()
                            .filter(|url| loopback_url(url))
                            .ok_or("navigate requires an http(s) localhost or loopback URL until per-site consent lands.")?;
                        json!({ "op": "navigate", "chat": chat, "tab": tab["tab"], "url": url })
                    }
                    action => {
                        if matches!(action, Action::Click | Action::Type)
                            && request.element.is_none()
                        {
                            return Err("Action requires a current element ref".into());
                        }
                        if action == Action::Type && request.text.is_none() {
                            return Err("type requires text".into());
                        }
                        if action == Action::Scroll && request.delta_y.is_none() {
                            return Err("scroll requires delta_y".into());
                        }
                        json!({
                            "op": "page",
                            "chat": chat,
                            "tab": tab["tab"],
                            "request": json!({
                                "action": action.name(),
                                "ref": request.element,
                                "text": request.text,
                                "delta_y": request.delta_y,
                                "snapshot_id": random_id(),
                            })
                            .to_string(),
                        })
                    }
                };
                let label = computer_action_label(NAME, call.args.as_object(), None, false);
                message["presence"] = json!({
                    "label": label,
                    "action": request.action.name(),
                    "ref": request.element,
                });
                self.with_control(window, &tab["tab"], |control| {
                    control.used = true;
                    control.label = Some(label);
                    control.call = Some(call.args.clone());
                    Ok(())
                })?;
                self.publish();
                let guard = Guard {
                    chat: chat.to_owned(),
                    epoch,
                    control: Some((
                        window,
                        tab["tab"].as_str().unwrap_or_default().to_owned(),
                        request.control_token.clone(),
                    )),
                };
                let done = self.exec(window, message, guard).await?;
                let mut value: Json = match done["value"].as_str() {
                    Some(text) => serde_json::from_str(text).map_err(
                        |_| "The page returned no readable result; inspect before retrying.",
                    )?,
                    None => json!({ "effect": "dispatched-unknown" }),
                };
                if let Some(error) = value["error"].as_str() {
                    return Err(format!(
                        "Browser action returned an error; inspect before retrying: {error}"
                    ));
                }
                let description = self.describe(chat, window, &tab);
                match value.as_object_mut() {
                    Some(object) => {
                        object.insert("tab".into(), description);
                    }
                    None => value = json!({ "value": value, "tab": description }),
                }
                Ok(value)
            }
        }
    }

    async fn exec(
        self: &Rc<Self>,
        window: usize,
        message: Json,
        guard: Guard,
    ) -> Result<Json, String> {
        let answers = self
            .ask(vec![window], message, EXEC_WAIT, Some(guard.clone()))
            .await;
        let Some((_, answer)) = answers.into_iter().next() else {
            if let Some(refusal) = self.refusal(&guard) {
                return Err(refusal);
            }
            return Err("Browser response unavailable; an action may have been dispatched. Inspect before retrying.".into());
        };
        match answer["error"].as_str() {
            Some(error) => Err(format!(
                "Browser action returned an error; inspect before retrying: {error}"
            )),
            None => Ok(answer),
        }
    }

    fn forget_closed(&self, chat: &str, seen: &[(usize, Json)]) {
        self.controls.borrow_mut().retain(|control| {
            if control.chat != chat {
                return true;
            }
            match seen.iter().find(|(window, _)| *window == control.window) {
                Some((_, answer)) => answer["all"].as_array().is_some_and(|tabs| {
                    tabs.iter()
                        .any(|tab| tab.as_str() == Some(control.tab.as_str()))
                }),
                None => true,
            }
        });
        self.publish();
    }

    fn owned(
        &self,
        chat: &str,
        tab_id: Option<&str>,
        seen: &[(usize, Json)],
    ) -> Option<(usize, Json)> {
        let tab_id = tab_id?;
        let controls = self.controls.borrow();
        let control = controls
            .iter()
            .find(|control| control.id == tab_id && control.chat == chat)?;
        let (_, answer) = seen.iter().find(|(window, _)| *window == control.window)?;
        let tab = answer["tabs"]
            .as_array()?
            .iter()
            .find(|tab| tab["tab"].as_str() == Some(control.tab.as_str()))?;
        Some((control.window, tab.clone()))
    }

    fn with_control<T>(
        &self,
        window: usize,
        tab: &Json,
        change: impl FnOnce(&mut Control) -> Result<T, String>,
    ) -> Result<T, String> {
        let tab = tab.as_str().unwrap_or_default();
        let mut controls = self.controls.borrow_mut();
        let control = controls
            .iter_mut()
            .find(|control| control.window == window && control.tab == tab)
            .ok_or("Tab does not belong to this task or was closed. List this task's tabs.")?;
        change(control)
    }

    fn describe(&self, chat: &str, window: usize, tab: &Json) -> Json {
        let id = tab["tab"].as_str().unwrap_or_default();
        let mut controls = self.controls.borrow_mut();
        let at = match controls
            .iter()
            .position(|control| control.window == window && control.tab == id)
        {
            Some(at) => at,
            None => {
                controls.push(Control::new(chat, window, id));
                controls.len() - 1
            }
        };
        controls[at].describe(tab)
    }
}

fn loopback_url(url: &str) -> bool {
    host_of(url).is_some_and(|host| {
        host == "localhost"
            || host.ends_with(".localhost")
            || host == "::1"
            || host.strip_prefix("127.").is_some_and(|rest| {
                rest.split('.').count() == 3 && rest.split('.').all(|p| p.parse::<u8>().is_ok())
            })
    })
}

fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.chars().any(char::is_whitespace) {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn failure(message: &str) -> CuaToolResult {
    CuaToolResult {
        is_error: Some(true),
        content: Some(vec![text(message.to_owned())]),
        ..Default::default()
    }
}

fn success(value: Json) -> CuaToolResult {
    CuaToolResult {
        content: Some(vec![text(value.to_string())]),
        structured_content: value.as_object().cloned(),
        ..Default::default()
    }
}

fn text(text: String) -> CuaContent {
    CuaContent {
        kind: "text".into(),
        text: Some(text),
        data: None,
        mime_type: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takeover_invalidates_queued_commands_even_after_resume() {
        let mut control = Control::new("chat", 0, "tab1");
        let old = control.token.clone();
        assert!(control.check(Some(&old)).is_ok());
        control.revoke();
        assert!(control.check(Some(&old)).is_err());
        control.resume();
        assert!(control.check(Some(&old)).is_err());
        assert!(control.check(Some(&control.token.clone())).is_ok());
        let kept = control.token.clone();
        control.release();
        assert!(control.check(Some(&kept)).is_err());
    }

    #[test]
    fn stop_drops_calls_queued_or_waiting_for_their_window() {
        let pane = Pane::default();
        pane.controls
            .borrow_mut()
            .push(Control::new("chat", 0, "tab1"));
        let token = pane.controls.borrow()[0].token.clone();
        let epoch = pane.epoch("chat");
        let guard = Guard {
            chat: "chat".into(),
            epoch,
            control: Some((0, "tab1".into(), Some(token))),
        };
        let asked = |pane: &Pane, seq: u64, guard: Guard| {
            pane.asked.borrow_mut().insert(
                seq,
                Asked {
                    guard: Some(guard),
                    windows: vec![0],
                    taken: Vec::new(),
                    answers: Vec::new(),
                    expired: false,
                    waker: None,
                },
            );
        };
        asked(&pane, 1, guard.clone());
        assert!(pane.take(0, 1));
        asked(&pane, 2, guard.clone());
        pane.stop("other", Control::release);
        assert!(pane.take(0, 2));
        asked(
            &pane,
            3,
            Guard {
                control: None,
                ..guard.clone()
            },
        );
        pane.stop("chat", Control::release);
        assert!(!pane.take(0, 3));
        assert!(pane.asked.borrow()[&3].expired);
        assert_eq!(pane.current("chat", epoch), Err(STOPPED.to_owned()));
        assert!(pane.current("chat", pane.epoch("chat")).is_ok());
    }

    #[test]
    fn the_persons_takeover_refuses_a_token_the_agent_has_not_used_yet() {
        let pane = Pane::default();
        pane.controls
            .borrow_mut()
            .push(Control::new("chat", 0, "tab1"));
        let token = pane.controls.borrow()[0].token.clone();
        assert!(!pane.controls.borrow()[0].used);
        let guard = Guard {
            chat: "chat".into(),
            epoch: pane.epoch("chat"),
            control: Some((0, "tab1".into(), Some(token))),
        };
        assert!(pane.refusal(&guard).is_none());
        pane.person(0, "tab1");
        let refusal = pane.refusal(&guard).unwrap();
        assert!(refusal.contains("took over"), "{refusal}");
    }

    #[test]
    fn caller_cannot_supply_authority_fields() {
        assert!(
            serde_json::from_value::<Request>(json!({"action":"evaluate","developer_access":true}))
                .is_err()
        );
    }

    #[test]
    fn open_takes_loopback_addresses_only() {
        assert!(loopback_url("http://localhost:3000/"));
        assert!(loopback_url("http://127.0.0.1:8080/form"));
        assert!(loopback_url("http://app.localhost/"));
        assert!(loopback_url("http://[::1]:9000/"));
        assert!(!loopback_url("https://example.com/"));
        assert!(!loopback_url("http://127.0.0.1.example.com/"));
        assert!(!loopback_url("http://user@localhost/"));
        assert!(!loopback_url("file:///etc/passwd"));
    }
}
