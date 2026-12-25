use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Poll, Waker};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use zeron_proto::computer::presentation::{computer_action_label, zeron_browser_safe_url};
use zeron_proto::computer::{
    CuaContent, CuaToolResult, ZERON_BROWSER_TAKEN, ZeronBrowserFollow, ZeronBrowserGrant,
    ZeronBrowserHostKind, ZeronBrowserHostRequest, web_origin,
};
use zeron_proto::control::{ControlReport, HoldControlParams, ReportControlParams};
use zeron_proto::tools::BROWSER_TOOL;
use zgx::image::ImageData;
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::engine::{
    self,
    lists::{self, Listening},
    rpc::{Rpc, Watch},
};
use crate::plugins::{json_value, value_json};

const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);
const PROBE_WAIT: Duration = Duration::from_millis(1500);
const EXEC_WAIT: Duration = Duration::from_secs(20);
/// A step's picture is for the person: past this the agent has its answer without one.
const PICTURE_WAIT: Duration = Duration::from_secs(2);
const PICTURE_MAX_SIDE: u32 = 1000;
const PICTURE_QUALITY: u8 = 80;
const MAX_TEXT: usize = 16384;
const MAX_LABEL: usize = 200;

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
    find: Option<String>,
    value: Option<String>,
    key: Option<String>,
    timeout_ms: Option<f64>,
    quiet: Option<bool>,
    accept: Option<bool>,
    prompt_text: Option<String>,
    #[serde(rename = "files")]
    _files: Option<Vec<String>>,
    download_id: Option<String>,
    #[serde(rename = "folder")]
    _folder: Option<String>,
    script: Option<String>,
    delta_y: Option<f64>,
    label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    List,
    Open,
    Close,
    State,
    Navigate,
    Back,
    Forward,
    Reload,
    Click,
    Type,
    Select,
    Press,
    Scroll,
    Wait,
    Dialog,
    Upload,
    Download,
    Screenshot,
    Evaluate,
    Diagnostics,
    SignInOffer,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Open => "open",
            Self::Close => "close",
            Self::State => "state",
            Self::Navigate => "navigate",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Click => "click",
            Self::Type => "type",
            Self::Select => "select",
            Self::Press => "press",
            Self::Scroll => "scroll",
            Self::Wait => "wait",
            Self::Dialog => "dialog",
            Self::Upload => "upload",
            Self::Download => "download",
            Self::Screenshot => "screenshot",
            Self::Evaluate => "evaluate",
            Self::Diagnostics => "diagnostics",
            Self::SignInOffer => "sign_in_offer",
        }
    }

    fn while_dialog(self) -> bool {
        matches!(
            self,
            Self::Dialog | Self::Close | Self::Diagnostics | Self::Download
        )
    }

    fn while_loading(self) -> bool {
        matches!(
            self,
            Self::State
                | Self::Navigate
                | Self::Back
                | Self::Forward
                | Self::Reload
                | Self::Wait
                | Self::Dialog
                | Self::Screenshot
                | Self::Close
                | Self::Diagnostics
                | Self::Download
        )
    }
}

impl Request {
    fn validate(&self) -> Result<(), String> {
        if self.text.as_ref().is_some_and(|s| s.len() > MAX_TEXT)
            || self.script.as_ref().is_some_and(|s| s.len() > MAX_TEXT)
            || self
                .prompt_text
                .as_ref()
                .is_some_and(|s| s.len() > MAX_TEXT)
            || self.find.as_ref().is_some_and(|s| s.len() > 200)
            || self.value.as_ref().is_some_and(|s| s.len() > 1000)
            || self.key.as_ref().is_some_and(|s| s.len() > 32)
            || self
                .timeout_ms
                .is_some_and(|n| !n.is_finite() || !(0.0..=15000.0).contains(&n))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    None,
    /// The person has it until they hand it back or the turn ends.
    Person,
    /// They ended the browser for the turn.
    Stopped,
}

struct Control {
    id: String,
    token: String,
    hold: Hold,
    /// Given to the agent in the turn that runs.
    listed: bool,
    used: bool,
    /// Grows with each use: the chat's largest is the tab its card shows.
    last: u64,
    origin: Option<String>,
    opened: bool,
    chat: String,
    window: usize,
    tab: String,
    label: Option<String>,
    call: Option<Json>,
    hosted: bool,
}

impl Control {
    fn new(chat: &str, window: usize, tab: &str) -> Self {
        Self {
            id: random_id(),
            token: random_id(),
            hold: Hold::None,
            listed: true,
            used: false,
            last: 0,
            origin: None,
            opened: false,
            chat: chat.to_owned(),
            window,
            tab: tab.to_owned(),
            label: None,
            call: None,
            hosted: false,
        }
    }

    fn revoke(&mut self, hold: Hold) {
        self.hold = hold;
        self.token = random_id();
    }

    fn resume(&mut self) {
        self.hold = Hold::None;
        self.token = random_id();
    }

    fn release(&mut self) {
        self.hold = Hold::None;
        self.listed = false;
        self.used = false;
        self.label = None;
        self.call = None;
        self.token = random_id();
    }

    /// The person has the browser with this tab: the engine holds the chat for it.
    fn taken(&self) -> bool {
        self.used && self.hold == Hold::Person
    }

    fn check(&self, token: Option<&str>) -> Result<(), String> {
        match self.hold {
            Hold::None => {}
            Hold::Person => return Err(ZERON_BROWSER_TAKEN.into()),
            Hold::Stopped => return Err(STOPPED.into()),
        }
        if token != Some(self.token.as_str()) {
            return Err("Stale or missing control_token; list this task's tabs again.".into());
        }
        Ok(())
    }

    fn describe(&self, tab: &Json) -> Json {
        json!({
            "tab_id": self.id,
            "control_token": (self.hold == Hold::None).then_some(&self.token),
            "url": tab["url"],
            "title": tab["title"],
            "loading": tab["loading"].as_bool().unwrap_or(false),
            "selected": tab["selected"].as_bool().unwrap_or(false),
            "paused": self.hold != Hold::None,
        })
    }
}

/// What evaluate or a sign-in left in a tab's pages. WebKit may keep a page as it was, so Back and Forward
/// bring it back with that.
#[derive(Default)]
struct Marks {
    /// evaluate ran in the document that shows: its own answers can be forged from then on.
    scripted: bool,
    ever_scripted: bool,
    /// A sign-in was filled in, or may have been, in the document that shows.
    filled: bool,
    filled_at: Vec<String>,
    /// Where a filled page's form led: such an address may carry what was typed.
    sent_to: Vec<String>,
    /// The document that shows is one of those.
    sent: bool,
    /// The navigation under way is Back or Forward, or a filled page's form.
    back: bool,
    sending: bool,
}

impl Marks {
    fn script(&mut self) {
        (self.scripted, self.ever_scripted) = (true, true);
    }

    fn fill(&mut self, url: &str) {
        self.filled = true;
        self.filled_at.push(whole_page(url));
    }

    fn leaving(&mut self, kind: &str) {
        self.back = kind == "back_forward";
        self.sending = self.filled && kind.starts_with("form");
    }

    fn arrived(&mut self, url: &str) {
        let url = whole_page(url);
        let (back, sending) = (
            std::mem::take(&mut self.back),
            std::mem::take(&mut self.sending),
        );
        self.scripted = back && self.ever_scripted;
        self.filled = back && self.filled_at.contains(&url);
        self.sent = sending || self.sent_to.contains(&url);
        if sending {
            self.sent_to.push(url);
        }
    }

    /// The document that shows may have what was typed in its address.
    fn typed(&self) -> bool {
        self.filled || self.sent
    }

    /// `url` as the tab gives it: while it loads, that of the page to come.
    fn address(&self, url: &str, loading: bool) -> String {
        let typed = if loading { self.sending } else { self.typed() };
        if typed || self.sent_to.contains(&whole_page(url)) {
            bare(url)
        } else {
            url.to_owned()
        }
    }
}

fn whole_page(url: &str) -> String {
    url.split('#').next().unwrap_or_default().to_owned()
}

/// Without the query and the fragment, where a form may have put what was typed.
fn bare(url: &str) -> String {
    zeron_browser_safe_url(url)
        .filter(|_| url.starts_with("http"))
        .unwrap_or_else(|| url.to_owned())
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

const LIMIT: usize = 20;
const MAX_AGENT_TABS: usize = 10;
const MAX_DOWNLOADS: usize = 5;
const MAX_DOWNLOAD_TOTAL: u64 = 500 * 1024 * 1024;
const KEPT: usize = 50;
const DRAIN_WAIT: Duration = Duration::from_secs(4);
const WAIT_DEFAULT: f64 = 5000.0;
const WAIT_STEP: Duration = Duration::from_millis(250);
const QUIET_MS: u64 = 300;
const QUIET_BETWEEN_STEPS_MS: u64 = 100;
const SETTLE_LIMIT: Duration = Duration::from_millis(1500);
const SETTLE_LIMIT_BETWEEN_STEPS: Duration = Duration::from_millis(500);
const LOAD_LIMIT: Duration = Duration::from_secs(14);
const NAVIGATION_START: Duration = Duration::from_secs(1);

const STOPPED: &str =
    "The turn ended or was stopped before this browser call ran; nothing was sent.";

struct Asked {
    guard: Option<Guard>,
    windows: Vec<usize>,
    taken: Vec<usize>,
    answers: Vec<(usize, Json)>,
    expired: bool,
    waker: Option<Waker>,
    message: Value,
}

impl Asked {
    fn settle(&mut self) {
        if self.answers.len() == self.windows.len()
            && let Some(waker) = self.waker.take()
        {
            waker.wake();
        }
    }
}

type TabKey = (usize, String);

struct Followed<'a> {
    chat: &'a str,
    window: usize,
    tab: &'a str,
    grant: &'a ZeronBrowserGrant,
    guard: &'a Guard,
    called: std::time::Instant,
}

impl Followed<'_> {
    // No presence: a read must not move the agent's cursor again or play its click twice.
    fn read(&self, action: &str, snapshot: &str, bare: bool) -> Json {
        let body = json!({
            "action": action,
            "snapshot_id": snapshot,
            "origins": self.grant.origins,
            "bare": bare,
        });
        json!({ "op": "page", "chat": self.chat, "tab": self.tab, "request": body.to_string() })
    }
}

struct Leaving {
    mark: String,
    url: String,
}

enum Job {
    /// With the epoch it was asked in, and when the engine gives it up (epoch milliseconds).
    Call(Rpc, ZeronBrowserHostRequest, u64, Option<i64>),
    Drop(usize, Json),
}

#[derive(Default)]
struct Pane {
    windows: RefCell<Vec<Shared>>,
    presence: RefCell<Vec<Shared>>,
    ready: RefCell<Vec<usize>>,
    controls: RefCell<Vec<Control>>,
    /// Chats whose browser the person has, a tab in it or none yet.
    held: RefCell<HashSet<String>>,
    marks: RefCell<HashMap<TabKey, Marks>>,
    dialogs: RefCell<HashMap<TabKey, Json>>,
    failures: RefCell<HashMap<TabKey, VecDeque<Json>>>,
    popups: RefCell<HashMap<String, Vec<(usize, String, String)>>>,
    blocked_popups: RefCell<HashMap<String, (Vec<String>, usize)>>,
    choosers: RefCell<Vec<TabKey>>,
    downloads: RefCell<HashMap<TabKey, Vec<Json>>>,
    downloads_dropped: RefCell<HashMap<String, usize>>,
    download_seq: Cell<u64>,
    grants: RefCell<HashMap<String, Vec<String>>>,
    /// Each chat's calls to come, while one of its is served.
    lines: RefCell<HashMap<String, VecDeque<Job>>>,
    epochs: RefCell<HashMap<String, u64>>,
    seq: Cell<u64>,
    uses: Cell<u64>,
    /// What a `picture` op answered with, by its `seq`, until its call takes it.
    shots: RefCell<HashMap<u64, Arc<ImageData>>>,
    asked: RefCell<BTreeMap<u64, Asked>>,
    watch: RefCell<Option<(Watch, Listening)>>,
    listening: Cell<bool>,
}

thread_local! {
    static PANE: Rc<Pane> = Rc::new(Pane::default());
    /// What the person typed on a sign-in card, by its request, until the page's window takes it.
    static TYPED: RefCell<HashMap<String, String>> = RefCell::default();
}

