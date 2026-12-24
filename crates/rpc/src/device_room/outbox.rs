//! What a host owes its devices over the one socket they all share. Who goes next is decided when the socket
//! has room, not when an answer is ready: on a slow uplink a line in order of arrival put every device's
//! acknowledgements and liveness answers behind whichever big answer came first.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::watch;

use super::lock;

/// A big answer crosses in pieces this size, so that what is urgent waits for one of them at most.
pub(super) const PIECE_BYTES: usize = 8 << 10;
/// Answers up to this go ahead of the rest: an upload's acknowledgement is 40 bytes.
const SMALL_BYTES: usize = 4 << 10;
/// Small answers in a row before a big one gets its next piece.
const SMALL_RUN: u32 = 8;
/// Big answers of one device that take turns. Each more makes all of them later.
pub(super) const BIG_TURNS: usize = 4;
/// Urgent frames in a row before anything else waiting gets the wire.
const URGENT_RUN: u32 = 8;
const WAITING_MAX: usize = 256;

/// What an urgent frame answers. One of each waits at a time: a newer one says all the older did.
#[derive(PartialEq)]
pub(super) enum Urgent {
    Echo(String),
    Nudge(String),
    Session(String),
}

/// The request an answer is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Answers {
    pub(crate) id: u64,
    /// One of a stream's.
    pub(super) item: bool,
}

struct Waiting {
    frames: VecDeque<Vec<u8>>,
    answers: Option<Answers>,
    /// Its pieces say which request they are for, so other answers' may come between them.
    named: bool,
    begun: bool,
}

impl Waiting {
    fn is_for(&self, id: u64) -> bool {
        self.answers.is_some_and(|answers| answers.id == id)
    }
}

#[derive(Default)]
struct Lane {
    small: VecDeque<Waiting>,
    big: VecDeque<Waiting>,
    /// Requests whose answers nobody waits for and that are not here yet, or had left already.
    unwanted: BTreeSet<u64>,
    /// What the device said it understands: packed answers, and pieces that name their request.
    gzip: bool,
    ids: bool,
}

#[derive(Default)]
struct State {
    urgent: VecDeque<(Urgent, Vec<u8>)>,
    urgent_run: u32,
    lanes: HashMap<String, Lane>,
    small_turn: VecDeque<String>,
    big_turn: VecDeque<String>,
    small_run: u32,
    /// Streams with an item that is not on the wire yet, by connection and request.
    owed: HashSet<(String, u64)>,
}

impl State {
    fn take(&mut self) -> Option<Vec<u8>> {
        if self.urgent_run >= URGENT_RUN || self.urgent.is_empty() {
            self.urgent_run = 0;
            if let Some(frame) = self.take_answer() {
                return Some(frame);
            }
        }
        self.urgent_run += 1;
        self.urgent.pop_front().map(|(_, frame)| frame)
    }

    fn take_answer(&mut self) -> Option<Vec<u8>> {
        if (self.small_run < SMALL_RUN || self.big_turn.is_empty())
            && let Some(frame) = self.take_small()
        {
            self.small_run += 1;
            return Some(frame);
        }
        self.small_run = 0;
        self.take_big()
    }

    fn take_small(&mut self) -> Option<Vec<u8>> {
        let conn = self.small_turn.pop_front()?;
        let lane = self.lanes.get_mut(&conn)?;
        let mut waiting = lane.small.pop_front()?;
        if !lane.small.is_empty() {
            self.small_turn.push_back(conn.clone());
        }
        if let Some(answers) = waiting.answers.filter(|answers| answers.item) {
            self.owed.remove(&(conn, answers.id));
        }
        waiting.frames.pop_front()
    }

    /// One piece of one connection's oldest big answer, or of its oldest few in turns when the device can tell
    /// their pieces apart: one that can't puts one such answer together at a time.
    fn take_big(&mut self) -> Option<Vec<u8>> {
        let conn = self.big_turn.pop_front()?;
        let lane = self.lanes.get_mut(&conn)?;
        let waiting = lane.big.front_mut()?;
        let frame = waiting.frames.pop_front();
        waiting.begun = true;
        let (named, answers) = (waiting.named, waiting.answers);
        let sent = waiting.frames.is_empty();
        if sent {
            lane.big.pop_front();
        } else if named {
            let turns = lane.big.len().min(BIG_TURNS);
            lane.big.make_contiguous()[..turns].rotate_left(1);
        }
        if !lane.big.is_empty() {
            self.big_turn.push_back(conn.clone());
        }
        if let Some(answers) = answers.filter(|answers| sent && answers.item) {
            self.owed.remove(&(conn, answers.id));
        }
        frame
    }
}

pub(super) struct Outbox {
    state: Mutex<State>,
    moved: watch::Sender<()>,
}

