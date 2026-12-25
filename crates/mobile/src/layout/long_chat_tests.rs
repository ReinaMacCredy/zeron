use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use zeron_client::workspace::WorkspaceSnapshot;
use zeron_client::{Entry, NewSession, PendingKind, PendingSend, SendRequest, SendState, SessionSnapshot, SessionTarget};
use zeron_doc::schema::SessionMessageEntry;
use zeron_doc::workspace::WorkspaceState;
use zeron_proto::ChatIndicator;

use super::tests::{text_system, worker};
use super::*;
use crate::client_ffi::CoreClient;
use crate::picks::{Pages, pick_pages};

#[path = "../../../client/src/session/long_chat.rs"]
mod long_chat;
use long_chat::Clock;

struct Rig {
    client: Arc<CoreClient>,
    dir: std::path::PathBuf,
    chat: String,
    kids: Vec<String>,
    stranger: String,
    revision: u64,
    tx: Sender<Msg>,
    _rx: Receiver<Msg>,
}

impl Rig {
    fn new(kids: usize, others: usize) -> Self {
        static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let run = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zeron-long-chat-{}-{run}", std::process::id()));
        let config = zeron_client::ClientConfig::new("https://edge.invalid", &dir);
        let client = zeron_client::Client::new(config, zeron_client::Credentials::Demo(Default::default()), Arc::new(zeron_client::events::NullListener)).unwrap();
        let chat = client.new_thread("chat-veil").unwrap();
        let kids = (0..kids)
            .map(|k| {
                let id = client.new_thread(&chat).unwrap();
                client.rename_session(&id, &format!("Lane {k} of the sync work")).unwrap();
                client.change_thread(&id, zeron_proto::threads::ThreadChange::Keep).unwrap();
                id
            })
            .collect();
        let device_id = client.chat("chat-veil").unwrap().device_id;
        let plain = || NewSession { target: SessionTarget::Projectless { device_id: device_id.clone() }, config: None, branch: None, cwd: None, title: Some("Other work".into()) };
        let stranger = client.create_session(plain()).unwrap();
        for _ in 0..others {
            client.create_session(plain()).unwrap();
        }
        let (tx, _rx) = mpsc::channel();
        Self { client: Arc::new(CoreClient { client }), dir, chat, kids, stranger, revision: 0, tx, _rx }
    }

    fn snapshot(&mut self, messages: &[Arc<SessionMessageEntry>]) -> SessionSnapshot {
        self.revision += 1;
        let mut snap = SessionSnapshot::default();
        snap.chat_id = self.chat.clone();
        snap.revision = self.revision;
        snap.entries = messages
            .iter()
            .map(|message| Arc::new(Entry { id: message.id.clone(), rev: 1, message: message.clone(), echo: None, append: None }))
            .collect();
        snap.transcript_len = snap.entries.len();
        snap.streaming = true;
        snap.working = true;
        snap
    }

    fn source(&self) -> Source {
        let handle = self.client.session_handle(&self.chat).unwrap();
        Source::new(0, self.client.clone(), handle, self.tx.clone())
    }

