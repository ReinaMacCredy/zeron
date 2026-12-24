//! The one record of what each chat's agent is doing in the browser or in the Mac's apps
//! ([`zeron_proto::control`]): live on a watch per chat, and kept on disk per turn with a picture of each
//! step until the chat is deleted.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use tokio::sync::watch;
use zeron_proto::control::{
    CONTROL_LABEL_MAX, CONTROL_MAX_STEPS, ControlPicture, ControlPlace, ControlReport,
    ControlSession, ControlState, ControlStep, StepOutcome,
};

const SESSION_FILE: &str = "session.json";
/// What a chat's pictures may take; the oldest turns go first.
const CHAT_MAX_BYTES: u64 = 60 * 1024 * 1024;

/// Long side of a step's picture.
pub const PICTURE_MAX_SIDE: u32 = 1000;
const PICTURE_MAX_ENCODED: usize = 24 * 1024 * 1024;
const PICTURE_QUALITY: u8 = 80;

type Shown = Option<Arc<ControlSession>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Hold {
    #[default]
    Free,
    /// They used the app the agent drives. The computer host holds the agent's next read until their
    /// input goes quiet, and that read ends this.
    Touched,
    /// They keep the browser and the apps until they hand them back. This is where they took them:
    /// giving back a tab, or closing the last one, does not end what they took in an app.
    Browser,
    App,
}

impl Hold {
    fn taken(self) -> bool {
        matches!(self, Hold::Browser | Hold::App)
    }
}

fn in_app(session: &ControlSession) -> bool {
    matches!(session.place, Some(ControlPlace::App { .. }))
}

/// What the person's side of the current turn looks like; the session's state follows from it.
#[derive(Default)]
struct Waits {
    asks: Vec<String>,
    hold: Hold,
    since: Option<i64>,
    /// The turn ended. One that was only parked goes on: a question opens its session for as long as it
    /// is asked, the next step for good.
    ended: bool,
}

struct Chat {
    shown: watch::Sender<Shown>,
    waits: Waits,
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            shown: watch::channel(None).0,
            waits: Waits::default(),
        }
    }
}

impl Waits {
    /// Brings the session's state in line, and takes the time spent waiting on the person off the
    /// steps that were running.
    fn settle(&mut self, session: &mut ControlSession) {
        if session.state == ControlState::Stopped {
            self.asks.clear();
            self.hold = Hold::Free;
        } else {
            session.state = match (self.hold, self.asks.is_empty()) {
                (Hold::Free, true) if self.ended => ControlState::Done,
                (Hold::Free, true) => ControlState::Running,
                (Hold::Free, false) => ControlState::Asking,
                _ => ControlState::Held,
            };
        }
        let asking = session.state == ControlState::Asking;
        session.asks = self.asks.first().filter(|_| asking).cloned();
        if asking || session.state == ControlState::Held {
            self.since.get_or_insert_with(crate::now_ms);
        } else if let Some(since) = self.since.take() {
            let now = crate::now_ms();
            for step in &mut session.steps {
                if step.outcome == StepOutcome::Running {
                    step.started_ms += (now - since.max(step.started_ms)).max(0);
                }
            }
        }
    }
}

pub struct ControlSessions {
    dir: PathBuf,
    chats: Mutex<HashMap<String, Chat>>,
}

/// One step while it runs. Dropped unfinished, it counts as failed.
pub struct StepGuard {
    sessions: Arc<ControlSessions>,
    chat: String,
    turn: String,
    seq: u32,
    ended: bool,
}