pub fn hold_typed(request: &str, values: &Json) {
    TYPED.with(|typed| {
        typed
            .borrow_mut()
            .insert(request.to_owned(), values.to_string())
    });
}

pub fn drop_typed(request: &str) -> Option<String> {
    TYPED.with(|typed| typed.borrow_mut().remove(request))
}

/// The pane's own talk with this host. A plugin's script could hand over a tab or speak for a page in it.
struct Pipe<'a>(&'a ScriptHost);

impl Pipe<'_> {
    fn action(&self, name: &str, action: impl Fn(Value) + 'static) {
        self.0.action(name, move |arg| {
            if crate::plugins::preview::own_script() {
                action(arg);
            }
        });
    }

    fn function(&self, name: &str, function: impl Fn(Value) -> Value + 'static) {
        self.0.function(name, move |arg| {
            if crate::plugins::preview::own_script() {
                function(arg)
            } else {
                Value::Nil
            }
        });
    }
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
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
    // (Taking over and Stop stay open to every script.)
    let (open, host) = (host, Pipe(host));
    let me = pane.clone();
    cx.on_closed(move || me.window_closed(window));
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
    let (me, asking) = (pane.clone(), open.clone());
    host.function("browser_control.typed", move |arg| {
        // A plugin's script may call any host function; what the person typed is the app's own script's alone.
        if asking.calling_script().as_deref() != Some("app.luau") {
            return Value::Nil;
        }
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        let Some(values) = drop_typed(&field("card")) else {
            return Value::Nil;
        };
        let key = (window, field("tab"));
        let mut marks = me.marks.borrow_mut();
        marks.entry(key).or_default().fill(&field("url"));
        Value::from(values.as_str())
    });
    let me = pane.clone();
    host.function("browser_control.address", move |arg| {
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        let loading = arg.field("loading").is_some_and(Value::truthy);
        Value::from(
            me.address(window, &field("tab"), &field("url"), loading)
                .as_str(),
        )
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
        let picture = match arg.field("picture") {
            Some(Value::Image(picture)) => Some(picture.clone()),
            _ => None,
        };
        let answer = value_json(&arg);
        if let Some(seq) = answer["seq"].as_u64() {
            me.answer(seq, window, answer, picture);
        }
    });
    let me = pane.clone();
    open.action("browser_control.person", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.person(window, &tab);
    });
    let me = pane.clone();
    host.function("browser_control.held", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        Value::Bool(me.held(window, &tab))
    });
    let me = pane.clone();
    host.function("browser_control.room", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        Value::Bool(me.room(window, &tab))
    });
    let me = pane.clone();
    host.action("browser_control.popup_blocked", move |arg| {
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        me.popup_blocked(window, &field("tab"), &field("url"));
    });
    let me = pane.clone();
    host.action("browser_control.popup", move |arg| {
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        me.popup(window, &field("tab"), &field("new"), &field("url"));
    });
    let me = pane.clone();
    host.action("browser_control.dialog", move |arg| {
        let info = value_json(&arg);
        let tab = info["tab"].as_str().unwrap_or_default().to_owned();
        me.dialog_opened(window, &tab, info);
    });
    let me = pane.clone();
    host.action("browser_control.dialog_closed", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.dialogs.borrow_mut().remove(&(window, tab));
    });
    let me = pane.clone();
    host.action("browser_control.nav_failed", move |arg| {
        let info = value_json(&arg);
        let tab = info["tab"].as_str().unwrap_or_default().to_owned();
        let failure = json!({
            "url": clip(info["url"].as_str().unwrap_or_default(), 500),
            "status": 0,
            "error": clip(info["error"].as_str().unwrap_or("navigation failed"), 300),
            "kind": "navigation",
        });
        let mut failures = me.failures.borrow_mut();
        let list = failures.entry((window, tab)).or_default();
        if list.len() >= KEPT {
            list.pop_front();
        }
        list.push_back(failure);
    });
    let me = pane.clone();
    host.action("browser_control.chooser", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        let key = (window, tab);
        let mut choosers = me.choosers.borrow_mut();
        if !choosers.contains(&key) {
            choosers.push(key);
        }
    });
    let me = pane.clone();
    host.action("browser_control.download", move |arg| {
        let info = value_json(&arg);
        let tab = info["tab"].as_str().unwrap_or_default().to_owned();
        me.downloaded(window, &tab, info);
    });
    let me = pane.clone();
    host.function("browser_control.download_room", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        let size = arg.field("size").and_then(|size| match size {
            Value::Num(n) => Some(n.max(0.0) as u64),
            _ => None,
        });
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        me.download_room(
            window,
            &tab,
            size,
            &field("url"),
            &field("final"),
            &field("page"),
        )
        .map_or(Value::Nil, |why| Value::from(why.as_str()))
    });
    let me = pane.clone();
    host.action("browser_control.resume", move |arg| {
        if crate::plugins::preview::refuse_aloud("control.hold") {
            return;
        }
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.gave_back(window, &tab);
    });
    let me = pane.clone();
    open.action("browser_control.stop", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.person_stops(window, &tab);
    });
    let me = pane.clone();
    host.action("browser_control.leaving", move |arg| {
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        if let Some(marks) = me.marks.borrow_mut().get_mut(&(window, field("tab"))) {
            marks.leaving(&field("kind"));
        }
    });
    let me = pane.clone();
    host.action("browser_control.moved", move |arg| {
        let field = |name: &str| arg.field(name).map(crate::auth::text).unwrap_or_default();
        me.moved(window, &field("tab"), &field("url"));
    });
    let me = pane.clone();
    host.action("browser_control.closed", move |arg| {
        let tab = arg.field("tab").map(crate::auth::text).unwrap_or_default();
        me.closed(window, &tab);
    });
}

pub(crate) fn report(chat: &str, report: ControlReport) {
    if let Some(rpc) = engine::get().current() {
        let params = ReportControlParams {
            chat_id: chat.to_owned(),
            report,
        };
        drop(rpc.call("ReportControl", json!(params)));
    }
}