impl Outbox {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            moved: watch::channel(()).0,
        })
    }

    async fn until<T>(&self, mut ready: impl FnMut(&mut State) -> Option<T>) -> T {
        let mut moved = self.moved.subscribe();
        loop {
            if let Some(found) = ready(&mut lock(&self.state)) {
                return found;
            }
            let _ = moved.changed().await;
        }
    }

    pub(super) async fn next(&self) -> Vec<u8> {
        let frame = self.until(State::take).await;
        self.moved.send_replace(());
        frame
    }

    pub(super) fn urgent(&self, answers: Urgent, frame: Vec<u8>) {
        {
            let mut state = lock(&self.state);
            match state
                .urgent
                .iter_mut()
                .find(|(waiting, _)| *waiting == answers)
            {
                Some((_, waiting)) => *waiting = frame,
                None => state.urgent.push_back((answers, frame)),
            }
        }
        self.moved.send_replace(());
    }

    pub(super) fn open(&self, conn: &str) {
        lock(&self.state).lanes.entry(conn.to_owned()).or_default();
    }

    pub(super) fn announce(&self, conn: &str, gzip: bool, ids: bool) {
        if let Some(lane) = lock(&self.state).lanes.get_mut(conn) {
            (lane.gzip, lane.ids) = (gzip, ids);
        }
    }

    pub(super) fn takes_ids(&self, conn: &str) -> bool {
        lock(&self.state)
            .lanes
            .get(conn)
            .is_some_and(|lane| lane.ids)
    }

    pub(super) fn takes_gzip(&self, conn: &str) -> bool {
        lock(&self.state)
            .lanes
            .get(conn)
            .is_some_and(|lane| lane.gzip)
    }

    /// Its device has gone: nothing still waiting for it is worth the wire.
    pub(super) fn close(&self, conn: &str) {
        {
            let mut state = lock(&self.state);
            state.lanes.remove(conn);
            state
                .urgent
                .retain(|(urgent, _)| !matches!(urgent, Urgent::Echo(c) | Urgent::Session(c) if c == conn));
            state.small_turn.retain(|c| c != conn);
            state.big_turn.retain(|c| c != conn);
            state.owed.retain(|(c, _)| c != conn);
        }
        self.moved.send_replace(());
    }

    /// False once the connection has closed.
    pub(super) async fn push(
        &self,
        conn: &str,
        frames: Vec<Vec<u8>>,
        answers: Option<Answers>,
        named: bool,
    ) -> bool {
        let mut waiting = Some(Waiting {
            frames: frames.into(),
            answers,
            named,
            begun: false,
        });
        let queued = self
            .until(|state| {
                let Some(lane) = state.lanes.get_mut(conn) else {
                    return Some(false);
                };
                if answers.is_some_and(|answers| lane.unwanted.remove(&answers.id)) {
                    return Some(true);
                }
                if lane.small.len() + lane.big.len() >= WAITING_MAX {
                    return None;
                }
                let waiting = waiting.take()?;
                let big = waiting.frames.len() > 1
                    || waiting
                        .frames
                        .front()
                        .is_some_and(|f| f.len() > SMALL_BYTES || !named && super::is_piece(f));
                let (line, turn) = if big {
                    (&mut lane.big, &mut state.big_turn)
                } else {
                    (&mut lane.small, &mut state.small_turn)
                };
                if line.is_empty() {
                    turn.push_back(conn.to_owned());
                }
                line.push_back(waiting);
                Some(true)
            })
            .await;
        self.moved.send_replace(());
        queued
    }

    /// Whoever asked has stopped waiting. An answer that is partly out ends with an empty last piece: the
    /// device joins pieces until that one, and would add the next answer's to it.
    pub(super) fn unwanted(&self, conn: &str, id: u64) {
        {
            let mut state = lock(&self.state);
            let state = &mut *state;
            let Some(lane) = state.lanes.get_mut(conn) else {
                return;
            };
            if let Some(at) = lane.small.iter().position(|waiting| waiting.is_for(id)) {
                lane.small.remove(at);
                if lane.small.is_empty() {
                    state.small_turn.retain(|c| c != conn);
                }
            } else if let Some(at) = lane.big.iter().position(|waiting| waiting.is_for(id)) {
                if !lane.big[at].begun {
                    lane.big.remove(at);
                } else if let Ok(end) =
                    super::piece(conn, super::CHUNK_LAST, lane.big[at].named.then_some(id), &[])
                {
                    lane.big[at].frames = [end].into();
                }
                if lane.big.is_empty() {
                    state.big_turn.retain(|c| c != conn);
                }
            } else {
                lane.unwanted.insert(id);
                if lane.unwanted.len() > WAITING_MAX {
                    lane.unwanted.pop_first();
                }
            }
        }
        self.moved.send_replace(());
    }

    pub(super) fn settle(&self, conn: &str, id: u64) {
        lock(&self.state).owed.remove(&(conn.to_owned(), id));
        self.moved.send_replace(());
    }

    /// The stream asked for its next item only once the last one is on the wire, so a watch skips to the
    /// newest value on a slow link, and no item overtakes an earlier one of its stream.
    pub(super) fn paced(
        self: &Arc<Self>,
        conn: &str,
        id: u64,
        stream: BoxStream<'static, serde_json::Value>,
    ) -> BoxStream<'static, serde_json::Value> {
        let (outbox, key) = (self.clone(), (conn.to_owned(), id));
        futures::stream::unfold(stream, move |mut stream| {
            let (outbox, key) = (outbox.clone(), key.clone());
            async move {
                outbox
                    .until(|state| (!state.owed.contains(&key)).then_some(()))
                    .await;
                let item = stream.next().await?;
                {
                    let mut state = lock(&outbox.state);
                    if state.lanes.contains_key(&key.0) {
                        state.owed.insert(key);
                    }
                }
                Some((item, stream))
            }
        })
        .boxed()
    }
}