impl ControlSessions {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            dir: data_dir.join("control"),
            chats: Mutex::default(),
        })
    }

    fn chats(&self) -> MutexGuard<'_, HashMap<String, Chat>> {
        self.chats.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn watch(&self, chat: &str) -> watch::Receiver<Shown> {
        self.chats()
            .entry(chat.to_owned())
            .or_default()
            .shown
            .subscribe()
    }

    pub fn current(&self, chat: &str) -> Shown {
        self.chats()
            .get(chat)
            .and_then(|chat| chat.shown.borrow().clone())
    }

    /// Chats whose turn has a session that is not over.
    pub fn live(&self) -> Vec<String> {
        self.chats()
            .iter()
            .filter(|(_, chat)| {
                let shown = chat.shown.borrow();
                shown.as_ref().is_some_and(|session| !session.state.over())
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Changes the session of `turn`, if it is still the chat's current one.
    fn change(
        &self,
        chat: &str,
        turn: &str,
        change: impl FnOnce(&mut ControlSession, &mut Waits),
    ) -> bool {
        let mut chats = self.chats();
        let Some(Chat { shown, waits }) = chats.get_mut(chat) else {
            return false;
        };
        shown.send_if_modified(|shown| {
            let Some(now) = shown.as_ref().filter(|session| session.turn == turn) else {
                return false;
            };
            let mut next = ControlSession::clone(now);
            change(&mut next, waits);
            waits.settle(&mut next);
            if next == **now {
                return false;
            }
            next.version += 1;
            *shown = Some(Arc::new(next));
            true
        })
    }

    /// The same, for a turn whose session may not be open yet.
    fn open(&self, chat: &str, turn: &str, change: impl FnOnce(&mut ControlSession, &mut Waits)) {
        let mut chats = self.chats();
        let Chat { shown, waits } = chats.entry(chat.to_owned()).or_default();
        shown.send_modify(|shown| {
            let mut session = match shown.as_deref() {
                Some(now) if now.turn == turn => now.clone(),
                before => {
                    *waits = Waits::default();
                    // A turn that goes on after a restart keeps its steps.
                    let mut session = self.read(chat, turn).unwrap_or_else(|| ControlSession {
                        chat_id: chat.to_owned(),
                        turn: turn.to_owned(),
                        version: 0,
                        state: ControlState::Running,
                        place: None,
                        asks: None,
                        steps: Vec::new(),
                        dropped: 0,
                    });
                    session.state = ControlState::Running;
                    session.version = session.version.max(before.map_or(0, |now| now.version));
                    session
                }
            };
            change(&mut session, waits);
            waits.settle(&mut session);
            session.version += 1;
            *shown = Some(Arc::new(session));
        });
    }

    /// A step begins; the turn's first one opens its session.
    pub fn begin(
        self: &Arc<Self>,
        chat: &str,
        turn: &str,
        place: ControlPlace,
        label: &str,
    ) -> StepGuard {
        let mut seq = 0;
        self.open(chat, turn, |session, waits| {
            waits.ended = false;
            // What they touched is the app the agent leaves here.
            if waits.hold == Hold::Touched && matches!(place, ControlPlace::Browser { .. }) {
                waits.hold = Hold::Free;
            }
            seq = session.step_count() as u32;
            session.steps.push(ControlStep {
                seq,
                label: short(label),
                at: place.name().to_owned(),
                outcome: StepOutcome::Running,
                started_ms: crate::now_ms(),
                ended_ms: None,
                picture: false,
            });
            if session.steps.len() > CONTROL_MAX_STEPS {
                let gone = session.steps.remove(0);
                session.dropped += 1;
                let _ = std::fs::remove_file(self.picture_file(chat, turn, gone.seq));
            }
            session.place = Some(place);
        });
        self.guard(chat, turn, seq)
    }

    /// The turn's last step goes on, if it went well and is the one named: one long scroll is several
    /// calls.
    pub fn go_on(
        self: &Arc<Self>,
        chat: &str,
        turn: &str,
        done: &str,
        label: &str,
    ) -> Option<StepGuard> {
        let mut seq = None;
        self.change(chat, turn, |session, _| {
            let last = session
                .steps
                .last_mut()
                .filter(|step| step.outcome == StepOutcome::Ok && step.label == short(done));
            if let Some(step) = last {
                step.outcome = StepOutcome::Running;
                step.label = short(label);
                step.ended_ms = None;
                step.picture = false;
                seq = Some(step.seq);
            }
        });
        seq.map(|seq| self.guard(chat, turn, seq))
    }

    fn guard(self: &Arc<Self>, chat: &str, turn: &str, seq: u32) -> StepGuard {
        StepGuard {
            sessions: self.clone(),
            chat: chat.to_owned(),
            turn: turn.to_owned(),
            seq,
            ended: false,
        }
    }

    pub fn set_place(&self, chat: &str, turn: &str, place: ControlPlace) {
        self.change(chat, turn, |session, _| session.place = Some(place));
    }

    /// A question of this turn's opens; None closes every one of them.
    pub fn set_asking(&self, chat: &str, turn: &str, request: Option<&str>) {
        let Some(request) = request else {
            self.change(chat, turn, |_, waits| waits.asks.clear());
            return;
        };
        self.open(chat, turn, |_, waits| {
            if !waits.asks.iter().any(|open| open == request) {
                waits.asks.push(request.to_owned());
            }
        });
    }

    /// One question closed, answered or not. Another may still be open: calls run side by side.
    pub fn answered(&self, chat: &str, request: &str) {
        self.change_current(chat, |_, waits| waits.asks.retain(|open| open != request));
    }

    /// The person takes the browser and the apps, or hands them back. True when that changed who has them.
    pub fn hold(&self, chat: &str, held: bool) -> bool {
        self.set_hold(chat, |in_app, now| match held {
            true if now.taken() => now,
            true if in_app => Hold::App,
            true => Hold::Browser,
            false => Hold::Free,
        })
    }

    /// The agent needs a tab the person has, whatever it did last: an app's step may have begun since.
    pub fn tab_taken(&self, chat: &str) {
        self.set_hold(chat, |_, now| if now.taken() { now } else { Hold::Browser });
    }

    /// The person used the app the agent drives, or the agent has read it again since. An app the agent
    /// has left is not what it does now, and the computer host keeps it out of that one by itself.
    pub fn touched(&self, chat: &str, touched: bool) -> bool {
        self.set_hold(chat, |in_app, now| match (now, touched) {
            (Hold::Free, true) if in_app => Hold::Touched,
            (Hold::Touched, false) => Hold::Free,
            _ => now,
        })
    }

    fn set_hold(&self, chat: &str, next: impl FnOnce(bool, Hold) -> Hold) -> bool {
        let mut changed = false;
        self.change_current(chat, |session, waits| {
            if !session.state.over() {
                let next = next(in_app(session), waits.hold);
                changed = waits.hold != next;
                waits.hold = next;
            }
        });
        changed
    }

    /// Whether the person keeps the browser and the apps until they hand them back.
    pub fn taken(&self, chat: &str) -> bool {
        self.chats()
            .get(chat)
            .is_some_and(|chat| chat.waits.hold.taken())
    }

    /// Returns once the person does not keep it. True when that took a wait.
    pub async fn wait_until_free(&self, chat: &str) -> bool {
        let mut seen = self.watch(chat);
        let mut waited = false;
        while self.taken(chat) {
            waited = true;
            if seen.changed().await.is_err() {
                break;
            }
        }
        waited
    }

    /// What the desktop app saw. True when that changed who has the browser and the apps, or that the
    /// person is in the agent's app.
    pub fn report(&self, chat: &str, report: &ControlReport) -> bool {
        match report {
            // A tab the agent has left is not what it does now: the app keeps it out of that one, and says
            // so once the agent comes back for it.
            ControlReport::Took => self.set_hold(chat, |in_app, now| {
                if in_app || now.taken() {
                    now
                } else {
                    Hold::Browser
                }
            }),
            ControlReport::GaveBack => self.set_hold(chat, |_, now| match now {
                Hold::Browser => Hold::Free,
                _ => now,
            }),
            ControlReport::TouchedApp => self.touched(chat, true),
            ControlReport::LeftApp => self.touched(chat, false),
            ControlReport::Moved { tab, origin } => {
                self.change_current(chat, |session, _| match &mut session.place {
                    Some(ControlPlace::Browser {
                        tab: shown,
                        origin: now,
                    }) if shown == tab => now.clone_from(origin),
                    _ => {}
                });
                false
            }
            ControlReport::Closed { .. } => false,
        }
    }

    /// The app that shows the browser is gone, and every tab with it.
    pub fn browser_gone(&self) {
        for chat in self.live() {
            self.report(&chat, &ControlReport::GaveBack);
        }
    }

    /// Ends it for the rest of the turn.
    pub fn stop(&self, chat: &str) {
        let stopped = self.change_current(chat, |session, _| {
            if !session.state.over() {
                session.state = ControlState::Stopped;
            }
        });
        if stopped {
            self.save(chat);
        }
    }

    fn change_current(
        &self,
        chat: &str,
        change: impl FnOnce(&mut ControlSession, &mut Waits),
    ) -> bool {
        self.current(chat)
            .is_some_and(|session| self.change(chat, &session.turn, change))
    }

    pub fn state(&self, chat: &str, turn: &str) -> Option<ControlState> {
        self.current(chat)
            .filter(|session| session.turn == turn)
            .map(|session| session.state)
    }

    pub fn turn_ended(&self, chat: &str, turn: &str) {
        self.change(chat, turn, |session, waits| {
            waits.asks.clear();
            waits.hold = Hold::Free;
            waits.ended = true;
            waits.settle(session);
            end_session(session);
        });
        self.save(chat);
    }

    fn chat_dir(&self, chat: &str) -> PathBuf {
        self.dir.join(file_name(chat))
    }

    fn picture_file(&self, chat: &str, turn: &str, seq: u32) -> PathBuf {
        self.chat_dir(chat)
            .join(file_name(turn))
            .join(format!("{seq}.jpg"))
    }

    fn save(&self, chat: &str) {
        let Some(session) = self.current(chat) else {
            return;
        };
        let dir = self.chat_dir(chat).join(file_name(&session.turn));
        let saved = std::fs::create_dir_all(&dir)
            .map_err(|error| error.to_string())
            .and_then(|()| serde_json::to_vec(&*session).map_err(|error| error.to_string()))
            .and_then(|body| {
                std::fs::write(dir.join(SESSION_FILE), body).map_err(|error| error.to_string())
            });
        if let Err(error) = saved {
            tracing::warn!(chat = %chat, %error, "control session not saved");
        }
        self.trim(chat, &dir);
    }

    fn trim(&self, chat: &str, keep: &Path) {
        let mut turns: Vec<(std::time::SystemTime, u64, PathBuf)> =
            std::fs::read_dir(self.chat_dir(chat))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| {
                    let bytes = std::fs::read_dir(entry.path())
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter_map(|file| file.metadata().ok())
                        .map(|meta| meta.len())
                        .sum();
                    let at = entry
                        .metadata()
                        .and_then(|meta| meta.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    (at, bytes, entry.path())
                })
                .collect();
        turns.sort();
        let mut total: u64 = turns.iter().map(|(_, bytes, _)| bytes).sum();
        for (_, bytes, path) in turns {
            if total <= CHAT_MAX_BYTES {
                break;
            }
            if path != keep && std::fs::remove_dir_all(&path).is_ok() {
                total -= bytes;
            }
        }
    }

    /// The session of a turn, running or long over.
    pub fn recorded(&self, chat: &str, turn: &str) -> Shown {
        if let Some(live) = self.current(chat).filter(|session| session.turn == turn) {
            return Some(live);
        }
        let mut session = self.read(chat, turn)?;
        // Nothing runs it any more: the engine went away in the middle of the turn.
        end_session(&mut session);
        Some(Arc::new(session))
    }

    fn read(&self, chat: &str, turn: &str) -> Option<ControlSession> {
        let file = self.chat_dir(chat).join(file_name(turn)).join(SESSION_FILE);
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    /// The picture of what a step left when it ended at `ended_ms`, while its turn is still the chat's
    /// current one. One long scroll ends several times, and an earlier view can come after a later end.
    pub fn add_picture(&self, chat: &str, turn: &str, seq: u32, ended_ms: i64, jpeg: &[u8]) {
        let kept = self.change(chat, turn, |session, _| {
            let ended =
                |step: &&mut ControlStep| step.seq == seq && step.ended_ms == Some(ended_ms);
            if let Some(step) = session.steps.iter_mut().find(ended)
                && self.write_picture(chat, turn, seq, jpeg)
            {
                step.picture = true;
            }
        });
        if kept {
            self.save(chat);
        }
    }

    fn write_picture(&self, chat: &str, turn: &str, seq: u32, jpeg: &[u8]) -> bool {
        let file = self.picture_file(chat, turn, seq);
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, jpeg));
        if let Err(error) = &written {
            tracing::warn!(chat = %chat, %error, "control step picture not kept");
        }
        written.is_ok()
    }

    pub fn picture(&self, chat: &str, turn: &str, seq: u32) -> Option<ControlPicture> {
        let bytes = std::fs::read(self.picture_file(chat, turn, seq)).ok()?;
        Some(ControlPicture {
            mime: "image/jpeg".into(),
            data: BASE64.encode(bytes),
        })
    }

    /// The chat is deleted: its record goes with it.
    pub fn forget(&self, chat: &str) {
        self.chats().remove(chat);
        let dir = self.chat_dir(chat);
        if dir.exists()
            && let Err(error) = std::fs::remove_dir_all(&dir)
        {
            tracing::warn!(chat = %chat, %error, "control pictures not deleted");
        }
    }

    /// Records of chats deleted while the engine was off. `gone` says a chat id is deleted.
    pub fn sweep(&self, gone: impl Fn(&str) -> bool) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let chat = std::fs::read_dir(entry.path())
                .into_iter()
                .flatten()
                .flatten()
                .find_map(|turn| std::fs::read(turn.path().join(SESSION_FILE)).ok())
                .and_then(|body| serde_json::from_slice::<ControlSession>(&body).ok())
                .map(|session| session.chat_id);
            if let Some(chat) = chat.filter(|chat| gone(chat)) {
                self.forget(&chat);
            }
        }
    }
}