fn watch(rpc: &Rpc, backoff: Duration) {
    // The rows from before the engine went may still say a chat works.
    let listening = lists::listen(rpc, "WatchSessions", |frame| {
        if frame.changes.is_none() {
            PANE.with(|pane| pane.drop_idle());
        }
    });
    let (heard, again) = (rpc.clone(), rpc.clone());
    let watch = rpc.watch_ending(
        "WatchZeronBrowserHost",
        json!({}),
        move |item| {
            if let Ok(hold) = serde_json::from_value::<HoldControlParams>(item.clone()) {
                PANE.with(|pane| pane.hold(&hold.chat_id, hold.held));
                return;
            }
            let not_after = item["notAfterMs"].as_i64();
            if let Ok(request) = serde_json::from_value::<ZeronBrowserHostRequest>(item) {
                PANE.with(|pane| pane.heard(heard.clone(), request, not_after));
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
    PANE.with(|pane| *pane.watch.borrow_mut() = Some((watch, listening)));
}

/// One chat's calls, served in the order they came. It runs in a task of a window's: closed in the middle
/// of a call, it must not keep the chat's next ones waiting.
struct Line {
    pane: Rc<Pane>,
    chat: String,
}

impl Line {
    fn next(&self) -> Option<Job> {
        self.pane
            .lines
            .borrow_mut()
            .get_mut(&self.chat)?
            .pop_front()
    }

    async fn serve(self) {
        while let Some(job) = self.next() {
            match job {
                Job::Call(rpc, request, epoch, not_after) => {
                    let late = not_after.is_some_and(|at| now_ms() > at);
                    let (result, picture) = if late {
                        (failure(STOPPED, Json::Null), None)
                    } else {
                        self.pane.serve(&request, epoch).await
                    };
                    let mut reply = json!({ "id": request.id, "result": result });
                    if let Some(picture) = picture {
                        reply["picture"] = json!(picture);
                    }
                    drop(rpc.call("RespondZeronBrowser", reply));
                }
                Job::Drop(window, message) => {
                    self.pane.ask(vec![window], message, EXEC_WAIT, None).await;
                }
            }
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.pane.lines.borrow_mut().remove(&self.chat);
    }
}

/// An ask whose window closed under it is waited for by nobody.
struct Waiting(Rc<Pane>, u64);

impl Drop for Waiting {
    fn drop(&mut self) {
        if self.0.asked.borrow_mut().remove(&self.1).is_some() {
            self.0.shots.borrow_mut().remove(&self.1);
        }
    }
}

impl Pane {
    fn heard(self: &Rc<Self>, rpc: Rpc, request: ZeronBrowserHostRequest, not_after: Option<i64>) {
        match request.kind {
            ZeronBrowserHostKind::Revoke => self.end(&request.chat_id, true),
            ZeronBrowserHostKind::Release => self.end(&request.chat_id, false),
            ZeronBrowserHostKind::Call | ZeronBrowserHostKind::Fill => {
                let chat = request.chat_id.clone();
                let epoch = self.epoch(&chat);
                self.run(&chat, Job::Call(rpc, request, epoch, not_after));
            }
        }
    }

    fn end(self: &Rc<Self>, chat: &str, revoke: bool) {
        self.drop_hosted(chat);
        if revoke {
            self.stop(chat, |c| {
                if c.used {
                    c.revoke(Hold::Stopped);
                }
            });
        } else {
            self.stop(chat, Control::release);
        }
    }

    fn run(self: &Rc<Self>, chat: &str, job: Job) {
        if let Some(line) = self.line(chat, job) {
            engine::get().spawn(line.serve());
        }
    }

    /// The chat's line with `job` in it, to be served; none while it is being served.
    fn line(self: &Rc<Self>, chat: &str, job: Job) -> Option<Line> {
        let mut lines = self.lines.borrow_mut();
        if let Some(line) = lines.get_mut(chat) {
            line.push_back(job);
            return None;
        }
        lines.insert(chat.to_owned(), VecDeque::from([job]));
        Some(Line {
            pane: self.clone(),
            chat: chat.to_owned(),
        })
    }

    fn window_closed(&self, window: usize) {
        self.ready.borrow_mut().retain(|w| *w != window);
        for asked in self.asked.borrow_mut().values_mut() {
            asked.windows.retain(|w| *w != window);
            asked.answers.retain(|(w, _)| *w != window);
            asked.settle();
        }
        self.forget(|c| c.window == window);
        self.publish();
    }

    /// The person used the page: the tab is theirs, and with it every tab the agent uses in this turn.
    fn person(&self, window: usize, tab: &str) {
        let taken = {
            let mut controls = self.controls.borrow_mut();
            let Some(control) = controls
                .iter_mut()
                .find(|c| c.window == window && c.tab == tab && c.listed && c.hold == Hold::None)
            else {
                return;
            };
            control.revoke(Hold::Person);
            control.used.then(|| control.chat.clone())
        };
        self.drop_downloads(|key| key.0 == window && key.1 == tab);
        match taken {
            Some(chat) => {
                self.hold(&chat, true);
                report(&chat, ControlReport::Took);
            }
            None => self.publish(),
        }
    }

    /// Whoever says it, here or elsewhere in the app: the person has the chat's tabs, or the agent does.
    fn hold(&self, chat: &str, held: bool) {
        if held {
            self.held.borrow_mut().insert(chat.to_owned());
        } else {
            self.held.borrow_mut().remove(chat);
        }
        for control in self.controls.borrow_mut().iter_mut() {
            if control.chat == chat && control.used {
                match (held, control.hold) {
                    (true, Hold::None) => control.revoke(Hold::Person),
                    (false, Hold::Person) => control.resume(),
                    _ => {}
                }
            }
        }
        self.publish();
    }

    fn gave_back(&self, window: usize, tab: &str) {
        let given = {
            let mut controls = self.controls.borrow_mut();
            let Some(control) = controls
                .iter_mut()
                .find(|c| c.window == window && c.tab == tab && c.hold == Hold::Person)
            else {
                return;
            };
            control.resume();
            control.used.then(|| control.chat.clone())
        };
        match given {
            Some(chat) => {
                self.hold(&chat, false);
                report(&chat, ControlReport::GaveBack);
            }
            None => self.publish(),
        }
    }

    /// Ends the browser for the turn; the turn goes on.
    fn person_stops(self: &Rc<Self>, window: usize, tab: &str) {
        let Some(chat) = self.chat_of(window, tab) else {
            return;
        };
        self.end(&chat, true);
        if let Some(rpc) = engine::get().current() {
            drop(rpc.call("StopControl", json!({ "chatId": chat })));
        }
    }

    fn address(&self, window: usize, tab: &str, url: &str, loading: bool) -> String {
        let marks = self.marks.borrow();
        marks
            .get(&(window, tab.to_owned()))
            .map_or_else(|| url.to_owned(), |marks| marks.address(url, loading))
    }

    /// `tab` as the agent may read it.
    fn told(&self, window: usize, tab: &Json) -> Json {
        let mut told = tab.clone();
        if let Some(url) = tab["url"].as_str() {
            let id = tab["tab"].as_str().unwrap_or_default();
            let loading = tab["loading"].as_bool().unwrap_or(false);
            told["url"] = json!(self.address(window, id, url, loading));
            // (The page's script hides what was typed in a title it reads; this one comes from the view.)
            if self.typed(window, id) {
                told["title"] = Json::Null;
            }
        }
        told
    }

    fn typed(&self, window: usize, tab: &str) -> bool {
        let marks = self.marks.borrow();
        marks
            .get(&(window, tab.to_owned()))
            .is_some_and(Marks::typed)
    }

    fn moved(&self, window: usize, tab: &str, url: &str) {
        if let Some(marks) = self.marks.borrow_mut().get_mut(&(window, tab.to_owned())) {
            marks.arrived(url);
        }
        let origin = web_origin(url);
        let moved = self
            .controls
            .borrow_mut()
            .iter_mut()
            .find(|c| c.window == window && c.tab == tab && c.origin != origin)
            .and_then(|control| {
                control.origin.clone_from(&origin);
                control
                    .used
                    .then(|| (control.chat.clone(), control.id.clone()))
            });
        if let Some((chat, tab)) = moved {
            report(&chat, ControlReport::Moved { tab, origin });
        }
    }

    fn closed(&self, window: usize, tab: &str) {
        self.forget(|c| c.window == window && c.tab == tab);
        self.marks.borrow_mut().remove(&(window, tab.to_owned()));
        self.dialogs.borrow_mut().remove(&(window, tab.to_owned()));
        self.publish();
    }

    /// Tabs that are gone.
    fn forget(&self, gone: impl Fn(&Control) -> bool) {
        let mut closed = Vec::new();
        let mut freed = Vec::new();
        self.controls.borrow_mut().retain(|control| {
            let gone = gone(control);
            if gone && control.used {
                closed.push((control.chat.clone(), control.id.clone()));
            }
            if gone && control.taken() && !freed.contains(&control.chat) {
                freed.push(control.chat.clone());
            }
            !gone
        });
        let controls = self.controls.borrow();
        freed.retain(|chat| !controls.iter().any(|c| c.chat == *chat && c.taken()));
        self.drop_downloads(|(window, tab)| {
            !controls
                .iter()
                .any(|control| control.window == *window && &control.tab == tab)
        });
        for (chat, tab) in closed {
            report(&chat, ControlReport::Closed { tab });
        }
        // Nothing of theirs is left to hand back.
        for chat in freed {
            self.held.borrow_mut().remove(&chat);
            report(&chat, ControlReport::GaveBack);
        }
    }

    /// The agent uses the tab now.
    fn uses(&self, control: &mut Control) {
        self.uses.set(self.uses.get() + 1);
        control.used = true;
        control.last = self.uses.get();
    }

    fn publish(&self) {
        let presence = self.presence.borrow();
        let controls = self.controls.borrow();
        let newest = |chat: &str| {
            let of = controls.iter().filter(|c| c.chat == chat);
            of.map(|c| c.last).max().unwrap_or_default()
        };
        for (window, shared) in presence.iter().enumerate() {
            let mut tabs = serde_json::Map::new();
            for control in controls.iter().filter(|c| c.window == window) {
                tabs.insert(
                    control.tab.clone(),
                    json!({
                        "chat": control.chat,
                        "held": control.used && control.hold == Hold::None,
                        "paused": control.hold == Hold::Person,
                        "stopped": control.used && control.hold == Hold::Stopped,
                        "current": control.last > 0 && control.last == newest(&control.chat),
                        "opened": control.opened,
                        "label": control.label,
                    }),
                );
            }
            shared.set(json_value(&Json::Object(tabs)));
        }
    }

    /// Of the chat's tabs in another chat's panel, those its agent opened; one the person opened stays, and stays the chat's.
    fn drop_hosted(self: &Rc<Self>, chat: &str) {
        let mut gone: Vec<(TabKey, bool)> = Vec::new();
        self.controls.borrow_mut().retain(|c| {
            let drops = c.chat == chat && c.hosted && c.opened;
            if drops {
                gone.push(((c.window, c.tab.clone()), c.hold == Hold::Person));
            }
            !drops
        });
        self.popups.borrow_mut().remove(chat);
        self.blocked_popups.borrow_mut().remove(chat);
        if gone.is_empty() {
            return;
        }
        let dropped = |key: &TabKey| gone.iter().any(|(k, _)| k == key);
        self.dialogs.borrow_mut().retain(|key, _| !dropped(key));
        self.failures.borrow_mut().retain(|key, _| !dropped(key));
        self.choosers.borrow_mut().retain(|key| !dropped(key));
        self.drop_downloads(dropped);
        self.publish();
        let mut windows: Vec<usize> = gone.iter().map(|((window, _), _)| *window).collect();
        windows.sort_unstable();
        windows.dedup();
        for window in windows {
            let tabs = |paused: bool| -> Vec<&str> {
                gone.iter()
                    .filter(|((w, _), p)| *w == window && *p == paused)
                    .map(|((_, tab), _)| tab.as_str())
                    .collect()
            };
            let message =
                json!({ "op": "drop", "chat": chat, "close": tabs(false), "hand": tabs(true) });
            self.run(chat, Job::Drop(window, message));
        }
    }

    fn drop_idle(self: &Rc<Self>) {
        let mut chats: Vec<String> = self
            .controls
            .borrow()
            .iter()
            .filter(|c| c.hosted || c.used || c.hold != Hold::None)
            .map(|c| c.chat.clone())
            .chain(self.held.borrow().iter().cloned())
            .collect();
        chats.sort_unstable();
        chats.dedup();
        for chat in chats {
            let running = crate::sessions::with_chats(|_, live, _| {
                live(&chat).is_some_and(|s| {
                    s.waiting.is_some()
                        || matches!(
                            s.status,
                            zeron_proto::SessionStatus::Working
                                | zeron_proto::SessionStatus::AwaitingInput
                        )
                })
            });
            if !running {
                self.end(&chat, false);
            }
        }
    }

    fn epoch(&self, chat: &str) -> u64 {
        self.epochs.borrow().get(chat).copied().unwrap_or_default()
    }

    fn stop(&self, chat: &str, mut change: impl FnMut(&mut Control)) {
        *self.epochs.borrow_mut().entry(chat.to_owned()).or_default() += 1;
        let mut tabs = Vec::new();
        for control in self.controls.borrow_mut().iter_mut() {
            if control.chat == chat {
                change(control);
                tabs.push((control.window, control.tab.clone()));
            }
        }
        self.drop_downloads(|key| tabs.contains(key));
        self.downloads_dropped.borrow_mut().remove(chat);
        self.grants.borrow_mut().remove(chat);
        self.held.borrow_mut().remove(chat);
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
        let Some((window, tab, token)) = guard.control.as_ref() else {
            let held = self.held.borrow().contains(&guard.chat);
            return held.then(|| ZERON_BROWSER_TAKEN.to_owned());
        };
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
            control.label = Some(computer_action_label(
                BROWSER_TOOL,
                Some(&args),
                None,
                false,
            ));
            Ok(true)
        });
        if renamed == Ok(true) {
            self.publish();
        }
    }

    fn answer(&self, seq: u64, window: usize, answer: Json, picture: Option<Arc<ImageData>>) {
        let mut asked = self.asked.borrow_mut();
        let Some(asked) = asked.get_mut(&seq) else {
            return;
        };
        if !asked.taken.contains(&window) || asked.answers.iter().any(|(w, _)| *w == window) {
            return;
        }
        asked.answers.push((window, answer));
        if let Some(picture) = picture {
            self.shots.borrow_mut().insert(seq, picture);
        }
        asked.settle();
    }

    /// Gives the window's script all it has not taken yet: two chats may each have asked it something.
    fn post(&self, window: usize) {
        let asked = self.asked.borrow();
        let due: Vec<Value> = asked
            .values()
            .filter(|a| !a.expired && a.windows.contains(&window) && !a.taken.contains(&window))
            .map(|a| a.message.clone())
            .collect();
        drop(asked);
        if let Some(shared) = self.windows.borrow().get(window) {
            shared.set(Value::List(due.into()));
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
        let mut message = message;
        message["seq"] = json!(seq);
        self.asked.borrow_mut().insert(
            seq,
            Asked {
                guard,
                windows: windows.clone(),
                taken: Vec::new(),
                answers: Vec::new(),
                expired: false,
                waker: None,
                message: json_value(&message),
            },
        );
        let _waiting = Waiting(self.clone(), seq);
        for &window in &windows {
            self.post(window);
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
        let answers = std::future::poll_fn(|cx| {
            let mut all = self.asked.borrow_mut();
            let Some(asked) = all.get_mut(&seq) else {
                return Poll::Ready(Vec::new());
            };
            if asked.expired || asked.answers.len() == asked.windows.len() {
                return Poll::Ready(all.remove(&seq).map(|a| a.answers).unwrap_or_default());
            }
            asked.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await;
        for window in windows {
            self.post(window);
        }
        answers
    }

    async fn serve(
        self: &Rc<Self>,
        call: &ZeronBrowserHostRequest,
        epoch: u64,
    ) -> (CuaToolResult, Option<String>) {
        if call.kind == ZeronBrowserHostKind::Fill {
            let outcome = self.fill(call, epoch).await;
            return (success(json!({ "outcome": outcome })), None);
        }
        let done = self.dispatch(call, epoch).await;
        let (Ok(seen) | Err((_, seen))) = &done;
        let picture = if pictured(&call.args, seen) {
            self.picture(call, epoch).await
        } else {
            None
        };
        let result = match done {
            Ok(value) => success(value),
            Err((error, extra)) => failure(&error, extra),
        };
        (result, picture)
    }

    /// The word for how a sign-in's fill went. What the person typed is taken by the page's own window.
    async fn fill(self: &Rc<Self>, call: &ZeronBrowserHostRequest, epoch: u64) -> String {
        let (chat, args) = (call.chat_id.as_str(), &call.args);
        let probe = json!({ "op": "probe", "chat": chat, "hosts": [] });
        let ready = self.ready.borrow().clone();
        let seen = self.ask(ready, probe, PROBE_WAIT, None).await;
        let Some((window, tab)) = self.owned(chat, args["tab_id"].as_str(), &seen) else {
            return "gone".into();
        };
        // The page can forge what it says of itself, not the address its tab has.
        if web_origin(tab["url"].as_str().unwrap_or_default()).as_deref() != args["origin"].as_str()
        {
            return "moved".into();
        }
        let tab = tab["tab"].as_str().unwrap_or_default().to_owned();
        let token = args["control_token"].as_str().map(str::to_owned);
        let guard = Guard {
            chat: chat.to_owned(),
            epoch,
            control: Some((window, tab.clone(), token)),
        };
        if self.refusal(&guard).is_some() {
            return "gone".into();
        }
        let key = (window, tab.clone());
        if self.dialogs.borrow().contains_key(&key) {
            return "gone".into();
        }
        if self.marks.borrow().get(&key).is_some_and(|m| m.scripted) {
            return "scripted".into();
        }
        let page = |action: &str| {
            json!({ "action": action, "offer": args["offer"], "origin": args["origin"], "origins": call.grant.origins })
                .to_string()
        };
        let message = json!({
            "op": "fill", "chat": chat, "tab": tab, "card": args["request"],
            "check": page("fill_check"), "fill": page("fill"),
        });
        match self.exec(window, message, guard, EXEC_WAIT).await {
            Ok(answer) => answer["outcome"].as_str().unwrap_or("unknown").to_owned(),
            Err(_) => "unknown".into(),
        }
    }

    /// The page the step left, for the person: masked and checked as the agent's own screenshots are.
    async fn picture(
        self: &Rc<Self>,
        call: &ZeronBrowserHostRequest,
        epoch: u64,
    ) -> Option<String> {
        let (chat, grant) = (call.chat_id.as_str(), &call.grant);
        let (window, tab, token) = {
            let controls = self.controls.borrow();
            let shown = controls
                .iter()
                .filter(|c| c.chat == chat && c.used && c.hold == Hold::None)
                .max_by_key(|c| c.last)?;
            (shown.window, shown.tab.clone(), shown.token.clone())
        };
        if self.dialogs.borrow().contains_key(&(window, tab.clone())) {
            return None;
        }
        let bare = self.typed(window, &tab);
        let page = |action: &str| {
            json!({ "action": action, "snapshot_id": "", "origins": grant.origins, "bare": bare })
                .to_string()
        };
        let message = json!({
            "op": "picture", "chat": chat, "tab": tab,
            "mask": page("mask"), "unmask": page("unmask"),
        });
        let guard = Guard {
            chat: chat.to_owned(),
            epoch,
            control: Some((window, tab, Some(token))),
        };
        let answer = self.exec(window, message, guard, PICTURE_WAIT).await.ok()?;
        let picture = self.shots.borrow_mut().remove(&answer["seq"].as_u64()?)?;
        if !matches!(shown_origin(&answer, grant), Ok(None)) {
            return None;
        }
        off_thread(move || jpeg(&picture)).await.flatten()
    }

    fn held(&self, window: usize, tab: &str) -> bool {
        self.controls
            .borrow()
            .iter()
            .any(|c| c.window == window && c.tab == tab && c.used && c.hold == Hold::None)
    }

    fn chat_of(&self, window: usize, tab: &str) -> Option<String> {
        self.controls
            .borrow()
            .iter()
            .find(|c| c.window == window && c.tab == tab)
            .map(|c| c.chat.clone())
    }

    fn agent_tabs(&self, chat: &str) -> usize {
        self.controls
            .borrow()
            .iter()
            .filter(|c| c.chat == chat && c.opened)
            .count()
    }

    fn room(&self, window: usize, tab: &str) -> bool {
        self.chat_of(window, tab)
            .is_some_and(|chat| self.agent_tabs(&chat) < MAX_AGENT_TABS)
    }

    fn chat_downloads(&self, chat: &str) -> (usize, u64) {
        let downloads = self.downloads.borrow();
        let mut count = 0;
        let mut bytes = 0;
        for (key, list) in downloads.iter() {
            if self.chat_of(key.0, &key.1).as_deref() != Some(chat) {
                continue;
            }
            for one in list {
                let unclaimed = one["claimed"] != json!(true);
                match one["phase"].as_str() {
                    Some("saving") if unclaimed => count += 1,
                    Some("saved") if unclaimed => {
                        count += 1;
                        bytes += one["bytes"].as_u64().unwrap_or_default();
                    }
                    _ => {}
                }
            }
        }
        (count, bytes)
    }

    fn download_room(
        &self,
        window: usize,
        tab: &str,
        size: Option<u64>,
        url: &str,
        final_url: &str,
        page: &str,
    ) -> Option<String> {
        let chat = self.chat_of(window, tab)?;
        let grant = ZeronBrowserGrant {
            origins: self.grants.borrow().get(&chat).cloned().unwrap_or_default(),
            ..Default::default()
        };
        for url in std::iter::once(url).chain(Some(final_url).filter(|url| !url.is_empty())) {
            let origin = web_origin(url.strip_prefix("blob:").unwrap_or(url))
                .or_else(|| url.starts_with("data:").then(|| web_origin(page)).flatten());
            let Some(origin) = origin else {
                return Some(
                    "it did not come from an http or https page, so it was not saved".into(),
                );
            };
            if !grant.allows(&origin) {
                return Some(format!("{ORIGIN_MARK}{origin}"));
            }
        }
        let (count, bytes) = self.chat_downloads(&chat);
        if count >= MAX_DOWNLOADS {
            return Some(format!(
                "this chat already holds {MAX_DOWNLOADS} downloads it has not claimed; claim them with action download first"
            ));
        }
        if bytes + size.unwrap_or_default() > MAX_DOWNLOAD_TOTAL {
            return Some("this chat's unclaimed downloads would pass 500 MB; claim them with action download first".into());
        }
        None
    }

    fn downloaded(&self, window: usize, tab: &str, mut info: Json) {
        let key = (window, tab.to_owned());
        let path = info["path"].as_str().map(std::path::PathBuf::from);
        let known = self
            .downloads
            .borrow()
            .get(&key)
            .is_some_and(|list| list.iter().any(|one| one["id"] == info["id"]));
        if info["phase"] == "saved" {
            let Some(path) = path else { return };
            if !known {
                let _ = std::fs::remove_file(&path);
                return;
            }
            let bytes = std::fs::metadata(&path)
                .map(|meta| meta.len())
                .unwrap_or_default();
            info["bytes"] = json!(bytes);
            let chat = self.chat_of(window, tab).unwrap_or_default();
            let (_, held) = self.chat_downloads(&chat);
            if held + bytes > MAX_DOWNLOAD_TOTAL {
                let _ = std::fs::remove_file(&path);
                info["phase"] = json!("failed");
                info["path"] = Json::Null;
                info["why"] =
                    json!("this chat's unclaimed downloads would pass 500 MB, so it was removed");
            }
        }
        if let Some(origin) = info["why"]
            .as_str()
            .and_then(|why| why.strip_prefix(ORIGIN_MARK))
            .map(str::to_owned)
        {
            info["phase"] = json!("needs_origin");
            info["why"] = json!(format!(
                "it came from {origin}, which this chat had not allowed, so it was not saved"
            ));
            info["origin"] = json!(origin);
        }
        let chat = self.chat_of(window, tab);
        {
            let mut downloads = self.downloads.borrow_mut();
            let list = downloads.entry(key).or_default();
            match list.iter_mut().find(|one| one["id"] == info["id"]) {
                Some(one) => {
                    info["n"] = one["n"].clone();
                    *one = info;
                }
                None => {
                    let n = self.download_seq.get() + 1;
                    self.download_seq.set(n);
                    info["n"] = json!(n);
                    list.push(info);
                }
            }
        }
        if let Some(chat) = chat {
            self.cap_failed(&chat);
        }
    }

    fn cap_failed(&self, chat: &str) {
        let failed = |one: &Json| matches!(one["phase"].as_str(), Some("failed" | "needs_origin"));
        let mut downloads = self.downloads.borrow_mut();
        let mut count = 0;
        let mut oldest: Option<(TabKey, u64)> = None;
        for (key, list) in downloads.iter() {
            if self.chat_of(key.0, &key.1).as_deref() != Some(chat) {
                continue;
            }
            for one in list.iter().filter(|one| failed(one)) {
                count += 1;
                let n = one["n"].as_u64().unwrap_or_default();
                if oldest.as_ref().is_none_or(|(_, least)| n < *least) {
                    oldest = Some((key.clone(), n));
                }
            }
        }
        let Some((key, n)) = oldest.filter(|_| count > LIMIT) else {
            return;
        };
        if let Some(list) = downloads.get_mut(&key) {
            list.retain(|one| !(failed(one) && one["n"].as_u64() == Some(n)));
        }
        *self
            .downloads_dropped
            .borrow_mut()
            .entry(chat.to_owned())
            .or_default() += 1;
    }

    fn drop_downloads(&self, gone: impl Fn(&TabKey) -> bool) {
        let mut downloads = self.downloads.borrow_mut();
        downloads.retain(|key, list| {
            if !gone(key) {
                return true;
            }
            for one in list.iter() {
                if let Some(path) = one["path"].as_str() {
                    let _ = std::fs::remove_file(path);
                }
            }
            false
        });
    }

    fn popup_blocked(&self, window: usize, from: &str, url: &str) {
        if let Some(chat) = self.chat_of(window, from) {
            let mut blocked = self.blocked_popups.borrow_mut();
            let (urls, more) = blocked.entry(chat).or_default();
            if urls.len() < LIMIT {
                urls.extend(zeron_browser_safe_url(url));
            } else {
                *more += 1;
            }
        }
    }

    fn popup(&self, window: usize, from: &str, new: &str, url: &str) {
        let chat = {
            let mut controls = self.controls.borrow_mut();
            let Some((chat, hosted)) = controls
                .iter()
                .find(|c| c.window == window && c.tab == from)
                .map(|c| (c.chat.clone(), c.hosted))
            else {
                return;
            };
            let mut control = Control::new(&chat, window, new);
            control.opened = true;
            // (Not the tab the card shows yet: the agent has not turned to it.)
            control.used = true;
            control.hosted = hosted;
            controls.push(control);
            chat
        };
        {
            let mut marks = self.marks.borrow_mut();
            let opener = marks.get_mut(&(window, from.to_owned()));
            if opener.is_some_and(|marks| std::mem::take(&mut marks.sending)) {
                let opened = marks.entry((window, new.to_owned())).or_default();
                opened.sent_to.push(whole_page(url));
            }
        }
        self.popups.borrow_mut().entry(chat).or_default().push((
            window,
            new.to_owned(),
            zeron_browser_safe_url(url).unwrap_or_default(),
        ));
    }

    fn dialog_opened(&self, window: usize, tab: &str, info: Json) {
        let mut pending = json!({ "kind": info["kind"], "origin": info["origin"] });
        if self.typed(window, tab) {
            pending["note"] = json!(
                "The person signed in on this page, so its text is hidden. Ask them what it says before you answer it with action dialog."
            );
        } else {
            pending["message"] = json!(clip(info["message"].as_str().unwrap_or_default(), 2000));
            pending["default_text"] = info["default_text"].clone();
        }
        self.dialogs
            .borrow_mut()
            .insert((window, tab.to_owned()), pending);
        let mut asked = self.asked.borrow_mut();
        for asked in asked.values_mut() {
            let ours = asked.guard.as_ref().is_some_and(|guard| {
                guard
                    .control
                    .as_ref()
                    .is_some_and(|(w, t, _)| *w == window && t == tab)
            });
            if ours
                && asked.taken.contains(&window)
                && !asked.answers.iter().any(|(w, _)| *w == window)
            {
                asked.answers.push((
                    window,
                    json!({ "value": json!({ "effect": "dispatched", "dialog_opened": true }).to_string() }),
                ));
                if let Some(waker) = asked.waker.take() {
                    waker.wake();
                }
            }
        }
    }

    async fn dispatch(
        self: &Rc<Self>,
        call: &ZeronBrowserHostRequest,
        epoch: u64,
    ) -> Result<Json, (String, Json)> {
        let request: Request = serde_json::from_value(call.args.clone())
            .map_err(|error| plain(format!("Invalid browser request: {error}")))?;
        request.validate().map_err(plain)?;
        let chat = call.chat_id.as_str();
        if chat.is_empty() {
            return Err(plain("A live task identity is required."));
        }
        let grant = &call.grant;
        self.current(chat, epoch).map_err(plain)?;
        self.grants
            .borrow_mut()
            .insert(chat.to_owned(), grant.origins.clone());
        if request.action == Action::Evaluate && !grant.developer {
            return Err(plain(
                "evaluate needs Settings > Browser and computer > Developer access.",
            ));
        }
        let all = self.ready.borrow().clone();
        let seen = self
            .ask(
                all,
                json!({ "op": "probe", "chat": chat, "hosts": grant.hosts }),
                PROBE_WAIT,
                None,
            )
            .await;
        self.current(chat, epoch).map_err(plain)?;
        self.forget_closed(chat, &seen);
        match request.action {
            Action::List => {
                let mut tabs = Vec::new();
                for (window, answer) in &seen {
                    for tab in answer["tabs"].as_array().into_iter().flatten() {
                        tabs.push(shown(self.describe(chat, *window, tab), grant));
                    }
                }
                self.popups.borrow_mut().remove(chat);
                Ok(json!({ "tabs": tabs }))
            }
            Action::Open => {
                let url = request.url.as_deref().unwrap_or_default();
                let origin =
                    web_origin(url).ok_or_else(|| plain("open takes an http or https URL."))?;
                if !grant.allows(&origin) {
                    return Ok(needs("origin", &origin, url));
                }
                if self.agent_tabs(chat) >= MAX_AGENT_TABS {
                    return Err(plain(
                        "This chat already has 10 agent tabs; close one with action close first.",
                    ));
                }
                let Some((window, host)) = pick(&seen, &grant.hosts) else {
                    return Err(plain(
                        "Open this chat, or the chat that delegated it, in exactly one Zeron window before it opens a browser tab.",
                    ));
                };
                let guard = Guard {
                    chat: chat.to_owned(),
                    epoch,
                    control: None,
                };
                let opened = self
                    .exec(
                        window,
                        json!({ "op": "open", "chat": chat, "url": url, "host": host }),
                        guard,
                        EXEC_WAIT,
                    )
                    .await
                    .map_err(plain)?;
                let tab = opened["tab"].clone();
                if self.current(chat, epoch).is_err() {
                    let message =
                        json!({ "op": "drop", "chat": chat, "close": [tab["tab"]], "hand": [] });
                    self.run(chat, Job::Drop(window, message));
                    return Err(plain(STOPPED));
                }
                let mut described = self.describe(chat, window, &tab);
                self.with_control(window, &tab["tab"], |control| {
                    control.opened = true;
                    self.uses(control);
                    Ok(())
                })
                .map_err(plain)?;
                self.publish();
                let guard = Guard {
                    chat: chat.to_owned(),
                    epoch,
                    control: Some((
                        window,
                        tab["tab"].as_str().unwrap_or_default().to_owned(),
                        described["control_token"].as_str().map(str::to_owned),
                    )),
                };
                let at = Followed {
                    chat,
                    window,
                    tab: tab["tab"].as_str().unwrap_or_default(),
                    grant,
                    guard: &guard,
                    called: std::time::Instant::now(),
                };
                if let Some(changes) = self.follow(&at, None).await {
                    described["loading"] = json!(false);
                    described["changes"] = changes;
                }
                described["new_tabs"] = json!(self.new_tabs(chat, grant));
                Ok(described)
            }
            _ => {
                self.act(chat, epoch, &request, grant, &seen, &call.args)
                    .await
            }
        }
    }

    async fn act(
        self: &Rc<Self>,
        chat: &str,
        epoch: u64,
        request: &Request,
        grant: &ZeronBrowserGrant,
        seen: &[(usize, Json)],
        args: &Json,
    ) -> Result<Json, (String, Json)> {
        let called = std::time::Instant::now();
        let (window, tab) = self
            .owned(chat, request.tab_id.as_deref(), seen)
            .ok_or_else(|| {
                plain("Tab does not belong to this task or was closed. List this task's tabs.")
            })?;
        let tab_id = tab["tab"].as_str().unwrap_or_default().to_owned();
        self.with_control(window, &tab["tab"], |control| {
            if control.hold == Hold::Person {
                // The engine holds the chat for this tab from here on: giving it back must reach both.
                control.used = true;
                self.held.borrow_mut().insert(chat.to_owned());
            }
            control.check(request.control_token.as_deref())
        })
        .map_err(plain)?;
        let url = tab["url"].as_str().unwrap_or_default();
        let leaving = match request.action {
            Action::Close | Action::Back | Action::Navigate => true,
            Action::Dialog => request.accept == Some(false),
            _ => false,
        };
        match web_origin(url) {
            Some(origin) if !grant.allows(&origin) && !leaving => {
                return Ok(needs("origin", &origin, url));
            }
            Some(_) => {}
            None if url.is_empty() || url == "about:blank" || leaving => {}
            None => {
                return Err(plain(
                    "This tab shows a page that is not http or https; the agent may not act on it.",
                ));
            }
        }
        let key = (window, tab_id.clone());
        let dialog = self.dialogs.borrow().get(&key).cloned();
        if let Some(dialog) = &dialog
            && !request.action.while_dialog()
        {
            let message = format!(
                "A {} dialog is open on this page; answer it with action dialog first.",
                dialog["kind"].as_str().unwrap_or("page")
            );
            return Err((message, self.light(chat, window, &tab, grant)));
        }
        if tab["loading"].as_bool() == Some(true) && !request.action.while_loading() {
            return Err(plain(
                "Navigation is still loading; observe the new page before acting.",
            ));
        }
        if request.action == Action::Evaluate {
            let mut marks = self.marks.borrow_mut();
            let marks = marks.entry(key.clone()).or_default();
            if marks.filled {
                return Err(plain(
                    "evaluate is off on this page because the person signed in here through Zeron; reload the page first.",
                ));
            }
            marks.script();
        }
        if request.action == Action::SignInOffer
            && self.marks.borrow().get(&key).is_some_and(|m| m.scripted)
        {
            return Ok(json!({ "refused": "scripted" }));
        }
        let label = computer_action_label(BROWSER_TOOL, args.as_object(), None, false);
        let presence = json!({
            "label": label,
            "action": request.action.name(),
            "ref": request.element,
        });
        self.with_control(window, &tab["tab"], |control| {
            self.uses(control);
            control.label = Some(label);
            control.call = Some(args.clone());
            Ok(())
        })
        .map_err(plain)?;
        self.publish();
        let guard = Guard {
            chat: chat.to_owned(),
            epoch,
            control: Some((window, tab_id.clone(), request.control_token.clone())),
        };
        let page = |action: &str, extra: Json| {
            let mut body = json!({
                "action": action,
                "ref": request.element,
                "text": request.text,
                "find": request.find,
                "value": request.value,
                "key": request.key,
                "delta_y": request.delta_y,
                "quiet": request.quiet,
                "script": request.script,
                "snapshot_id": random_id(),
                "origins": grant.origins,
                "bare": self.typed(window, &tab_id),
            });
            if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
                body.extend(extra.clone());
            }
            json!({ "op": "page", "chat": chat, "tab": tab_id, "request": body.to_string(), "presence": presence })
        };
        let at = Followed {
            chat,
            window,
            tab: &tab_id,
            grant,
            guard: &guard,
            called,
        };
        let moves = matches!(
            request.action,
            Action::Navigate | Action::Back | Action::Forward | Action::Reload
        );
        let leaving = if moves && grant.follow != ZeronBrowserFollow::Nothing {
            let mark = random_id();
            self.peek(&at, "mark", &mark).await.and_then(|page| {
                let url = page["url"].as_str()?.to_owned();
                Some(Leaving { mark, url })
            })
        } else {
            None
        };
        let result = match request.action {
            Action::Diagnostics if dialog.is_some() => Ok(json!({ "effect": "none" })),
            Action::Navigate => {
                let target = request.url.as_deref().unwrap_or_default();
                let origin = web_origin(target)
                    .ok_or_else(|| plain("navigate takes an http or https URL."))?;
                if !grant.allows(&origin) {
                    return Ok(needs("origin", &origin, target));
                }
                self.exec(
                    window,
                    json!({ "op": "navigate", "chat": chat, "tab": tab_id, "url": target, "presence": presence }),
                    guard.clone(),
                    EXEC_WAIT,
                )
                .await
                .map(|_| json!({ "effect": "dispatched-unknown", "note": "Navigation started; read state or wait once it loads." }))
            }
            Action::Back | Action::Forward | Action::Reload => self
                .exec(
                    window,
                    json!({ "op": "history", "chat": chat, "tab": tab_id, "how": request.action.name(), "presence": presence }),
                    guard.clone(),
                    EXEC_WAIT,
                )
                .await
                .map(|_| json!({ "effect": "dispatched-unknown", "note": "Read state or wait once the page loads." })),
            Action::Close => {
                let opened = self
                    .with_control(window, &tab["tab"], |control| Ok(control.opened))
                    .map_err(plain)?;
                if !opened {
                    return Err(plain("close closes only tabs the agent opened."));
                }
                self.exec(
                    window,
                    json!({ "op": "close", "chat": chat, "tab": tab_id }),
                    guard.clone(),
                    EXEC_WAIT,
                )
                .await
                .map_err(plain)?;
                self.controls
                    .borrow_mut()
                    .retain(|c| !(c.window == window && c.tab == tab_id));
                self.dialogs.borrow_mut().remove(&key);
                self.drop_downloads(|one| one == &key);
                return Ok(
                    json!({ "closed": request.tab_id, "new_tabs": self.new_tabs(chat, grant) }),
                );
            }
            Action::Dialog => {
                let Some(dialog) = dialog.clone() else {
                    return Err((
                        "No dialog is open on this page.".into(),
                        self.light(chat, window, &tab, grant),
                    ));
                };
                let accept = request.accept.ok_or_else(|| {
                    plain("dialog needs accept: true to press OK, false to dismiss.")
                })?;
                let granted = dialog_granted(&dialog, grant);
                if accept && !granted {
                    return match dialog["origin"].as_str().and_then(web_origin) {
                        Some(origin) => Ok(needs("origin", &origin, &origin)),
                        None => Err(plain(
                            "This dialog comes from a page the agent may not answer; dismiss it with accept false.",
                        )),
                    };
                }
                let answered = self
                    .exec(
                        window,
                        json!({
                            "op": "dialog", "chat": chat, "tab": tab_id,
                            "accept": accept, "text": request.prompt_text,
                        }),
                        guard.clone(),
                        EXEC_WAIT,
                    )
                    .await;
                if answered.is_ok() {
                    self.dialogs.borrow_mut().remove(&key);
                    zgx::timer::sleep(Duration::from_millis(150)).await;
                }
                answered.map(|_| {
                    let mut answered = json!({ "kind": dialog["kind"], "accepted": accept });
                    if granted {
                        answered["message"] = dialog["message"].clone();
                        answered["prompt_text"] = json!(request.prompt_text);
                    }
                    json!({ "answered": answered })
                })
            }
            Action::Screenshot => self
                .exec(
                    window,
                    json!({
                        "op": "screenshot", "chat": chat, "tab": tab_id,
                        "mask": page("mask", Json::Null)["request"],
                        "unmask": page("unmask", Json::Null)["request"],
                    }),
                    guard.clone(),
                    EXEC_WAIT,
                )
                .await
                .and_then(|answer| {
                    if let Some(needs) = shown_origin(&answer, grant)? {
                        return Ok(needs);
                    }
                    match answer["png"].as_str() {
                        Some(png) if !png.is_empty() => Ok(json!({ "__png": png })),
                        _ => Err("The pane returned no image.".into()),
                    }
                }),
            Action::Download => self.download(chat, &key, request, grant),
            Action::Wait => self.wait(window, request, &page, &guard, &key).await,
            Action::Upload => {
                let Some(upload) = grant.upload.as_ref().filter(|upload| {
                    web_origin(url).is_some_and(|origin| origin == upload.origin)
                }) else {
                    let origin = web_origin(url)
                        .ok_or_else(|| plain("upload needs an http or https page."))?;
                    if request.element.is_none() {
                        return Err(plain("upload requires the ref of a file input."));
                    }
                    return Ok(needs("upload", &origin, url));
                };
                let files: Vec<Json> = upload
                    .files
                    .iter()
                    .map(|file| json!({ "name": file.name, "type": mime_of(&file.name), "data": file.data }))
                    .collect();
                self.page(window, page("upload", json!({ "files": files })), &guard)
                    .await
            }
            action => {
                if matches!(
                    action,
                    Action::Click | Action::Type | Action::Select | Action::SignInOffer
                ) && request.element.is_none()
                {
                    return Err(plain("Action requires a current element ref"));
                }
                if action == Action::Type && request.text.is_none() {
                    return Err(plain("type requires text"));
                }
                if action == Action::Select && request.value.is_none() {
                    return Err(plain("select requires value"));
                }
                if action == Action::Press && request.key.is_none() {
                    return Err(plain("press requires key"));
                }
                if action == Action::Scroll
                    && request.delta_y.is_none()
                    && request.element.is_none()
                {
                    return Err(plain("scroll requires delta_y or ref"));
                }
                self.page(window, page(action.name(), Json::Null), &guard).await
            }
        };
        if request.action == Action::Evaluate
            && let Some(marks) = self.marks.borrow_mut().get_mut(&key)
        {
            // A page that loaded while it was on its way may be the one it ran in.
            marks.script();
        }
        if request.action == Action::SignInOffer {
            let offered = result.map_err(plain)?;
            let origin = offered["offer"]["origin"].as_str();
            if origin.is_some() && origin != web_origin(url).as_deref() {
                return Ok(json!({ "refused": "not_sign_in" }));
            }
            return Ok(offered);
        }
        if let Ok(value) = &result
            && value.get("needs").is_some()
        {
            return result.map_err(plain);
        }
        let changes = if result.is_ok() {
            self.follow(&at, leaving).await
        } else {
            None
        };
        let drain = |action: &str, _: Json| at.read(action, "", self.typed(window, &tab_id));
        let mut envelope = self
            .envelope(chat, window, &tab, &key, &drain, &guard, grant)
            .await;
        let followed = changes.is_some();
        if let Some(changes) = changes {
            envelope["changes"] = changes;
        }
        match result {
            Ok(Json::Object(mut value)) => {
                if followed {
                    value.remove("note");
                }
                if let Some(extra) = envelope.as_object_mut() {
                    value.extend(std::mem::take(extra));
                }
                Ok(Json::Object(value))
            }
            Ok(other) => {
                envelope["value"] = other;
                Ok(envelope)
            }
            Err(error) => {
                if let Some(blocked) = error.strip_prefix(BLOCKED_MARK) {
                    let (origin, message) = blocked.split_once('|').unwrap_or(("", blocked));
                    envelope["blocked_origin"] = json!(origin);
                    return Err((message.to_owned(), envelope));
                }
                Err((error, envelope))
            }
        }
    }

    async fn page(
        self: &Rc<Self>,
        window: usize,
        message: Json,
        guard: &Guard,
    ) -> Result<Json, String> {
        let done = self.exec(window, message, guard.clone(), EXEC_WAIT).await?;
        let value: Json = match done["value"].as_str() {
            Some(text) => serde_json::from_str(text)
                .map_err(|_| "The page returned no readable result; inspect before retrying.")?,
            None => json!({ "effect": "dispatched-unknown" }),
        };
        if let Some(error) = value["error"].as_str() {
            if let Some(origin) = value["blocked_origin"].as_str() {
                return Err(format!("{BLOCKED_MARK}{origin}|{error}"));
            }
            return Err(format!(
                "Browser action returned an error; inspect before retrying: {error}"
            ));
        }
        Ok(value)
    }

    async fn peek(
        self: &Rc<Self>,
        at: &Followed<'_>,
        action: &str,
        snapshot: &str,
    ) -> Option<Json> {
        let done = self
            .exec(
                at.window,
                at.read(action, snapshot, self.typed(at.window, at.tab)),
                at.guard.clone(),
                DRAIN_WAIT,
            )
            .await
            .ok()?;
        serde_json::from_str::<Json>(done["value"].as_str()?)
            .ok()
            .filter(|value| value.get("error").is_none() && value.get("dialog_opened").is_none())
    }

    async fn loading(self: &Rc<Self>, at: &Followed<'_>) -> bool {
        let probe = json!({ "op": "probe", "chat": at.chat, "hosts": at.grant.hosts });
        self.ask(vec![at.window], probe, PROBE_WAIT, None)
            .await
            .iter()
            .flat_map(|(_, answer)| answer["tabs"].as_array().into_iter().flatten())
            .find(|tab| tab["tab"].as_str() == Some(at.tab))
            .is_some_and(|tab| tab["loading"].as_bool() == Some(true))
    }

    /// Whether the page went quiet; none when there is no page the agent may read.
    async fn settled(self: &Rc<Self>, at: &Followed<'_>, leaving: Option<Leaving>) -> Option<bool> {
        let (quiet, limit) = match at.grant.follow {
            ZeronBrowserFollow::Changes => (QUIET_MS, SETTLE_LIMIT),
            _ => (QUIET_BETWEEN_STEPS_MS, SETTLE_LIMIT_BETWEEN_STEPS),
        };
        let key = (at.window, at.tab.to_owned());
        let began = std::time::Instant::now();
        let mut ready: Option<std::time::Instant> = None;
        loop {
            if self.refusal(at.guard).is_some() || self.dialogs.borrow().contains_key(&key) {
                return None;
            }
            if at.called.elapsed() >= LOAD_LIMIT {
                return Some(false);
            }
            let elapsed = began.elapsed();
            let mut pause = quiet.min(100);
            if let Some(page) = self.peek(at, "pulse", "").await {
                let elsewhere = page.get("needs").is_some();
                let arrived = page["url"] != "about:blank"
                    && leaving.as_ref().is_none_or(|leaving| {
                        page["left"] != leaving.mark.as_str() || page["url"] != leaving.url.as_str()
                    });
                if elsewhere || !arrived {
                    if elapsed >= NAVIGATION_START && !self.loading(at).await {
                        return (!elsewhere).then_some(true);
                    }
                } else if page["ready"].as_bool() == Some(true) {
                    let ready = *ready.get_or_insert_with(std::time::Instant::now);
                    let idle = page["idle"]
                        .as_u64()
                        .unwrap_or(u64::MAX)
                        .min(began.elapsed().as_millis() as u64);
                    let calm = idle >= quiet && page["inflight"].as_u64().unwrap_or_default() == 0;
                    if (calm || ready.elapsed() >= limit) && !self.loading(at).await {
                        return Some(calm);
                    }
                    pause = quiet.saturating_sub(idle).clamp(30, 150);
                }
            } else if elapsed >= NAVIGATION_START && !self.loading(at).await {
                return None;
            }
            zgx::timer::sleep(Duration::from_millis(pause)).await;
        }
    }

    async fn follow(self: &Rc<Self>, at: &Followed<'_>, leaving: Option<Leaving>) -> Option<Json> {
        if at.grant.follow == ZeronBrowserFollow::Nothing {
            return None;
        }
        let began = std::time::Instant::now();
        let calm = self.settled(at, leaving).await?;
        let waited = began.elapsed().as_millis() as u64;
        if at.grant.follow != ZeronBrowserFollow::Changes {
            return None;
        }
        let mut changes = self
            .peek(at, "changes", &random_id())
            .await
            .filter(|changes| changes.get("needs").is_none())?;
        changes["waited_ms"] = json!(waited);
        if !calm {
            changes["still_busy"] = json!(true);
        }
        Some(changes)
    }

    async fn wait(
        self: &Rc<Self>,
        window: usize,
        request: &Request,
        page: &dyn Fn(&str, Json) -> Json,
        guard: &Guard,
        key: &TabKey,
    ) -> Result<Json, String> {
        let limit = request.timeout_ms.unwrap_or(WAIT_DEFAULT);
        let quiet = request
            .quiet
            .unwrap_or(request.text.is_none() && request.element.is_none());
        let started = std::time::Instant::now();
        let check = page("wait_check", json!({ "quiet": quiet }));
        loop {
            if let Some(refusal) = self.refusal(guard) {
                return Err(refusal);
            }
            let waited = started.elapsed().as_millis() as u64;
            if self.dialogs.borrow().contains_key(key) {
                return Ok(
                    json!({ "met": false, "waited_ms": waited, "note": "A dialog opened." }),
                );
            }
            if let Ok(found) = self.page(window, check.clone(), guard).await {
                if found.get("needs").is_some() {
                    return Ok(found);
                }
                if found["met"].as_bool() == Some(true) {
                    return Ok(json!({ "met": true, "waited_ms": waited }));
                }
            }
            if waited as f64 >= limit {
                return Err(format!(
                    "wait gave up after {waited} ms; what it waited for did not happen."
                ));
            }
            zgx::timer::sleep(WAIT_STEP).await;
        }
    }

    fn download(
        &self,
        chat: &str,
        key: &TabKey,
        request: &Request,
        grant: &ZeronBrowserGrant,
    ) -> Result<Json, String> {
        let list = self
            .downloads
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or_default();
        let chosen = match request.download_id.as_deref() {
            Some(id) => list.iter().find(|one| one["id"].as_str() == Some(id)),
            None => list.last(),
        };
        let Some(chosen) = chosen else {
            return Err(
                "No download from this page yet; start it (click its link), then call download."
                    .into(),
            );
        };
        let listed: Vec<Json> = list
            .iter()
            .map(|one| {
                let name = if one["phase"] == "needs_origin" {
                    Json::Null
                } else {
                    one["name"].clone()
                };
                json!({ "download_id": one["id"], "name": name, "phase": one["phase"] })
            })
            .collect();
        let dropped = self
            .downloads_dropped
            .borrow()
            .get(chat)
            .copied()
            .unwrap_or_default();
        match chosen["phase"].as_str() {
            Some("saved")
                if chosen["claimed"] == json!(true)
                    && !chosen["path"]
                        .as_str()
                        .is_some_and(|path| std::path::Path::new(path).exists()) =>
            {
                Err("This download was already saved into the workspace; see saved_to in the earlier result, or start it again for another copy.".into())
            }
            Some("saved") => {
                if let Some(one) = self
                    .downloads
                    .borrow_mut()
                    .get_mut(key)
                    .and_then(|list| list.iter_mut().find(|one| one["id"] == chosen["id"]))
                {
                    one["claimed"] = json!(true);
                }
                let mut saved = json!({
                    "download": { "download_id": chosen["id"], "name": chosen["name"], "origin": chosen["origin"] },
                    "downloads": listed,
                    "download_path": chosen["path"],
                });
                if dropped > 0 {
                    saved["downloads_dropped"] = json!(dropped);
                }
                Ok(saved)
            }
            Some("needs_origin") => {
                let origin = chosen["origin"].as_str().unwrap_or_default();
                if !grant.allows(origin) {
                    return Ok(needs("origin", origin, origin));
                }
                Err(format!(
                    "The download came from {origin} before this chat allowed it, so it was not saved; start it again (click its link), then call download."
                ))
            }
            Some("failed") => Err(format!(
                "The download failed: {}",
                chosen["why"].as_str().unwrap_or("no reason given")
            )),
            _ => Err("The download is still saving; call download again shortly.".into()),
        }
    }

    fn light(&self, chat: &str, window: usize, tab: &Json, grant: &ZeronBrowserGrant) -> Json {
        let id = tab["tab"].as_str().unwrap_or_default().to_owned();
        let told = self.told(window, tab);
        let page = json!({
            "tab_id": self.describe(chat, window, tab)["tab_id"],
            "url": told["url"],
            "title": told["title"],
        });
        let dialog = self
            .dialogs
            .borrow()
            .get(&(window, id))
            .cloned()
            .map(|mut dialog| {
                if !dialog_granted(&dialog, grant)
                    && let Some(hidden) = dialog.as_object_mut()
                {
                    hidden.remove("message");
                    hidden.remove("default_text");
                    hidden.insert("note".into(), json!("A page this chat has not allowed opened it, so its text is hidden. Dismiss it with action dialog and accept false."));
                }
                dialog
            });
        let mut light = json!({
            "page": shown(page, grant),
            "dialog_pending": dialog,
            "new_tabs": self.new_tabs(chat, grant),
        });
        if let Some((blocked, more)) = self.blocked_popups.borrow_mut().remove(chat) {
            let blocked: Vec<String> = blocked
                .iter()
                .filter_map(|url| {
                    let origin = web_origin(url)?;
                    Some(if grant.allows(&origin) {
                        url.clone()
                    } else {
                        origin
                    })
                })
                .collect();
            light["blocked_popups"] = json!(blocked);
            if more > 0 {
                light["blocked_popups_more"] = json!(more);
            }
            light["note"] = json!(
                "This chat has 10 agent tabs; the page's popups in blocked_popups were not opened. Close a tab to allow more."
            );
        }
        light
    }

    async fn envelope(
        self: &Rc<Self>,
        chat: &str,
        window: usize,
        tab: &Json,
        key: &TabKey,
        page: &dyn Fn(&str, Json) -> Json,
        guard: &Guard,
        grant: &ZeronBrowserGrant,
    ) -> Json {
        let mut envelope = self.light(chat, window, tab, grant);
        let mut console = Vec::new();
        let mut failed = Vec::new();
        let mut dropped = 0;
        if self.dialogs.borrow().contains_key(key) {
            let url = tab["url"].as_str().unwrap_or_default();
            match web_origin(url) {
                Some(origin) if !grant.allows(&origin) => return withheld(envelope, &origin),
                None if !(url.is_empty() || url == "about:blank") => {
                    return withheld(envelope, "");
                }
                _ => {}
            }
        } else if self.refusal(guard).is_none()
            && let Ok(done) = self
                .exec(window, page("drain", Json::Null), guard.clone(), DRAIN_WAIT)
                .await
            && let Some(Ok(drained)) = done["value"].as_str().map(serde_json::from_str::<Json>)
        {
            if let Some(origin) = drained["ungranted"].as_str() {
                return withheld(envelope, origin);
            }
            envelope["page"]["url"] = drained["url"].clone();
            envelope["page"]["title"] = drained["title"].clone();
            if let Some(page) = envelope["page"].as_object_mut() {
                page.remove("origin");
                page.remove("needs_card");
            }
            console = drained["console"].as_array().cloned().unwrap_or_default();
            failed.extend(drained["failed"].as_array().cloned().unwrap_or_default());
            dropped = drained["dropped"].as_u64().unwrap_or_default();
        }
        let navigation: Vec<Json> = self
            .failures
            .borrow_mut()
            .remove(key)
            .map(Vec::from)
            .unwrap_or_default();
        failed.splice(
            0..0,
            navigation.into_iter().filter(|failure| {
                failure["url"]
                    .as_str()
                    .and_then(web_origin)
                    .is_some_and(|origin| grant.allows(&origin))
            }),
        );
        for entry in console.iter_mut().chain(failed.iter_mut()) {
            for field in ["url", "source"] {
                if let Some(url) = entry[field].as_str() {
                    entry[field] = json!(zeron_browser_safe_url(url));
                }
            }
            for field in ["text", "error"] {
                if let Some(text) = entry[field].as_str() {
                    entry[field] = json!(scrub_urls(text));
                }
            }
        }
        let over = |list: &mut Vec<Json>| {
            let extra = list.len().saturating_sub(LIMIT);
            list.drain(..extra);
            extra as u64
        };
        dropped += over(&mut console) + over(&mut failed);
        envelope["console_errors"] = json!(console);
        envelope["failed_requests"] = json!(failed);
        if dropped > 0 {
            envelope["diagnostics_dropped"] = json!(dropped);
        }
        let chose = {
            let mut choosers = self.choosers.borrow_mut();
            let before = choosers.len();
            choosers.retain(|k| k != key);
            choosers.len() != before
        };
        if chose {
            envelope["file_chooser"] = json!(
                "The page opened a file chooser and it was cancelled; use action upload with the input's ref."
            );
        }
        envelope
    }

    fn new_tabs(&self, chat: &str, grant: &ZeronBrowserGrant) -> Vec<Json> {
        let popups = self.popups.borrow_mut().remove(chat).unwrap_or_default();
        popups
            .into_iter()
            .filter(|(window, tab, _)| {
                self.controls
                    .borrow()
                    .iter()
                    .any(|c| c.window == *window && &c.tab == tab)
            })
            .map(|(window, tab, url)| {
                shown(
                    self.describe(
                        chat,
                        window,
                        &json!({ "tab": tab, "url": url, "title": "", "loading": true, "selected": true }),
                    ),
                    grant,
                )
            })
            .collect()
    }

    async fn exec(
        self: &Rc<Self>,
        window: usize,
        message: Json,
        guard: Guard,
        wait: Duration,
    ) -> Result<Json, String> {
        let answers = self
            .ask(vec![window], message, wait, Some(guard.clone()))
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
        self.forget(|control| {
            control.chat == chat
                && seen
                    .iter()
                    .find(|(window, _)| *window == control.window)
                    .is_some_and(|(_, answer)| {
                        !answer["all"].as_array().is_some_and(|tabs| {
                            tabs.iter()
                                .any(|tab| tab.as_str() == Some(control.tab.as_str()))
                        })
                    })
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
        controls[at].listed = true;
        if tab["hosted"].as_bool() == Some(true) {
            controls[at].hosted = true;
        }
        controls[at].describe(&self.told(window, tab))
    }
}

/// The window a chat's tab opens in, and the chat whose panel takes it when that is not its own: where
/// the chat shows, else where the nearest chat that delegated it does, else where it has tabs, else any.
fn pick(seen: &[(usize, Json)], hosts: &[String]) -> Option<(usize, Option<String>)> {
    let window = |found: Option<&(usize, Json)>| found.map(|(window, _)| (*window, None));
    let shown = seen
        .iter()
        .find(|(_, answer)| answer["shown"].as_bool() == Some(true));
    let host = seen
        .iter()
        .filter_map(|(window, answer)| {
            let at = answer["host"].as_u64()? as usize;
            Some((at, *window, hosts.get(at.checked_sub(1)?)?))
        })
        .min_by_key(|(at, ..)| *at)
        .map(|(_, window, host)| (window, Some(host.clone())));
    let tabs = seen.iter().find(|(_, answer)| {
        answer["tabs"]
            .as_array()
            .is_some_and(|tabs| !tabs.is_empty())
    });
    window(shown)
        .or(host)
        .or_else(|| window(tabs))
        .or_else(|| window(seen.first()))
}

const BLOCKED_MARK: &str = "\u{1}blocked:";
const ORIGIN_MARK: &str = "\u{1}origin:";

fn shown(mut tab: Json, grant: &ZeronBrowserGrant) -> Json {
    let url = tab["url"].as_str().unwrap_or_default().to_owned();
    match web_origin(&url) {
        Some(origin) if grant.allows(&origin) => {}
        Some(origin) => {
            tab["url"] = Json::Null;
            tab["title"] = Json::Null;
            tab["origin"] = json!(origin);
            tab["needs_card"] = json!(true);
        }
        None if url.is_empty() || url == "about:blank" => {}
        None => {
            tab["url"] = Json::Null;
            tab["title"] = Json::Null;
        }
    }
    tab
}

fn dialog_granted(dialog: &Json, grant: &ZeronBrowserGrant) -> bool {
    dialog["origin"]
        .as_str()
        .and_then(web_origin)
        .is_some_and(|origin| grant.allows(&origin))
}

fn withheld(mut envelope: Json, origin: &str) -> Json {
    envelope["page"]["url"] = Json::Null;
    envelope["page"]["title"] = Json::Null;
    if web_origin(origin).is_some() {
        envelope["pending_origin"] = json!(origin);
    } else {
        envelope["note"] =
            json!("The tab left http and https; nothing from the new page was read.");
    }
    envelope["console_errors"] = json!([]);
    envelope["failed_requests"] = json!([]);
    envelope
}

fn plain(message: impl Into<String>) -> (String, Json) {
    (message.into(), Json::Null)
}

fn scrub_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = ["http://", "https://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail
            .find(|c: char| c.is_whitespace() || "\"'<>()[]{}`,".contains(c))
            .unwrap_or(tail.len());
        out.push_str(&zeron_browser_safe_url(&tail[..end]).unwrap_or_else(|| "http:".into()));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// What a page seen around its picture still needs, if anything.
fn shown_origin(answer: &Json, grant: &ZeronBrowserGrant) -> Result<Option<Json>, String> {
    for seen in [&answer["before"], &answer["after"]] {
        let href = seen
            .as_str()
            .ok_or("The page could not be checked around the screenshot; no image was sent.")?;
        match web_origin(href) {
            Some(origin) if !grant.allows(&origin) => {
                return Ok(Some(needs("origin", &origin, href)));
            }
            Some(_) => {}
            None if href == "about:blank" => {}
            None => {
                return Err(
                    "This tab shows a page that is not http or https; no image was sent.".into(),
                );
            }
        }
    }
    Ok(None)
}

/// Whether the step reached a page the agent may read, and left something to see that is not in its answer.
fn pictured(args: &Json, seen: &Json) -> bool {
    let action = args["action"].as_str().unwrap_or_default();
    ![
        "list",
        "open",
        "close",
        "download",
        "diagnostics",
        "screenshot",
        "sign_in_offer",
    ]
    .contains(&action)
        && seen.is_object()
        && seen.get("needs").is_none()
        && seen.get("pending_origin").is_none()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, mut rx) = zgx::task::latest();
    std::thread::spawn(move || tx.send(work()));
    rx.recv().await
}

fn jpeg(picture: &ImageData) -> Option<String> {
    use base64::Engine as _;
    let (width, height) = (picture.width(), picture.height());
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for pixel in picture.pixels().chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
    }
    let picture = image::DynamicImage::from(image::RgbImage::from_raw(width, height, rgb)?);
    let picture = if width.max(height) > PICTURE_MAX_SIDE {
        picture.thumbnail(PICTURE_MAX_SIDE, PICTURE_MAX_SIDE)
    } else {
        picture
    };
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, PICTURE_QUALITY)
        .encode_image(&picture)
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn needs(kind: &str, origin: &str, url: &str) -> Json {
    json!({ "needs": { "kind": kind, "origin": origin, "url": bare(url) } })
}

fn clip(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn mime_of(name: &str) -> &'static str {
    match name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("txt" | "md" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

fn failure(message: &str, extra: Json) -> CuaToolResult {
    let Json::Object(mut structured) = extra else {
        return CuaToolResult {
            is_error: Some(true),
            content: Some(vec![text(message.to_owned())]),
            ..Default::default()
        };
    };
    structured.insert("error".into(), Json::String(message.to_owned()));
    CuaToolResult {
        is_error: Some(true),
        content: Some(vec![text(Json::Object(structured.clone()).to_string())]),
        structured_content: Some(structured),
        ..Default::default()
    }
}

fn success(mut value: Json) -> CuaToolResult {
    let png = value
        .as_object_mut()
        .and_then(|object| object.remove("__png"))
        .and_then(|png| png.as_str().map(str::to_owned));
    let mut content = vec![text(value.to_string())];
    if let Some(png) = png {
        content.push(CuaContent {
            kind: "image".into(),
            text: None,
            data: Some(png),
            mime_type: Some("image/png".into()),
        });
    }
    CuaToolResult {
        content: Some(content),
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
        control.revoke(Hold::Person);
        assert!(control.check(Some(&old)).is_err());
        control.resume();
        assert!(control.check(Some(&old)).is_err());
        assert!(control.check(Some(&control.token.clone())).is_ok());
        let kept = control.token.clone();
        control.release();
        assert!(control.check(Some(&kept)).is_err());
    }

    #[test]
    fn a_tab_hides_the_query_only_where_a_sign_in_was_filled_or_sent_and_back_brings_that_back() {
        let mut tab = Marks::default();
        let go = |tab: &mut Marks, kind: &str, url: &str| {
            tab.leaving(kind);
            let coming = tab.address(url, true);
            tab.arrived(url);
            (coming, tab.address(url, false))
        };
        let (login, home) = (
            "https://shop.example/login?next=cart",
            "https://shop.example/home?pass=hunter2",
        );
        let video = "https://video.example/watch?v=1";
        let both = |url: &str| (url.to_owned(), url.to_owned());
        assert_eq!(go(&mut tab, "link", login), both(login));
        tab.fill(login);
        assert!(tab.typed());
        assert_eq!(tab.address(login, false), "https://shop.example/login");
        assert_eq!(tab.address(video, true), video, "typed in the address bar");
        assert_eq!(
            go(&mut tab, "form", home),
            both("https://shop.example/home")
        );
        assert_eq!(
            tab.address(&format!("{home}#top"), false),
            "https://shop.example/home"
        );
        assert!(tab.typed() && !tab.filled);
        assert_eq!(go(&mut tab, "link", video), both(video));
        assert!(!tab.typed());
        assert_eq!(
            go(&mut tab, "back_forward", home),
            both("https://shop.example/home")
        );
        go(&mut tab, "back_forward", login);
        assert!(tab.filled, "WebKit kept the page with what was typed in it");
        assert_eq!(go(&mut tab, "reload", login), both(login));

        tab.script();
        go(&mut tab, "link", video);
        assert!(!tab.scripted);
        go(&mut tab, "back_forward", login);
        assert!(tab.scripted, "its scripts live on");
        go(&mut tab, "reload", login);
        assert!(!tab.scripted);

        tab.fill(login);
        let pane = Pane::default();
        pane.marks.borrow_mut().insert((0, "signed-in".into()), tab);
        for (id, title, said) in [
            ("signed-in", Json::Null, None),
            ("other", json!("T hunter2"), Some("hunter2")),
        ] {
            let told = pane.told(0, &json!({ "tab": id, "url": login, "title": "T hunter2" }));
            assert_eq!(told["title"], title, "{id}");
            pane.dialog_opened(0, id, json!({ "kind": "alert", "message": "hunter2" }));
            let dialogs = pane.dialogs.borrow();
            assert_eq!(dialogs[&(0, id.to_owned())]["message"].as_str(), said);
        }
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
                    message: Value::Nil,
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

    /// The window's script and the pages of chats "a" and "b", each one's tab named as it is, played by hand.
    struct Played {
        pane: Rc<Pane>,
        rpc: Rpc,
        sent: std::sync::mpsc::Receiver<String>,
        _bell: Box<dyn std::any::Any>,
        lines: Vec<std::pin::Pin<Box<dyn Future<Output = ()>>>>,
    }

    impl Played {
        fn new() -> Self {
            let (rpc, sent, _bell) = Rpc::recording();
            let pane = Rc::new(Pane::default());
            pane.ready.borrow_mut().push(0);
            for chat in ["a", "b"] {
                pane.controls.borrow_mut().push(Control::new(chat, 0, chat));
            }
            Self {
                pane,
                rpc,
                sent,
                _bell: Box::new(_bell),
                lines: Vec::new(),
            }
        }

        fn call(&mut self, id: &str, chat: &str) {
            let args = {
                let controls = self.pane.controls.borrow();
                let control = controls.iter().find(|c| c.chat == chat).unwrap();
                json!({ "action": "state", "tab_id": control.id, "control_token": control.token })
            };
            let request = ZeronBrowserHostRequest {
                id: id.into(),
                kind: ZeronBrowserHostKind::Call,
                chat_id: chat.into(),
                turn_id: None,
                args,
                grant: ZeronBrowserGrant::default(),
                not_after_ms: None,
            };
            let job = Job::Call(self.rpc.clone(), request, self.pane.epoch(chat), None);
            if let Some(line) = self.pane.line(chat, job) {
                self.lines.push(Box::pin(line.serve()));
            }
        }

        /// Runs both lines as far as window 0 takes them with `stuck` (each a chat and what its page is
        /// asked) taken and not answered; what is left waiting, by its seq.
        fn play(&mut self, stuck: &[&str]) -> Vec<(u64, String)> {
            loop {
                let mut cx = std::task::Context::from_waker(Waker::noop());
                self.lines
                    .retain_mut(|line| line.as_mut().poll(&mut cx).is_pending());
                let asked: Vec<(u64, String)> = {
                    let asked = self.pane.asked.borrow();
                    let what = |asked: &Asked| {
                        let m = value_json(&asked.message);
                        let page = serde_json::from_str(m["request"].as_str().unwrap_or("{}"));
                        let page: Json = page.unwrap();
                        let op = page["action"].as_str().or(m["op"].as_str());
                        format!("{} {}", m["chat"].as_str().unwrap(), op.unwrap())
                    };
                    asked.iter().map(|(seq, a)| (*seq, what(a))).collect()
                };
                for (seq, _) in &asked {
                    self.pane.take(0, *seq);
                }
                let answered = |seq: &u64| !self.pane.asked.borrow()[seq].answers.is_empty();
                let (waiting, over): (Vec<_>, Vec<_>) = asked
                    .into_iter()
                    .partition(|(seq, what)| stuck.contains(&what.as_str()) || answered(seq));
                if over.is_empty() {
                    return waiting;
                }
                over.iter().for_each(|asked| self.answer(asked));
            }
        }

        fn answer(&self, (seq, what): &(u64, String)) {
            let (chat, op) = what.split_once(' ').unwrap();
            let url = "http://localhost/";
            let answer = json!({
                "seq": seq,
                "tabs": [{ "tab": chat, "url": url }],
                "all": [chat],
                "value": json!({ "text": chat, "url": url }).to_string(),
                "before": url,
                "after": url,
            });
            let width = if chat == "a" { 10 } else { 20 };
            let picture = ImageData::new(width, 1, vec![0; width as usize * 4]).unwrap();
            let picture = (op == "picture").then(|| Arc::new(picture));
            self.pane.answer(*seq, 0, answer, picture);
        }

        /// The next `many` replies, sorted: each call's id, the page's text and how wide its picture is.
        fn replies(&mut self, many: usize, stuck: &[&str]) -> Vec<(String, String, u32)> {
            use base64::Engine as _;
            let mut replies = Vec::new();
            let began = std::time::Instant::now();
            // (Pictures are compressed on threads of their own.)
            while replies.len() < many && began.elapsed() < Duration::from_secs(10) {
                self.play(stuck);
                for sent in self.sent.try_iter() {
                    let reply = &serde_json::from_str::<Json>(&sent).unwrap()["params"];
                    let word = |word: &Json| word.as_str().unwrap_or_default().to_owned();
                    let width = reply["picture"].as_str().map_or(0, |jpeg| {
                        let jpeg = base64::engine::general_purpose::STANDARD.decode(jpeg);
                        image::load_from_memory(&jpeg.unwrap()).unwrap().width()
                    });
                    let text = &reply["result"]["structuredContent"]["text"];
                    replies.push((word(&reply["id"]), word(text), width));
                }
                std::thread::yield_now();
            }
            replies.sort();
            replies
        }
    }

    #[test]
    fn a_chat_stuck_in_its_page_holds_up_its_own_calls_alone() {
        let reply = |id: &str, text: &str, width| (id.to_owned(), text.to_owned(), width);
        let mut played = Played::new();
        played.pane.ready.borrow_mut().push(1);
        for (id, chat) in [("a1", "a"), ("a2", "a"), ("b1", "b"), ("b2", "b")] {
            played.call(id, chat);
        }
        assert_eq!(played.play(&[]).len(), 2, "window 1 answers neither chat");
        played.pane.window_closed(1);
        assert_eq!(
            played.replies(2, &["a state"]),
            [reply("b1", "b", 20), reply("b2", "b", 20)]
        );
        assert_eq!(played.play(&["a state"]).len(), 1, "a2 waits for a1");

        played.call("b3", "b");
        let pictures = played.play(&["a picture", "b picture"]);
        assert_eq!(pictures.len(), 2, "taken at the same time");
        pictures.iter().for_each(|asked| played.answer(asked));
        assert_eq!(
            played.replies(2, &["a state"]),
            [reply("a1", "a", 10), reply("b3", "b", 20)]
        );

        played.call("b4", "b");
        let a2 = played.play(&["a state", "b state"]).remove(0);
        played.pane.end("b", true);
        assert_eq!(played.replies(1, &["a state"]), [reply("b4", "b", 0)]);
        assert_eq!(played.play(&["a state"]), [a2], "b's Stop is b's alone");
        assert_eq!(played.replies(1, &[]), [reply("a2", "a", 10)]);
        assert!(played.lines.is_empty() && played.pane.lines.borrow().is_empty());
        assert!(played.pane.asked.borrow().is_empty() && played.pane.shots.borrow().is_empty());
    }

    #[test]
    fn a_tab_taken_before_the_agent_used_it_is_given_back_with_the_chats_others() {
        let mut played = Played::new();
        played.pane.person(0, "a");
        played.call("a1", "a");
        let (_, refused, _) = played.replies(1, &[]).remove(0);
        assert_eq!(refused, "");
        played.pane.hold("a", false);
        played.call("a2", "a");
        let (_, text, _) = played.replies(1, &[]).remove(0);
        assert_eq!(text, "a", "the card's button gave it back");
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

        let holds = || -> Vec<Hold> { pane.controls.borrow().iter().map(|c| c.hold).collect() };
        for tab in ["tab2", "tab3"] {
            let mut control = Control::new("chat", 0, tab);
            pane.uses(&mut control);
            pane.controls.borrow_mut().push(control);
        }
        let opens = Guard {
            control: None,
            ..guard.clone()
        };
        assert!(pane.refusal(&opens).is_none(), "tab1 was never the agent's");
        pane.person(0, "tab2");
        assert_eq!(
            holds(),
            [Hold::Person; 3],
            "the turn's other tabs go with it"
        );
        assert_eq!(pane.refusal(&opens).as_deref(), Some(ZERON_BROWSER_TAKEN));
        pane.hold("chat", true);
        pane.gave_back(0, "tab3");
        assert_eq!(holds(), [Hold::Person, Hold::None, Hold::None]);
        assert!(pane.refusal(&opens).is_none());
        pane.stop("chat", |c| c.revoke(Hold::Stopped));
        pane.hold("chat", false);
        assert_eq!(
            holds(),
            [Hold::Stopped; 3],
            "handing back does not undo a stop"
        );
        pane.stop("chat", Control::release);
        pane.person(0, "tab2");
        assert_eq!(
            holds(),
            [Hold::None; 3],
            "between turns a click takes nothing"
        );
        let opens = Guard {
            epoch: pane.epoch("chat"),
            ..opens
        };
        assert!(pane.refusal(&opens).is_none());
        pane.controls.borrow_mut().clear();
        pane.hold("chat", true);
        let refusal = pane.refusal(&opens);
        assert_eq!(refusal.as_deref(), Some(ZERON_BROWSER_TAKEN), "no tab yet");
        pane.stop("chat", Control::release);
        assert!(pane.held.borrow().is_empty());
    }

    #[test]
    fn caller_cannot_supply_authority_fields() {
        assert!(
            serde_json::from_value::<Request>(json!({"action":"evaluate","developer_access":true}))
                .is_err()
        );
    }

    #[test]
    fn a_hidden_child_opens_in_the_window_of_its_nearest_shown_ancestor() {
        let hosts = vec!["parent".to_owned(), "grand".to_owned()];
        let seen = |answers: &[Json]| answers.iter().cloned().enumerate().collect::<Vec<_>>();
        assert_eq!(
            pick(&seen(&[json!({"shown": true}), json!({"host": 1})]), &hosts),
            Some((0, None))
        );
        assert_eq!(
            pick(&seen(&[json!({"host": 2}), json!({"host": 1})]), &hosts),
            Some((1, Some("parent".to_owned())))
        );
        assert_eq!(
            pick(&seen(&[json!({"host": 1}), json!({"host": 1})]), &hosts),
            Some((0, Some("parent".to_owned())))
        );
        assert_eq!(
            pick(&seen(&[json!({"host": 3}), json!({})]), &hosts),
            Some((0, None)),
            "shown nowhere, it opens all the same"
        );
        assert_eq!(
            pick(
                &seen(&[json!({}), json!({"tabs": [{"tab": "tab1"}]})]),
                &hosts
            ),
            Some((1, None))
        );
        assert_eq!(
            pick(
                &seen(&[json!({"shown": true}), json!({"shown": true})]),
                &hosts
            ),
            Some((0, None))
        );
        assert_eq!(pick(&[], &hosts), None);

        let pane = Rc::new(Pane::default());
        pane.lines
            .borrow_mut()
            .insert("child".into(), VecDeque::new());
        for (tab, paused) in [("held", false), ("taken", true)] {
            let mut control = Control::new("child", 1, tab);
            control.hosted = true;
            control.opened = true;
            control.used = true;
            if paused {
                control.hold = Hold::Person;
            }
            pane.controls.borrow_mut().push(control);
        }
        pane.describe("child", 1, &json!({ "tab": "theirs", "hosted": true }));
        pane.controls.borrow_mut()[2].used = true;
        let mut own = Control::new("child", 0, "own");
        own.used = true;
        pane.controls.borrow_mut().push(own);
        pane.popups
            .borrow_mut()
            .insert("child".into(), vec![(1, "held".into(), String::new())]);
        pane.end("child", true);
        let lines = pane.lines.borrow();
        let [Job::Drop(1, message)] = &lines["child"].iter().collect::<Vec<_>>()[..] else {
            panic!("one drop for the host window");
        };
        assert_eq!(
            *message,
            json!({ "op": "drop", "chat": "child", "close": ["held"], "hand": ["taken"] }),
            "a tab the person took over is handed to them, the agent's is closed"
        );
        let controls = pane.controls.borrow();
        let left: Vec<_> = controls.iter().map(|c| (c.tab.as_str(), c.hold)).collect();
        assert_eq!(
            left,
            [("theirs", Hold::Stopped), ("own", Hold::Stopped)],
            "a tab the person opened stays, in that panel too"
        );
        assert!(pane.popups.borrow().is_empty());
    }

    #[test]
    fn loopback_needs_no_grant_and_other_origins_need_one() {
        let allows = |grant: &ZeronBrowserGrant, url: &str| {
            web_origin(url).is_some_and(|origin| grant.allows(&origin))
        };
        let none = ZeronBrowserGrant::default();
        assert!(allows(&none, "http://localhost:3000/"));
        assert!(allows(&none, "http://127.0.0.1:8080/form"));
        assert!(allows(&none, "http://app.localhost/"));
        assert!(allows(&none, "http://[::1]:9000/"));
        assert!(!allows(&none, "https://example.com/"));
        assert!(!allows(&none, "http://127.0.0.1.example.com/"));
        assert!(!allows(&none, "http://user@localhost/"));
        assert!(!allows(&none, "file:///etc/passwd"));
        let granted = ZeronBrowserGrant {
            origins: vec!["https://example.com".into()],
            ..Default::default()
        };
        assert!(allows(&granted, "https://EXAMPLE.com:443/path"));
        assert!(!allows(&granted, "http://example.com/"));
        assert!(!allows(&granted, "https://example.com.evil.test/"));
    }
}
