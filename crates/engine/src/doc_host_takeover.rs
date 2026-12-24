use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::watch;
use zeron_proto::{Chat, Session, UserInputQuestion};

use super::delegation::{TITLE_CHARS, one_line, question_lines};
use super::*;
use crate::takeover::{CLOSE_WAIT, Change, Relay, Takeover, TakeoverView};

pub type SettleDays = Arc<dyn Fn() -> u32 + Send + Sync>;

const FOLDED_TAIL: &str = "Read a thread with read_thread before acting on it; `takeover` with action \"status\" repeats the rules. When nothing here needs you, end your turn: the next change wakes you.";

impl DocHost {
    pub fn set_takeover(&self, takeover: Takeover, settle_days: SettleDays) {
        let _ = self.inner.takeover.set((takeover, settle_days));
    }

    pub(crate) fn takeover(&self) -> Option<&Takeover> {
        self.inner.takeover.get().map(|(takeover, _)| takeover)
    }

    fn takeover_or_fail(&self) -> Result<&Takeover, EngineError> {
        self.takeover()
            .ok_or_else(|| EngineError::Other("takeover not wired".into()))
    }

    pub fn spawn_takeover(
        &self,
        mut chats: watch::Receiver<Vec<Chat>>,
        mut sessions: watch::Receiver<Vec<Session>>,
    ) {
        let Some(takeover) = self.takeover().cloned() else {
            return;
        };
        let host = self.clone();
        self.spawn_worker(async move {
            loop {
                let live = sessions.borrow_and_update().clone();
                chats.borrow_and_update();
                let again = host.look_after(&live).await;
                let sleep = async {
                    match again {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    changed = chats.changed() => if changed.is_err() { return },
                    changed = sessions.changed() => if changed.is_err() { return },
                    _ = takeover.poked() => {}
                    _ = sleep => {}
                }
            }
        });
    }

    fn observe_takeover(
        &self,
        sessions: &[Session],
        flush: bool,
    ) -> Option<(crate::takeover::Observed, Vec<Chat>)> {
        let (takeover, settle_days) = self.inner.takeover.get()?;
        let chats = match takeover.holder() {
            Some(_) => self.workspace()?.read_chats().ok()?,
            None => Vec::new(),
        };
        if let Some(holder) = takeover.holder()
            && !chats.is_empty()
            && !chats.iter().any(|chat| chat.id == holder && !chat.archived)
            && let Err(err) = takeover.release()
        {
            tracing::warn!(error = %err, "ending a takeover whose chat is gone failed");
        }
        let observed = takeover.observe(
            &chats,
            sessions,
            &self.inner.config.device_id,
            settle_days(),
            Utc::now(),
            flush,
        );
        Some((observed, chats))
    }

    async fn look_after(&self, sessions: &[Session]) -> Option<tokio::time::Instant> {
        let (observed, chats) = self.observe_takeover(sessions, true)?;
        if let Some(holder) = observed.holder.as_deref()
            && !observed.changes.is_empty()
        {
            let text = folded_text(&observed.changes, &chats, sessions);
            if let Err(err) = self.post(holder, Post { text, ..Post::default() }).await {
                tracing::warn!(chat = %holder, error = %err, "takeover wake failed");
            }
        }
        observed.again
    }

    pub fn takeover_view(&self) -> TakeoverView {
        let sessions = self
            .sessions()
            .map(|sessions| sessions.watch_sessions().borrow().clone())
            .unwrap_or_default();
        self.observe_takeover(&sessions, false);
        self.takeover().map(Takeover::view).unwrap_or_default()
    }

    pub fn start_takeover(&self, chat_id: &str) -> Result<TakeoverView, EngineError> {
        let takeover = self.takeover_or_fail()?;
        let chats = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired".into()))?
            .read_chats()?;
        let chat = chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .ok_or_else(|| EngineError::Other(format!("no such chat: {chat_id}")))?;
        if chat.device_id != self.inner.config.device_id
            || chat.is_system()
            || chat
                .relation()
                .is_some_and(|r| r.works_for == zeron_proto::threads::WorksFor::Lead)
        {
            return Err(EngineError::Other(
                "only one of the person's own chats on this device takes over their threads".into(),
            ));
        }
        if let Err(holder) = takeover.start(chat_id)? {
            let title = chats
                .iter()
                .find(|chat| chat.id == holder)
                .and_then(|chat| chat.title.as_deref())
                .unwrap_or("Untitled");
            return Err(EngineError::Other(format!(
                "thread {holder} (\"{}\") already holds the takeover: one chat a device. The person releases it there, or from the tab bar",
                one_line(title, TITLE_CHARS)
            )));
        }
        Ok(self.takeover_view())
    }

    pub fn release_takeover(&self, by: Option<&str>) -> Result<TakeoverView, EngineError> {
        let takeover = self.takeover_or_fail()?;
        match (takeover.holder(), by) {
            (None, _) => {}
            (Some(holder), Some(by)) if holder != by => {
                return Err(EngineError::Other(format!(
                    "thread {holder} holds the takeover, not this chat"
                )));
            }
            (Some(_), _) => takeover.release()?,
        }
        Ok(self.takeover_view())
    }

    pub fn note_person_typed(&self, chat_id: &str) {
        if let Some(takeover) = self.takeover()
            && let Err(err) = takeover.person_typed(chat_id, now_ms() as i64)
        {
            tracing::warn!(chat = %chat_id, error = %err, "recording the person's typing failed");
        }
    }

    pub(crate) fn managed_by(&self, chat_id: &str) -> Option<String> {
        let view = self.takeover()?.view();
        view.managed
            .iter()
            .any(|id| id == chat_id)
            .then_some(view.holder)
            .flatten()
    }

    pub async fn close_takeover_tabs(
        &self,
        holder: &str,
        ids: &[String],
    ) -> Result<(Vec<String>, Vec<(String, &'static str)>), EngineError> {
        let takeover = self.takeover_or_fail()?;
        if takeover.holder().as_deref() != Some(holder) {
            return Err(EngineError::Other(
                "only the chat that took over closes the person's tabs".into(),
            ));
        }
        let view = takeover.view();
        let (managed, others): (Vec<String>, Vec<String>) = ids
            .iter()
            .cloned()
            .partition(|id| view.managed.contains(id));
        let mut updates = takeover.watch();
        let (asked, mut kept) = takeover.close_tabs(&managed);
        kept.extend(others.into_iter().map(|id| {
            let why = if view.person.contains(&id) {
                "the person is working in it"
            } else {
                "it is not a thread you look after"
            };
            (id, why)
        }));
        let open = || -> BTreeSet<String> {
            takeover
                .tabs()
                .map(|tabs| tabs.open.into_iter().collect())
                .unwrap_or_default()
        };
        let _ = tokio::time::timeout(CLOSE_WAIT, async {
            while asked.iter().any(|id| open().contains(id)) {
                if updates.changed().await.is_err() {
                    return;
                }
            }
        })
        .await;
        takeover.give_up_closing(&asked);
        let open = open();
        let (still, closed): (Vec<String>, Vec<String>) =
            asked.into_iter().partition(|id| open.contains(id));
        kept.extend(still.into_iter().map(|id| {
            (
                id,
                "the app kept it open: it holds an unsent draft, or the app did not answer in time",
            )
        }));
        Ok((closed, kept))
    }

    pub(crate) fn pending_questions(
        &self,
        chat_id: &str,
        request_id: &str,
    ) -> Option<Vec<UserInputQuestion>> {
        let entries = self.open(chat_id).ok()?.doc.read_entries().ok()?;
        entries
            .iter()
            .flat_map(|e| &e.parts)
            .find_map(|part| match part {
                MessagePart::Input {
                    request_id: rid,
                    questions,
                    resolved: false,
                    ..
                } if rid == request_id => Some(questions.clone()),
                _ => None,
            })
    }

    pub fn relayed_questions(
        &self,
        holder: &str,
        thread: &str,
        request_id: &str,
    ) -> Result<Vec<UserInputQuestion>, EngineError> {
        if self.managed_by(thread).as_deref() != Some(holder) {
            return Err(EngineError::Other(format!(
                "forThread is for a thread this chat manages under a takeover; {thread} is not one"
            )));
        }
        let mut questions = self.pending_questions(thread, request_id).ok_or_else(|| {
            EngineError::Other(format!(
                "thread {thread} has no pending request {request_id}"
            ))
        })?;
        if questions.iter().any(|q| q.kind.is_some()) {
            return Err(EngineError::Other(
                "that is a computer-use consent, foreground or secret request; the person answers it in its own thread".into(),
            ));
        }
        let title = self
            .workspace()
            .and_then(|workspace| workspace.chat(thread).ok().flatten())
            .and_then(|chat| chat.title)
            .unwrap_or_else(|| "Untitled".into());
        let from = format!("From \"{}\":", one_line(&title, TITLE_CHARS));
        for question in &mut questions {
            question.question = format!("{from}\n{}", question.question);
            question.approval = false;
            question.action = None;
            question.quick = false;
        }
        Ok(questions)
    }

    pub fn register_relay(&self, holder: &str, ask: &str, thread: &str, request_id: &str) {
        if let Some(takeover) = self.takeover() {
            takeover.relay(
                holder,
                ask,
                Relay {
                    thread: thread.to_owned(),
                    request: request_id.to_owned(),
                },
            );
        }
    }

    pub fn take_relay(&self, chat_id: &str, request_id: &str) -> Option<Relay> {
        self.takeover()?.take_relay(chat_id, request_id)
    }
}

pub(super) fn managed_input_text(
    asker: &Chat,
    request_id: &str,
    questions: &[UserInputQuestion],
) -> String {
    let title = asker.title.as_deref().unwrap_or("Untitled");
    let mut text = format!(
        "Managed thread {} (\"{}\") is waiting for input, requestId {request_id}:\n",
        asker.id,
        one_line(title, TITLE_CHARS)
    );
    for line in question_lines(questions) {
        text.push_str(&line);
        text.push('\n');
    }
    text.push_str(
        "Answer with respond_to_input (threadId, requestId, answers) when the answer follows from that thread's task or from something the person already decided. A tool approval is yours to give when what it allows can be undone. One that pushes, merges, deletes or sends something out is the person's, and so is any question only they can decide: put it to them with ask_user and forThread (threadId, requestId), which shows them this question word for word and delivers their answer to the thread itself. They see the same question in that thread and may answer first.",
    );
    text
}

fn folded_text(
    changes: &BTreeMap<String, BTreeSet<Change>>,
    chats: &[Chat],
    sessions: &[Session],
) -> String {
    let now = Utc::now();
    let mut text = format!(
        "Takeover: {} managed thread{} changed since your last look.\n",
        changes.len(),
        if changes.len() == 1 { "" } else { "s" }
    );
    for (id, kinds) in changes {
        let title = chats
            .iter()
            .find(|chat| chat.id == *id)
            .and_then(|chat| chat.title.as_deref())
            .unwrap_or("Untitled");
        let session = sessions.iter().find(|session| session.chat_id == *id);
        let what: Vec<&str> = kinds
            .iter()
            .map(|kind| match kind {
                Change::Joined => "now in your care (new, or the person left it)",
                Change::TurnEnded => "a turn ended",
                Change::Errored => "it failed",
            })
            .collect();
        let mut line = format!(
            "- {id} (\"{}\"): {}; {} now",
            one_line(title, TITLE_CHARS),
            what.join(", "),
            zeron_proto::view::thread_status(session, now)
        );
        let subagents = zeron_proto::view::running_subagents(session, now);
        let commands = zeron_proto::view::background_tasks(session, now).len();
        if subagents > 0 {
            line.push_str(&format!(
                ", {subagents} subagent{} running",
                if subagents == 1 { "" } else { "s" }
            ));
        }
        if commands > 0 {
            line.push_str(&format!(
                ", {commands} background command{} running",
                if commands == 1 { "" } else { "s" }
            ));
        }
        text.push_str(&line);
        text.push('\n');
    }
    text.push_str(FOLDED_TAIL);
    text
}