impl StepGuard {
    pub fn seq(&self) -> u32 {
        self.seq
    }

    fn change(&self, change: impl FnOnce(&mut ControlStep)) {
        self.sessions.change(&self.chat, &self.turn, |session, _| {
            if let Some(step) = session.steps.iter_mut().find(|step| step.seq == self.seq) {
                change(step);
            }
        });
    }

    /// A better name for the running step, once the page or the app has given it.
    pub fn set_label(&self, label: &str) {
        self.change(|step| step.label = short(label));
    }

    /// Where it really ran, when that is known only after it began.
    pub fn set_place(&self, place: ControlPlace) {
        self.change(|step| step.at = place.name().to_owned());
        self.sessions.set_place(&self.chat, &self.turn, place);
    }

    /// It is over, as of the time this returns. `label` in the past tense; `picture` is a JPEG of what it
    /// left on screen.
    pub fn finish(mut self, outcome: StepOutcome, label: &str, picture: Option<&[u8]>) -> i64 {
        self.end(outcome, Some(label), picture)
    }

    fn end(&mut self, outcome: StepOutcome, label: Option<&str>, picture: Option<&[u8]>) -> i64 {
        self.ended = true;
        let ended_ms = crate::now_ms();
        let kept = picture.is_some_and(|jpeg| {
            self.sessions
                .write_picture(&self.chat, &self.turn, self.seq, jpeg)
        });
        self.change(|step| {
            step.outcome = outcome;
            step.ended_ms = Some(ended_ms);
            step.picture = kept;
            if let Some(label) = label {
                step.label = short(label);
            }
        });
        // Each step, not only the last: a restart mid-turn would leave pictures nothing names.
        self.sessions.save(&self.chat);
        ended_ms
    }
}