    fn around(&self) -> (Arc<WorkspaceState>, Arc<WorkspaceSnapshot>) {
        let (state, _) = self.client.session_handle(&self.chat).unwrap().workspace_state().unwrap();
        (state, self.client.client.workspace())
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.client.client.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn versions(frame: &LayoutFrame) -> HashMap<u64, u64> {
    (0..frame.row_count()).filter_map(|i| frame.placement(i)).map(|p| (p.key, p.version)).collect()
}

#[test]
#[ignore]
fn bench_long_chat_passes() {
    println!("p50/p90 in us; rows = rows with a new version per pass");
    for (messages, others, written) in [(20, 0, 0), (68, 0, 0), (272, 0, 0), (272, 600, 0), (20, 0, 430), (272, 0, 430)] {
        let mut rig = Rig::new(27, others);
        let start = long_chat::step_at(written);
        let settled = long_chat::transcript(messages, &rig.kids);
        let with = |live: SessionMessageEntry| settled.iter().cloned().chain([Arc::new(live)]).collect::<Vec<_>>();
        let mut w = worker(393.0);
        let mut source = rig.source();
        source.snap = Some(Arc::new(rig.snapshot(&with(long_chat::running(start)))));
        w.input = source.input(&mut w.builder.facts).unwrap();
        let mut seen = versions(&w.pass());
        assert!(w.input.mentions.of(&format!("zeron-chat:{}", rig.kids[0])).is_some());
        println!("{} (+{others} chats), {} parts being written, {} rows", long_chat::counts(&settled), long_chat::running(start).parts.len(), seen.len());
        let line = |name: &str, clocks: &[(&str, &Clock)], rows: usize, passes: usize| {
            let clocks: Vec<String> = clocks.iter().map(|(name, clock)| format!("{name} {clock}")).collect();
            println!("  {name:<22} {}  rows {:.1}", clocks.join("  "), rows as f64 / passes as f64);
        };
        let mut anew = |frame: &LayoutFrame| {
            let now = versions(frame);
            let rows = now.iter().filter(|(key, version)| seen.get(key) != Some(version)).count();
            seen = now;
            rows
        };

        let [mut input, mut pass, mut find, mut picks, mut again] = [(); 5].map(|_| Clock::default());
        let (mut rows, batches) = (0, 110);
        let mut pages = Pages::default();
        for step in start + 1..=start + batches {
            let snap = Arc::new(rig.snapshot(&with(long_chat::running(step))));
            source.snap = Some(snap.clone());
            w.input = input.time(|| source.input(&mut w.builder.facts).unwrap());
            let frame = pass.time(|| w.pass());
            let last = frame.placement(frame.row_count() - 2).unwrap().key;
            find.time(|| frame.index_of(last));
            picks.time(|| pages.after(snap.entries.iter().map(|e| &e.message), ["next"]));
            again.time(|| pages.after(snap.entries.iter().map(|e| &e.message), ["next"]));
            rows += anew(&frame);
        }
        line("a batch", &[("input", &input), ("pass", &pass), ("index_of", &find), ("picks", &picks), ("again", &again)], rows, batches);

        let mut pass = Clock::default();
        rows = 0;
        for rate in 0..30 {
            w.input.token_rate = Some(rate);
            rows += anew(&pass.time(|| w.pass()));
        }
        line("the token rate", &[("pass", &pass)], rows, 30);

        let [mut input, mut pass] = [(); 2].map(|_| Clock::default());
        rows = 0;
        for n in 0..30 {
            rig.client.client.rename_session(&rig.stranger, &format!("Other work {n}")).unwrap();
            w.input = input.time(|| source.input(&mut w.builder.facts).unwrap());
            rows += anew(&pass.time(|| w.pass()));
        }
        line("another chat changed", &[("input", &input), ("pass", &pass)], rows, 30);

        let mut pass = Clock::default();
        rows = 0;
        for n in 0..30 {
            let state = [mentions::State::Working, mentions::State::Done][n / 27 % 2];
            w.input.mentions = Arc::new(w.input.mentions.with_state(&rig.kids[n % 27], state));
            rows += anew(&pass.time(|| w.pass()));
        }
        line("a child's state", &[("pass", &pass)], rows, 30);
    }
}

fn message(id: &str, role: &str, status: &str, parts: Value) -> Arc<SessionMessageEntry> {
    Arc::new(serde_json::from_value(json!({ "id": id, "role": role, "createdAt": 5_000, "deviceId": "mac", "status": status, "parts": parts })).unwrap())
}

fn said(text: &str) -> Value {
    json!([{ "kind": "text", "id": "t0", "text": text }])
}

fn page(closed: bool) -> Value {
    json!([{
        "kind": "tool", "id": "k0", "resolved": true, "isError": false,
        "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": { "title": "Choice" } },
        "htmlRender": { "path": "html/choice/page.html", "title": "Choice", "height": 600, "groups": ["A", "B"], "closed": closed },
    }])
}

fn asking(answers: Option<&[&str]>) -> Value {
    json!([{ "kind": "text", "id": "t0", "text": "One thing first." }, {
        "kind": "input", "id": "q0", "requestId": "q0", "resolved": answers.is_some(),
        "questions": [{ "id": "q", "header": "Order", "question": "Which one first?", "options": ["Rows", "Picks"] }],
        "answers": answers.map(|labels| json!([{ "questionId": "q", "labels": labels }])),
    }])
}

/// The running message, with calls before it that name children and show a page.
fn running(step: usize, lead: &[MessagePart]) -> Arc<SessionMessageEntry> {
    let mut live = long_chat::running(step);
    live.parts.splice(0..0, lead.iter().cloned());
    Arc::new(live)
}

/// A view that keeps what it read and laid out, beside one that starts over before each step.
struct Pair {
    rig: Rig,
    messages: Vec<Arc<SessionMessageEntry>>,
    kept: Worker,
    source: Source,
    pages: Pages,
    anew: Worker,
    before: HashMap<u64, (u64, display::RowDisplay)>,
}

impl Pair {
    fn new(rig: Rig, messages: Vec<Arc<SessionMessageEntry>>) -> Self {
        let source = rig.source();
        Self { rig, messages, kept: worker(393.0), source, pages: Pages::default(), anew: worker(393.0), before: HashMap::new() }
    }

