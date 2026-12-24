use std::collections::HashMap;
use std::sync::Arc;

use zeron_client::{Entry, NewSession, SessionSnapshot, SessionTarget};
use zeron_doc::schema::SessionMessageEntry;

use super::tests::worker;
use super::*;
use crate::client_ffi::CoreClient;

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

    fn input(&mut self, snap: &SessionSnapshot) -> TranscriptInput {
        session_input(snap, &self.client, &self.chat, &self.tx)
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
    for (messages, others) in [(20, 0), (68, 0), (272, 0), (272, 600)] {
        let mut rig = Rig::new(27, others);
        let settled = long_chat::transcript(messages, &rig.kids);
        let with = |live: SessionMessageEntry| settled.iter().cloned().chain([Arc::new(live)]).collect::<Vec<_>>();
        let mut w = worker(393.0);
        let snap = rig.snapshot(&with(long_chat::running(0)));
        w.input = rig.input(&snap);
        let mut seen = versions(&w.pass());
        assert!(!w.input.mentions.is_empty());
        println!("{} (+{others} chats), {} rows", long_chat::counts(&settled), seen.len());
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

        let [mut input, mut pass, mut find, mut picks] = [(); 4].map(|_| Clock::default());
        let (mut rows, batches) = (0, 110);
        let mut snap = snap;
        for step in 1..=batches {
            snap = rig.snapshot(&with(long_chat::running(step)));
            w.input = input.time(|| rig.input(&snap));
            let frame = pass.time(|| w.pass());
            let last = frame.placement(frame.row_count() - 2).unwrap().key;
            find.time(|| frame.index_of(last));
            picks.time(|| crate::picks::pick_pages(snap.entries.iter().map(|e| &*e.message), ["next"]));
            rows += anew(&frame);
        }
        line("a batch", &[("input", &input), ("pass", &pass), ("index_of", &find), ("picks", &picks)], rows, batches);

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
            w.input = input.time(|| rig.input(&snap));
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
