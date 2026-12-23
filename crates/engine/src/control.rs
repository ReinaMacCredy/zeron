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

type Shown = Option<Arc<ControlSession>>;

pub struct ControlSessions {
    dir: PathBuf,
    chats: Mutex<HashMap<String, watch::Sender<Shown>>>,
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

    fn chats(&self) -> MutexGuard<'_, HashMap<String, watch::Sender<Shown>>> {
        self.chats.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn watch(&self, chat: &str) -> watch::Receiver<Shown> {
        self.chats()
            .entry(chat.to_owned())
            .or_insert_with(|| watch::channel(None).0)
            .subscribe()
    }

    pub fn current(&self, chat: &str) -> Shown {
        self.chats().get(chat).and_then(|tx| tx.borrow().clone())
    }

    /// Changes the session of `turn`, if it is still the chat's current one.
    fn change(&self, chat: &str, turn: &str, change: impl FnOnce(&mut ControlSession) -> bool) {
        let chats = self.chats();
        let Some(tx) = chats.get(chat) else { return };
        tx.send_if_modified(|shown| {
            let Some(now) = shown.as_ref().filter(|session| session.turn == turn) else {
                return false;
            };
            let mut next = ControlSession::clone(now);
            if !change(&mut next) {
                return false;
            }
            next.version += 1;
            *shown = Some(Arc::new(next));
            true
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
        {
            let mut chats = self.chats();
            let tx = chats
                .entry(chat.to_owned())
                .or_insert_with(|| watch::channel(None).0);
            tx.send_modify(|shown| {
                let mut session = match shown.as_deref() {
                    Some(now) if now.turn == turn => now.clone(),
                    before => ControlSession {
                        chat_id: chat.to_owned(),
                        turn: turn.to_owned(),
                        version: before.map_or(0, |before| before.version),
                        state: ControlState::Running,
                        place: None,
                        asks: None,
                        steps: Vec::new(),
                        dropped: 0,
                    },
                };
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
                if session.state == ControlState::Done {
                    session.state = ControlState::Running;
                }
                session.place = Some(place);
                session.version += 1;
                *shown = Some(Arc::new(session));
            });
        }
        StepGuard {
            sessions: self.clone(),
            chat: chat.to_owned(),
            turn: turn.to_owned(),
            seq,
            ended: false,
        }
    }

    pub fn set_place(&self, chat: &str, turn: &str, place: ControlPlace) {
        self.change(chat, turn, |session| {
            let moved = session.place.as_ref() != Some(&place);
            session.place = Some(place);
            moved
        });
    }

    /// A question of this turn's opens, or closes with None.
    pub fn set_asking(&self, chat: &str, turn: &str, request: Option<&str>) {
        self.change(chat, turn, |session| {
            if session.state.over() || session.asks.as_deref() == request {
                return false;
            }
            session.asks = request.map(str::to_owned);
            session.state = match (request, session.state) {
                (Some(_), _) => ControlState::Asking,
                (None, ControlState::Asking) => ControlState::Running,
                (None, state) => state,
            };
            true
        });
    }

    /// The person takes the tab or the app, or hands it back.
    pub fn hold(&self, chat: &str, held: bool) {
        self.set_current(chat, |state| match (state, held) {
            (ControlState::Running | ControlState::Asking, true) => Some(ControlState::Held),
            (ControlState::Held, false) => Some(ControlState::Running),
            _ => None,
        });
    }

    pub fn report(&self, chat: &str, report: ControlReport) {
        match report {
            ControlReport::Took => self.hold(chat, true),
            ControlReport::GaveBack => self.hold(chat, false),
            ControlReport::Moved { tab, origin } => {
                let Some(session) = self.current(chat) else {
                    return;
                };
                if matches!(&session.place, Some(ControlPlace::Browser { tab: now, .. }) if *now == tab)
                {
                    self.set_place(chat, &session.turn, ControlPlace::Browser { tab, origin });
                }
            }
            ControlReport::Closed { .. } => {}
        }
    }

    /// Ends it for the rest of the turn.
    pub fn stop(&self, chat: &str) {
        self.set_current(chat, |state| {
            (!state.over()).then_some(ControlState::Stopped)
        });
    }

    fn set_current(&self, chat: &str, next: impl FnOnce(ControlState) -> Option<ControlState>) {
        let Some(turn) = self.current(chat).map(|session| session.turn.clone()) else {
            return;
        };
        self.change(chat, &turn, |session| match next(session.state) {
            Some(state) => {
                session.state = state;
                session.asks = session
                    .asks
                    .take()
                    .filter(|_| state == ControlState::Asking);
                true
            }
            None => false,
        });
        if self
            .current(chat)
            .is_some_and(|session| session.state.over())
        {
            self.save(chat);
        }
    }

    pub fn state(&self, chat: &str, turn: &str) -> Option<ControlState> {
        self.current(chat)
            .filter(|session| session.turn == turn)
            .map(|session| session.state)
    }

    pub fn turn_ended(&self, chat: &str, turn: &str) {
        self.change(chat, turn, |session| {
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
            true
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
        let file = self.chat_dir(chat).join(file_name(turn)).join(SESSION_FILE);
        let session: ControlSession = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        Some(Arc::new(session))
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

    fn change(&self, change: impl FnOnce(&mut ControlStep) -> bool) {
        self.sessions.change(&self.chat, &self.turn, |session| {
            session
                .steps
                .iter_mut()
                .find(|step| step.seq == self.seq)
                .is_some_and(change)
        });
    }

    /// A better name for the running step, once the page or the app has given it.
    pub fn set_label(&self, label: &str) {
        self.change(|step| {
            let label = short(label);
            let changed = step.label != label;
            step.label = label;
            changed
        });
    }

    /// Where it really ran, when that is known only after it began.
    pub fn set_place(&self, place: ControlPlace) {
        let at = place.name().to_owned();
        self.change(|step| std::mem::replace(&mut step.at, at.clone()) != at);
        self.sessions.set_place(&self.chat, &self.turn, place);
    }

    /// It is over. `label` in the past tense; `picture` is a JPEG of what it left on screen.
    pub fn finish(mut self, outcome: StepOutcome, label: &str, picture: Option<&[u8]>) {
        self.end(outcome, Some(label), picture);
    }

    fn end(&mut self, outcome: StepOutcome, label: Option<&str>, picture: Option<&[u8]>) {
        self.ended = true;
        let kept = picture.is_some_and(|bytes| {
            let file = self.sessions.picture_file(&self.chat, &self.turn, self.seq);
            let written = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, bytes));
            if let Err(error) = &written {
                tracing::warn!(chat = %self.chat, %error, "control step picture not kept");
            }
            written.is_ok()
        });
        self.change(|step| {
            step.outcome = outcome;
            step.ended_ms = Some(crate::now_ms());
            step.picture = kept;
            if let Some(label) = label {
                step.label = short(label);
            }
            true
        });
        // Each step, not only the last: a restart mid-turn would leave pictures nothing names.
        self.sessions.save(&self.chat);
    }
}

impl Drop for StepGuard {
    fn drop(&mut self) {
        if !self.ended {
            self.end(StepOutcome::Failed, None, None);
        }
    }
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
        let calc = ControlPlace::App {
            name: "Calculator".into(),
            bundle_id: None,
        };
        drop(sessions.begin("chat", "m-1", calc, "Clicking"));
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
