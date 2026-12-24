use std::sync::Arc;

use zeron_client as zc;
use zeron_proto::threads;

use super::CoreClient;
use super::session::SessionHandle;
use super::types::CoreResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SubagentState {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SubagentRow {
    pub id: String,
    pub chat_id: Option<String>,
    pub device_name: Option<String>,
    pub harness: Option<String>,
    pub asks: bool,
    pub doc_id: Option<String>,
    pub title: String,
    pub model: Option<String>,
    pub kind: Option<String>,
    pub state: SubagentState,
    pub tail: Option<String>,
    pub started_at_ms: i64,
}

impl From<zc::SubagentInfo> for SubagentRow {
    fn from(s: zc::SubagentInfo) -> Self {
        let (chat_id, device_name, harness, asks) = match s.origin {
            zc::SubagentOrigin::Native => (None, None, None, false),
            zc::SubagentOrigin::Delegated { chat_id, device_name, harness, asks, .. } => (Some(chat_id), device_name, harness, asks),
        };
        Self {
            chat_id,
            device_name,
            harness,
            asks,
            id: s.id,
            doc_id: s.doc_id,
            title: s.title,
            model: s.model,
            kind: s.kind,
            state: match s.state {
                zc::SubagentState::Running => SubagentState::Running,
                zc::SubagentState::Done => SubagentState::Done,
                zc::SubagentState::Failed => SubagentState::Failed,
            },
            tail: s.tail,
            started_at_ms: s.started_at_ms,
        }
    }
}

#[uniffi::export]
impl SessionHandle {
    pub fn subagents(&self) -> Vec<SubagentRow> {
        self.inner
            .subagents()
            .into_iter()
            .map(Into::into)
            .collect()
    }
}

#[uniffi::export]
impl CoreClient {
    /// A new thread of the person's from a chat, which it reads.
    pub fn new_thread(&self, from: String) -> CoreResult<String> {
        Ok(self.client.new_thread(&from)?)
    }

    /// `/btw`: a new thread asked `prompt`, or without one the last thread asked in today.
    pub fn open_thread(&self, from: String, prompt: Option<String>) -> CoreResult<String> {
        Ok(self.client.open_thread(&from, prompt)?)
    }

    pub fn change_thread(&self, chat_id: String, change: ThreadChange) -> CoreResult<()> {
        Ok(self.client.change_thread(&chat_id, change.into())?)
    }

    pub async fn fork_side_chat(&self, source_id: String) -> CoreResult<String> {
        let client = self.client.clone();
        zc::runtime::run(async move { client.fork_side_chat(&source_id).await })
            .await
            .map_err(Into::into)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ThreadMark {
    Asks,
    Done,
    Failed,
    Working,
    Planned,
    Unseen,
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ThreadChange {
    TakeOver,
    HandOver,
    Keep,
    PutBack,
}

impl From<ThreadChange> for threads::ThreadChange {
    fn from(change: ThreadChange) -> Self {
        match change {
            ThreadChange::TakeOver => Self::TakeOver,
            ThreadChange::HandOver => Self::HandOver,
            ThreadChange::Keep => Self::Keep,
            ThreadChange::PutBack => Self::PutBack,
        }
    }
}

impl From<threads::ThreadChange> for ThreadChange {
    fn from(change: threads::ThreadChange) -> Self {
        match change {
            threads::ThreadChange::TakeOver => Self::TakeOver,
            threads::ThreadChange::HandOver => Self::HandOver,
            threads::ThreadChange::Keep => Self::Keep,
            threads::ThreadChange::PutBack => Self::PutBack,
        }
    }
}

/// What a thread's menu says for a change.
#[uniffi::export]
pub fn thread_change_words(change: ThreadChange) -> String {
    threads::ThreadChange::from(change).words().to_owned()
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ThreadLine {
    pub key: String,
    pub chat_id: Option<String>,
    pub title: String,
    pub line: String,
    pub mark: ThreadMark,
    pub at_ms: Option<i64>,
    /// The person leads it; the rest work for this chat.
    pub yours: bool,
    pub can_stop: bool,
    pub can_archive: bool,
    /// What its menu changes about it, in order.
    pub changes: Vec<ThreadChange>,
    /// A batch's own threads; empty for a thread.
    pub batch: Vec<ThreadLine>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ThreadGroup {
    pub title: String,
    /// The person's own threads: a new one starts here.
    pub yours: bool,
    pub lines: Vec<ThreadLine>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ThreadList {
    pub groups: Vec<ThreadGroup>,
    pub archived: u32,
}

impl From<zc::ThreadLine> for ThreadLine {
    fn from(l: zc::ThreadLine) -> Self {
        Self {
            key: l.key,
            chat_id: l.chat_id,
            title: l.title,
            line: l.line,
            mark: match l.mark {
                zc::ThreadMark::Asks => ThreadMark::Asks,
                zc::ThreadMark::Done => ThreadMark::Done,
                zc::ThreadMark::Failed => ThreadMark::Failed,
                zc::ThreadMark::Working => ThreadMark::Working,
                zc::ThreadMark::Planned => ThreadMark::Planned,
                zc::ThreadMark::Unseen => ThreadMark::Unseen,
                zc::ThreadMark::Quiet => ThreadMark::Quiet,
            },
            at_ms: l.at_ms,
            yours: l.yours,
            can_stop: l.can_stop,
            can_archive: l.can_archive,
            changes: l.changes.into_iter().map(Into::into).collect(),
            batch: l.batch.into_iter().map(Into::into).collect(),
        }
    }
}

#[uniffi::export]
impl CoreClient {
    /// The threads of a chat: sections, order and words, as every app shows them.
    pub fn threads_of(&self, chat_id: String) -> ThreadList {
        let list = self.client.threads_of(&chat_id);
        ThreadList {
            groups: list
                .groups
                .into_iter()
                .map(|g| ThreadGroup {
                    title: g.title.to_owned(),
                    yours: g.section == threads::ThreadSection::Yours,
                    lines: g.lines.into_iter().map(Into::into).collect(),
                })
                .collect(),
            archived: list.archived,
        }
    }
}

pub(crate) struct SubagentFollow(#[allow(dead_code)] pub(crate) zc::SubagentWatch);

pub(crate) fn follow_subagent(
    client: &CoreClient,
    chat_id: &str,
    doc_id: &str,
    frozen: bool,
    sink: Arc<dyn zc::SubagentSink>,
) -> Option<SubagentFollow> {
    client
        .client
        .watch_subagent(chat_id, doc_id, frozen, sink)
        .ok()
        .map(SubagentFollow)
}