impl Drop for StepGuard {
    fn drop(&mut self) {
        if !self.ended {
            self.end(StepOutcome::Failed, None, None);
        }
    }
}

fn end_session(session: &mut ControlSession) {
    for step in &mut session.steps {
        if step.outcome == StepOutcome::Running {
            step.outcome = StepOutcome::Failed;
            step.ended_ms = Some(crate::now_ms());
        }
    }
    session.asks = None;
    if !session.state.over() {
        session.state = ControlState::Done;
    }
}

/// A step's picture out of any image the app or the driver sent, in base64.
pub fn step_jpeg(encoded: &str) -> Option<Vec<u8>> {
    use image::ImageFormat;
    if encoded.len() > PICTURE_MAX_ENCODED {
        return None;
    }
    let bytes = BASE64.decode(encoded).ok()?;
    let format = image::guess_format(&bytes).ok()?;
    let image = image::load_from_memory_with_format(&bytes, format).ok()?;
    let fits = image.width().max(image.height()) <= PICTURE_MAX_SIDE;
    if fits && format == ImageFormat::Jpeg {
        return Some(bytes);
    }
    let image = if fits {
        image
    } else {
        image.thumbnail(PICTURE_MAX_SIDE, PICTURE_MAX_SIDE)
    };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, PICTURE_QUALITY)
        .encode_image(&image.into_rgb8())
        .ok()?;
    Some(jpeg)
}