/// Held by the host's session, however it ends: with it goes all that waits, and whoever waits for room.
/// Those tasks hold the outbox themselves, so nothing else would ever wake them.
pub(super) struct Session(pub(super) Arc<Outbox>);

impl Drop for Session {
    fn drop(&mut self) {
        *lock(&self.0.state) = State::default();
        self.0.moved.send_replace(());
    }
}

/// Read off the frame as [`crate::ServerFrame`] writes it.
pub(crate) fn answers(frame: &[u8]) -> Option<Answers> {
    let rest = frame.strip_prefix(b"{\"id\":")?;
    let end = rest.iter().position(|c| !c.is_ascii_digit())?;
    Some(Answers {
        id: std::str::from_utf8(&rest[..end]).ok()?.parse().ok()?,
        item: rest[end..].starts_with(b",\"item\":"),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{RpcError, RpcReply, RpcService};

    struct Answers;

    #[async_trait::async_trait]
    impl RpcService for Answers {
        async fn handle(&self, _: &str, _: serde_json::Value) -> Result<RpcReply, RpcError> {
            Ok(RpcReply::Value(serde_json::json!("done")))
        }
    }

    #[tokio::test]
    async fn a_session_that_ends_frees_the_answers_it_never_sent() {
        let outbox = Outbox::new();
        let session = Session(outbox.clone());
        let conn = super::super::make_virtual_conn(
            Arc::new(Answers),
            "c1".into(),
            None,
            true,
            outbox.clone(),
        );
        for id in 0..WAITING_MAX * 3 {
            let call = serde_json::json!({ "id": id, "method": "Echo", "params": {} });
            conn.in_tx.send(call.to_string()).await.unwrap();
        }
        let waiting = || lock(&outbox.state).lanes["c1"].small.len();
        tokio::time::timeout(Duration::from_secs(5), async {
            while waiting() < WAITING_MAX {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a full lane");

        let kept = Arc::downgrade(&outbox);
        drop((conn, session, outbox));
        tokio::time::timeout(Duration::from_secs(5), async {
            while kept.strong_count() > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a task still waits for room in it");
    }

    /// Pieces without a request join in one buffer over there, up to the last of them.
    #[tokio::test]
    async fn an_answer_cut_before_its_device_spoke_of_ids_stays_whole_and_ends() {
        use super::super::{CHUNK_LAST, decode_device_frame, pieces};
        let outbox = Outbox::new();
        outbox.open("c1");
        for (id, fill) in [(1, b'a'), (2, b'b')] {
            let frames = pieces("c1", &[fill; PIECE_BYTES * 3], CHUNK_LAST, None).unwrap();
            let answers = super::Answers { id, item: false };
            assert!(outbox.push("c1", frames, Some(answers), false).await);
        }
        let mut sent = Vec::new();
        for at in 0..5 {
            if at == 1 {
                outbox.announce("c1", true, true);
            }
            if at == 4 {
                outbox.unwanted("c1", 2);
            }
            let (header, payload) = decode_device_frame(&outbox.next().await).unwrap();
            sent.push((header.s, payload.first().copied()));
        }
        let piece = |s: &str, fill: Option<u8>| (s.to_owned(), fill);
        let (a, b) = (Some(b'a'), Some(b'b'));
        let whole = [piece("more", a), piece("more", a), piece("last", a)];
        assert_eq!(sent[..3], whole);
        assert_eq!(sent[3..], [piece("more", b), piece("last", None)]);
    }

    #[tokio::test]
    async fn a_device_that_floods_echoes_keeps_one_waiting_and_starves_nobody() {
        let outbox = Outbox::new();
        outbox.open("c1");
        outbox.open("c2");
        assert!(outbox.push("c2", vec![b"answer".to_vec()], None, false).await);
        let flood = |n: u32| {
            for i in 0..100 {
                outbox.urgent(Urgent::Echo("c1".into()), (n + i).to_be_bytes().to_vec());
            }
        };
        let mut before = 0;
        loop {
            flood(before);
            assert_eq!(lock(&outbox.state).urgent.len(), 1);
            let frame = outbox.next().await;
            if frame == b"answer" {
                break;
            }
            assert_eq!(frame, (before + 99).to_be_bytes(), "the newest");
            before += 1;
            assert!(before <= URGENT_RUN, "the answer starves");
        }
        flood(0);
        outbox.close("c1");
        assert!(
            lock(&outbox.state).urgent.is_empty(),
            "it went with its device"
        );
    }
}