    fn step(&mut self, what: &str) -> BTreeSet<String> {
        self.step_with(what, &[], |_| {})
    }

    /// Both show the same. Returns the messages the kept one laid out again.
    fn step_with(&mut self, what: &str, queued: &[&str], more: impl FnOnce(&mut SessionSnapshot)) -> BTreeSet<String> {
        let mut snap = self.rig.snapshot(&self.messages);
        more(&mut snap);
        let snap = Arc::new(snap);
        self.anew.builder.start_over("live");
        *self.anew.shared.frame.lock().unwrap() = Arc::new(LayoutFrame::empty());
        loop {
            let around = self.rig.around();
            self.source.snap = Some(snap.clone());
            self.kept.input = self.source.input(&mut self.kept.builder.facts).unwrap();
            let mut source = self.rig.source();
            source.snap = Some(snap.clone());
            self.anew.input = source.input(&mut self.anew.builder.facts).unwrap();
            let now = self.rig.around();
            if Arc::ptr_eq(&around.0, &now.0) && Arc::ptr_eq(&around.1, &now.1) {
                break;
            }
        }
        let old = self.kept.shared.frame.lock().unwrap().clone();
        let (kept, anew) = (self.kept.pass(), self.anew.pass());

        let messages = || snap.entries.iter().map(|e| &e.message);
        assert_eq!(self.pages.after(messages(), queued.iter().copied()), pick_pages(messages().map(|m| &**m), queued.iter().copied()), "{what}: the pages");
        assert_eq!(kept.row_count(), anew.row_count(), "{what}: the rows");
        assert_eq!((kept.total_height(), kept.plain_text()), (anew.total_height(), anew.plain_text()), "{what}");
        let mut shown = HashMap::new();
        for i in 0..kept.row_count() {
            let (a, b) = (kept.placement(i).unwrap(), anew.placement(i).unwrap());
            assert_eq!((a.key, a.y, a.height, a.kind), (b.key, b.y, b.height, b.kind), "{what}: row {i}");
            assert_eq!(kept.index_of(a.key), anew.index_of(a.key), "{what}: where row {i} is");
            let [a_row, b_row] = [&kept, &anew].map(|frame| display::RowDisplay { version: 0, ..frame.display(i).unwrap() });
            assert!(a_row == b_row, "{what}: row {i} reads {:?} and should read {:?}", a_row.text, b_row.text);
            // The apps keep a drawn row by its key, version and width.
            if let Some((version, row)) = self.before.get(&a.key) {
                assert!(*version != a.version || row.width != a_row.width || *row == a_row, "{what}: row {i} changed and kept its version");
            }
            shown.insert(a.key, (a.version, a_row));
        }
        self.before = shown;
        kept.rows
            .iter()
            .filter(|row| !row.core.entry_id.is_empty() && !old.rows.iter().any(|before| Arc::ptr_eq(&before.core, &row.core)))
            .map(|row| row.core.entry_id.to_string())
            .collect()
    }