fn short(label: &str) -> String {
    let flat = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= CONTROL_LABEL_MAX {
        return flat;
    }
    let mut cut: String = flat.chars().take(CONTROL_LABEL_MAX - 1).collect();
    cut.push('…');
    cut
}

fn file_name(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= 100
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if plain {
        return id.to_owned();
    }
    use sha2::Digest as _;
    format!("x{:x}", sha2::Sha256::digest(id.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(origin: &str) -> ControlPlace {
        ControlPlace::Browser {
            tab: "t1".into(),
            origin: Some(origin.into()),
        }
    }

    #[test]
    fn a_turn_keeps_its_steps_and_pictures_after_it_ends_and_loses_them_with_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let seen = sessions.watch("chat");
        assert!(seen.borrow().is_none());

        let open = sessions.begin(
            "chat",
            "m-1",
            site("https://shop.example"),
            "Opening shop.example",
        );
        assert_eq!(sessions.state("chat", "m-1"), Some(ControlState::Running));
        open.finish(StepOutcome::Ok, "Opened shop.example", Some(b"jpeg"));
        drop(sessions.begin("chat", "m-1", app("Calculator"), "Clicking"));
        sessions.turn_ended("chat", "m-1");

        let live = seen.borrow().clone().unwrap();
        assert_eq!(live.state, ControlState::Done);
        assert_eq!(
            (live.steps[0].at.as_str(), live.steps[0].label.as_str()),
            ("shop.example", "Opened shop.example")
        );
        assert_eq!(
            (live.steps[1].at.as_str(), live.steps[1].outcome),
            ("Calculator", StepOutcome::Failed)
        );
        assert!(live.steps[0].picture && !live.steps[1].picture);

        let next = sessions.begin(
            "chat",
            "m-2",
            site("https://b.example"),
            "Opening b.example",
        );
        assert_eq!(next.seq(), 0, "each turn counts its own steps");
        assert!(seen.borrow().as_ref().unwrap().version > live.version);
        assert_eq!(
            sessions.recorded("chat", "m-1").as_deref(),
            Some(&*live),
            "an older turn is read back"
        );
        assert_eq!(
            sessions.picture("chat", "m-1", 0).unwrap().data,
            BASE64.encode("jpeg")
        );

        sessions.forget("chat");
        assert!(
            sessions.recorded("chat", "m-1").is_none()
                && sessions.picture("chat", "m-1", 0).is_none()
        );
    }

    fn app(name: &str) -> ControlPlace {
        ControlPlace::App {
            name: name.into(),
            bundle_id: None,
        }
    }

    #[test]
    fn the_person_holds_and_stops_it_and_a_late_step_cannot_undo_that() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let state = || sessions.state("chat", "m-1").unwrap();
        let step = sessions.begin("chat", "m-1", site("https://a.example"), "Clicking");
        sessions.set_asking("chat", "m-1", Some("r1"));
        assert_eq!(
            (state(), sessions.current("chat").unwrap().asks.as_deref()),
            (ControlState::Asking, Some("r1"))
        );
        sessions.set_asking("chat", "m-1", None);
        sessions.hold("chat", true);
        assert_eq!(state(), ControlState::Held);
        sessions.hold("chat", false);
        assert_eq!(state(), ControlState::Running);
        sessions.stop("chat");
        sessions.hold("chat", true);
        sessions.set_asking("chat", "m-1", Some("r2"));
        step.finish(StepOutcome::Refused, "Clicked", None);
        assert_eq!(state(), ControlState::Stopped);
        sessions.turn_ended("chat", "m-1");
        assert_eq!(
            state(),
            ControlState::Stopped,
            "a stopped turn stays stopped"
        );
    }

    #[tokio::test]
    async fn waiting_on_the_person_is_no_part_of_a_step_and_an_app_they_touched_holds_nobody_back()
    {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let shown = || {
            let now = sessions.current("chat").unwrap();
            (now.state, now.asks.clone())
        };
        sessions.set_asking("chat", "m-1", Some("r1"));
        assert_eq!(shown(), (ControlState::Asking, Some("r1".into())));
        assert!(sessions.current("chat").unwrap().steps.is_empty());
        let step = sessions.begin("chat", "m-1", site("https://a.example"), "Clicking");
        sessions.set_asking("chat", "m-1", Some("r2"));
        std::thread::sleep(std::time::Duration::from_millis(400));
        sessions.answered("chat", "r1");
        assert_eq!(shown(), (ControlState::Asking, Some("r2".into())));
        assert!(sessions.hold("chat", true));
        sessions.answered("chat", "r2");
        assert_eq!(shown(), (ControlState::Held, None));
        assert!(sessions.hold("chat", false));
        assert_eq!(shown().0, ControlState::Running);
        step.finish(StepOutcome::Ok, "Clicked", None);
        let step = sessions.current("chat").unwrap().steps[0].clone();
        assert!(step.ended_ms.unwrap() - step.started_ms < 400, "{step:?}");

        drop(sessions.begin("chat", "m-1", app("Numbers"), "Typing"));
        assert!(sessions.touched("chat", true));
        assert_eq!(shown().0, ControlState::Held);
        assert!(!sessions.wait_until_free("chat").await);
        assert!(sessions.hold("chat", true));
        assert!(!sessions.touched("chat", false), "only they hand it back");
        let waiting = tokio::spawn({
            let sessions = sessions.clone();
            async move { sessions.wait_until_free("chat").await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        sessions.stop("chat");
        assert!(waiting.await.unwrap());
        assert_eq!(shown().0, ControlState::Stopped);
    }

    #[test]
    fn what_the_person_does_where_the_agent_is_not_takes_nothing_from_it() {
        use ControlReport::{Closed, GaveBack, LeftApp, Took, TouchedApp};
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let now = || {
            (
                sessions.state("chat", "m-1").unwrap(),
                sessions.taken("chat"),
            )
        };
        let goes_to = |place| drop(sessions.begin("chat", "m-1", place, "Clicking"));
        let shop = || site("https://shop.example");
        const RUNS: (ControlState, bool) = (ControlState::Running, false);
        const TAKEN: (ControlState, bool) = (ControlState::Held, true);

        goes_to(app("Numbers"));
        assert!(!sessions.report("chat", &Took), "a tab it left");
        assert_eq!(now(), RUNS);
        assert!(sessions.report("chat", &TouchedApp));
        assert_eq!(now(), (ControlState::Held, false));
        goes_to(shop());
        assert_eq!(now(), RUNS, "it left what they touched");
        assert!(!sessions.report("chat", &TouchedApp), "an app it left");
        assert_eq!(now(), RUNS);

        assert!(sessions.report("chat", &Took));
        let tab = || "t1".to_owned();
        for other in [LeftApp, Closed { tab: tab() }] {
            assert!(!sessions.report("chat", &other), "{other:?}");
            assert_eq!(now(), TAKEN, "{other:?}");
        }
        // A step that was let through before they took the tab.
        goes_to(app("Numbers"));
        assert!(sessions.report("chat", &GaveBack));
        assert_eq!(now(), RUNS);

        // From the card, while the agent is in an app: tabs they give back or close do not end it.
        assert!(sessions.hold("chat", true));
        assert!(!sessions.report("chat", &GaveBack));
        sessions.browser_gone();
        assert_eq!(now(), TAKEN);
        assert!(sessions.hold("chat", false));

        sessions.tab_taken("chat");
        assert_eq!(now(), TAKEN);
        sessions.browser_gone();
        assert_eq!(now(), RUNS);
    }

    #[test]
    fn a_question_opens_a_parked_turn_again_only_while_it_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let state = || sessions.state("chat", "m-1").unwrap();
        let step = || drop(sessions.begin("chat", "m-1", app("Numbers"), "Typing"));
        step();
        sessions.turn_ended("chat", "m-1");
        assert_eq!(state(), ControlState::Done);
        sessions.set_asking("chat", "m-1", Some("r1"));
        let asks = sessions.current("chat").unwrap().asks.clone();
        assert_eq!(
            (state(), asks.as_deref()),
            (ControlState::Asking, Some("r1"))
        );
        sessions.answered("chat", "r1");
        assert_eq!(
            state(),
            ControlState::Done,
            "a late one leaves nothing open"
        );
        step();
        sessions.set_asking("chat", "m-1", Some("r2"));
        sessions.answered("chat", "r2");
        assert_eq!(state(), ControlState::Running);
    }

    #[test]
    fn a_turn_cut_off_by_a_restart_reads_as_over_and_goes_on_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let begin = |sessions: &Arc<ControlSessions>| {
            sessions.begin("chat", "m-1", site("https://a.example"), "Scrolling")
        };
        let before = ControlSessions::new(dir.path());
        let ended = begin(&before).finish(StepOutcome::Ok, "Scrolled", None);
        before.add_picture("chat", "m-1", 0, ended, b"jpeg");
        let after = ControlSessions::new(dir.path());
        let cut = after.recorded("chat", "m-1").unwrap();
        assert_eq!(
            (cut.state, cut.steps[0].picture),
            (ControlState::Done, true)
        );
        let next = begin(&after);
        assert_eq!(next.seq(), 1);
        next.finish(StepOutcome::Ok, "Scrolled", None);
        let more = after.go_on("chat", "m-1", "Scrolled", "Scrolling").unwrap();
        assert_eq!(more.seq(), 1, "one long scroll is one step");
        more.finish(StepOutcome::Failed, "Scrolling", None);
        assert!(
            after
                .go_on("chat", "m-1", "Scrolled", "Scrolling")
                .is_none()
        );
    }

    #[test]
    fn a_long_scroll_shows_its_last_view_and_not_an_earlier_one_that_came_late() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        let shown = || {
            let session = sessions.current("chat").unwrap();
            (session.version, session.steps[0].picture)
        };
        let step = sessions.begin("chat", "m-1", app("Numbers"), "Scrolling");
        let first = step.finish(StepOutcome::Ok, "Scrolled", None);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let more = sessions.go_on("chat", "m-1", "Scrolled", "Scrolling");
        let last = more.unwrap().finish(StepOutcome::Ok, "Scrolled", None);
        let before = shown();
        sessions.add_picture("chat", "m-1", 0, first, b"first");
        assert_eq!(shown(), before);
        sessions.add_picture("chat", "m-1", 0, last, b"last");
        assert_eq!(shown(), (before.0 + 1, true), "who watches is told");
        let picture = sessions.picture("chat", "m-1", 0).unwrap().data;
        assert_eq!(picture, BASE64.encode("last"));
    }

    #[test]
    fn a_long_turn_drops_its_oldest_steps_and_their_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        for _ in 0..CONTROL_MAX_STEPS + 2 {
            sessions
                .begin("chat", "m-1", site("https://a.example"), "Clicking")
                .finish(StepOutcome::Ok, "Clicked", Some(b"x"));
        }
        let session = sessions.current("chat").unwrap();
        assert_eq!(
            (session.steps.len(), session.dropped),
            (CONTROL_MAX_STEPS, 2)
        );
        assert_eq!(session.steps[0].seq, 2);
        assert!(sessions.picture("chat", "m-1", 1).is_none());
        assert!(sessions.picture("chat", "m-1", 2).is_some());
    }

    #[test]
    fn records_of_chats_deleted_meanwhile_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = ControlSessions::new(dir.path());
        for chat in ["gone", "kept"] {
            drop(sessions.begin(chat, "m-1", site("https://a.example"), "Clicking"));
            sessions.turn_ended(chat, "m-1");
        }
        let later = ControlSessions::new(dir.path());
        later.sweep(|chat| chat == "gone");
        assert!(later.recorded("gone", "m-1").is_none());
        assert!(later.recorded("kept", "m-1").is_some());
    }
}