    fn replace(&mut self, id: &str, message: Arc<SessionMessageEntry>) {
        *self.messages.iter_mut().find(|m| m.id == id).unwrap() = message;
    }
}

#[test]
fn a_kept_view_shows_what_one_starting_over_shows() {
    let rig = Rig::new(6, 2);
    let (kids, stranger, client) = (rig.kids.clone(), rig.stranger.clone(), rig.client.clone());
    let mut messages = long_chat::transcript(20, &kids);
    let mut lead: Vec<MessagePart> = messages.iter().flat_map(|m| &m.parts).filter(|p| matches!(p, MessagePart::Tool { call: zeron_proto::ToolCall::Mcp { server, .. }, .. } if server == "zeron")).cloned().collect();
    for (i, part) in lead.iter_mut().enumerate() {
        if let MessagePart::Tool { id, .. } = part {
            *id = format!("lead{i}");
        }
    }
    assert!(lead.len() > 4);
    for (id, tool, input, more) in [
        ("h1", "create_chat", serde_json::json!({ "title": "Lane 3", "prompt": "Go" }), serde_json::json!({ "chats": [&kids[3]] })),
        ("h2", "send_message", serde_json::json!({ "chat": &kids[3], "text": "Go" }), serde_json::json!({})),
        ("h3", "create_thread", serde_json::json!({ "title": "Lane 3", "prompt": "Go" }), serde_json::json!({ "subagentRef": &kids[3] })),
        ("h4", "send_message", serde_json::json!({ "chat": &kids[3], "prompt": "Go" }), serde_json::json!({})),
    ] {
        let mut part = serde_json::json!({ "kind": "tool", "id": id, "isError": false, "resolved": true, "call": { "kind": "mcp", "server": "zeron", "tool": tool, "input": input } });
        part.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        lead.push(serde_json::from_value(part).unwrap());
    }
    lead.push(MessagePart::Image { id: "i1".into(), path: "up/i1.png".into(), name: "i1.png".into(), mime_type: "image/png".into() });
    lead.push(MessagePart::Visual { id: "v1".into(), path: "up/v1-visual.luau".into(), title: "Chart".into(), caption: None });
    lead.push(MessagePart::Text { id: "f1".into(), text: "```visual\nreturn ui.text \"Hello\"\n```\n\nThat is the plan.".into() });
    let named = format!("Lane 1 of the sync work is done and Lane 2 of the sync work is next.\n\n[Lane 3 of the sync work](zeron-chat:{})", kids[3]);
    messages.push(message("names", "assistant", "complete", said(&named)));
    messages.push(message("page", "assistant", "complete", page(false)));
    messages.push(message("m90", "user", "complete", said("Go on")));
    messages.push(running(0, &lead));
    let mut pair = Pair::new(rig, messages);
    let only = |id: &str| BTreeSet::from([id.to_owned()]);
    pair.step("the first look");

    for step in 1..30 {
        let before = versions(&pair.kept.shared.frame.lock().unwrap());
        pair.replace("live", running(step, &lead));
        assert_eq!(pair.step(&format!("batch {step}")), only("live"));
        if step == 14 {
            let after = versions(&pair.kept.shared.frame.lock().unwrap());
            assert_eq!(after.iter().filter(|(key, version)| before.get(key) != Some(version)).count(), 1, "the text grows and no other row is new");
        }
    }
    assert!(pair.step("nothing new").is_empty());
    assert!(pair.step_with("the token rate", &[], |snap| snap.token_rate = Some(40)).is_empty());

    let tools = pair.kept.shared.frame.lock().unwrap().rows.iter().find(|r| r.core.kind == RowKind::Tools).unwrap().core.clone();
    for (what, open) in [("a row opens", true), ("it closes", false)] {
        for w in [&mut pair.kept, &mut pair.anew] {
            if open { w.builder.expanded.insert(tools.key) } else { w.builder.expanded.remove(&tools.key) };
            w.builder.invalidate(tools.key);
        }
        assert_eq!(pair.step(what), only(&tools.entry_id));
    }

    client.client.rename_session(&stranger, "Something else").unwrap();
    assert!(pair.step("another chat is renamed").is_empty());
    client.client.rename_session(&kids[3], "The third lane").unwrap();
    let laid = pair.step("a child is renamed");
    assert!(laid.contains("names") && !laid.contains("m0"), "{laid:?}");

    let kid = client.session_handle(&kids[3]).unwrap();
    kid.send(SendRequest::text("Go on")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut worked, mut laid, mut step) = (false, BTreeSet::new(), 30);
    loop {
        assert!(Instant::now() < deadline, "the child did not finish");
        let working = client.client.workspace().session(&kids[3]).unwrap().indicator == ChatIndicator::Working;
        if working != worked {
            step += 1;
            pair.replace("live", running(step, &lead));
            laid.extend(pair.step("a child works"));
        }
        if worked && !working {
            break;
        }
        worked = working;
        std::thread::sleep(Duration::from_millis(1));
    }
    laid.extend(pair.step("a child is done"));
    assert!(laid.contains("names") && !laid.contains("m0"), "{laid:?}");

    let picked = zeron_proto::html_render::with_picks(
        "This one",
        &[("Choice".into(), vec![zeron_proto::html_render::Pick { group: Some("A".into()), code: "A2".into(), label: "Docked".into() }], Vec::new())],
    );
    pair.step_with("picks wait in the queue", &[&picked], |_| {});
    let sending = |state: SendState| PendingSend {
        message_id: "picked".into(),
        text: picked.clone(),
        visible_text: "This one".into(),
        images: Vec::new(),
        kind: PendingKind::Steer,
        sent_at_ms: 6_000,
        state,
        removable: false,
        lost: false,
    };
    pair.step_with("the message is on its way", &[], |snap| snap.pending = vec![sending(SendState::Sending)]);
    pair.messages.push(message("picked", "user", "complete", said(&picked)));
    pair.step_with("it is in the chat", &[], |snap| snap.pending = vec![sending(SendState::Sending)]);
    pair.step("it was sent");
    pair.replace("page", message("page", "assistant", "complete", page(true)));
    assert_eq!(pair.step("the page is closed"), only("page"));
    pair.messages.push(message("again", "assistant", "complete", page(false)));
    pair.step("a later page takes its place");

    pair.messages.push(message("asks", "assistant", "streaming", asking(None)));
    pair.step("a question is asked");
    let sent = vec![zeron_proto::UserInputAnswer { question_id: "q".into(), labels: vec!["Rows".into()], note: None }];
    let answers = Arc::new(HashMap::from([("q0".to_owned(), sent)]));
    pair.step_with("its answer is on its way", &[], |snap| snap.input_answers = answers);
    pair.replace("asks", message("asks", "assistant", "complete", asking(Some(&["Rows"]))));
    pair.step("it is answered");

    let mut done = (*running(30, &lead)).clone();
    done.status = Some(MessageStatus::Complete);
    pair.replace("live", Arc::new(done));
    pair.step("the reply ends");
    pair.messages.remove(5);
    pair.step("a message is removed");
    pair.messages.pop();
    pair.messages.push(message("m91", "user", "complete", said("Thanks")));
    pair.step("one goes and one comes");
    pair.messages.insert(0, message("m-1", "user", "complete", said("Before all of this")));
    pair.step("an older message arrives");
    for w in [&mut pair.kept, &mut pair.anew] {
        w.width = 320.0;
    }
    pair.step("a narrower screen");
}

/// The chat's own batches and `workspace_changed` come from different threads. Whichever is faster, a view goes
/// forward, and it ends on what the chat holds.
#[test]
fn a_view_never_goes_back_to_an_older_snapshot() {
    #[derive(Default)]
    struct Frames {
        shared: OnceLock<Arc<Shared>>,
        seen: Mutex<Vec<Arc<LayoutFrame>>>,
    }
    struct Heard(Arc<Frames>);
    impl LayoutListener for Heard {
        fn frame_ready(&self, _revision: u64) {
            if let Some(shared) = self.0.shared.get() {
                self.0.seen.lock().unwrap().push(shared.frame.lock().unwrap().clone());
            }
        }
    }
    let rig = Rig::new(1, 0);
    let chats = [&rig.chat, &rig.kids[0]].map(|id| (id.clone(), rig.client.session_handle(id).unwrap()));
    let frames = Arc::new(Frames::default());
    let view = TranscriptView::new(text_system(), Arc::new(Heard(frames.clone())));
    let _ = frames.shared.set(view.shared.clone());
    view.set_viewport(393.0, 1.0);

    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let current = |handle: &zeron_client::SessionHandle| {
        let (frame, chat) = (view.frame(), handle.snapshot().transcript_messages());
        !chat.is_empty() && frame.entries.len() == chat.len() && frame.entries.iter().zip(&chat).all(|(a, b)| Arc::ptr_eq(a, b))
    };
    let said = |frame: &LayoutFrame| {
        let text = |entry: &Arc<SessionMessageEntry>| entry.parts.iter().map(|p| if let MessagePart::Text { text, .. } = p { text.len() } else { 0 }).sum::<usize>();
        (frame.entries.len(), frame.entries.last().map_or((0, 0), |entry| (entry.parts.len(), text(entry))))
    };
    for (chat, handle) in &chats {
        assert!(view.attach(rig.client.clone(), chat.clone()));
        for turn in 1..=3 {
            frames.seen.lock().unwrap().clear();
            let over = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    let started = Instant::now();
                    while !over.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(40) {
                        view.workspace_changed();
                        std::thread::sleep(Duration::from_micros(50));
                    }
                });
                handle.send(SendRequest::text("How does it work?")).unwrap();
                let ended = || {
                    let chat = handle.snapshot().transcript_messages();
                    chat.len() >= turn * 2 && chat.last().unwrap().status == Some(MessageStatus::Complete)
                };
                wait("the turn did not end", &|| {
                    // A `workspace_changed` under way waits here to send, while the view shows a newer batch.
                    let held = view.tx.lock().unwrap();
                    let (shown, since) = (said(&view.frame()), Instant::now());
                    while said(&view.frame()) == shown && since.elapsed() < Duration::from_millis(100) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    drop(held);
                    ended()
                });
                over.store(true, Ordering::Relaxed);
            });
            wait("the view does not show the end of the turn", &|| current(handle));
            let seen = std::mem::take(&mut *frames.seen.lock().unwrap());
            assert!(seen.len() > 10, "{} frames", seen.len());
            let own: Vec<_> = seen.iter().skip_while(|frame| turn == 1 && !frame.entries.last().is_some_and(|m| handle.snapshot().entry(&m.id).is_some())).collect();
            for pair in own.windows(2) {
                assert!(said(pair[0]) <= said(pair[1]), "from {:?} back to {:?}", said(pair[0]), said(pair[1]));
            }
        }
    }
    view.close();
}
