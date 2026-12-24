//! What a chat is to the one it came from, and the one list of a chat's threads every app draws.
//!
//! There are no kinds of thread. Two facts decide how one behaves: who it works for, and whether it
//! goes with the chat it came from. A new way to start a chat is a preset of the two, never a third.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DoneStatus;
use crate::delegation::DeliveryState;
use crate::entities::{
    Chat, ChatIndicator, ChildKind, DelegationDelivery, DelegationStatus, Session, SessionStatus, TaskStep, ThreadState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorksFor {
    Person,
    /// The chat it came from: it gets the result.
    Lead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartedWith {
    Nothing,
    /// Reads the chat it came from as background.
    Context,
    /// Holds a copy of it.
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relation<'a> {
    pub from: &'a str,
    pub works_for: WorksFor,
    /// Listed under `from` only, and deleted with it.
    pub goes_with: bool,
    pub started_with: StartedWith,
    /// An agent opened it, not the person.
    pub by_agent: bool,
    /// The person took it over from the chat it worked for.
    pub taken: bool,
}

/// A chat's relation as the row stores it, once someone answered for it: opened from a chat by the
/// person, taken over, handed over, kept in the sidebar. A chat without one says it with [`Links`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadRecord {
    pub from: String,
    pub works_for: WorksFor,
    pub goes_with: bool,
    pub started_with: StartedWith,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
}

impl ThreadRecord {
    /// A thread the person opens from `chat`: it reads that chat, and goes with it.
    pub fn opened_from(chat: &str) -> Self {
        Self {
            from: chat.to_owned(),
            works_for: WorksFor::Person,
            goes_with: true,
            started_with: StartedWith::Context,
            by_agent: false,
            taken: false,
        }
    }

    pub fn relation(&self) -> Relation<'_> {
        Relation {
            from: &self.from,
            works_for: self.works_for,
            goes_with: self.goes_with,
            started_with: self.started_with,
            by_agent: self.by_agent,
            taken: self.taken,
        }
    }

    /// The older fields that say the same, for the builds and the code that read only those: read
    /// back through [`Links::relation`] they give these answers, or, where they cannot, ones that
    /// delete nothing.
    pub fn links(&self) -> Links<'_> {
        let from = Some(self.from.as_str());
        let copy = self.started_with == StartedWith::Copy;
        let blank = Links { forked_from: from.filter(|_| copy), ..Links::default() };
        match (self.works_for, self.goes_with) {
            (WorksFor::Lead, _) => Links { created_by: from, child_kind: Some(ChildKind::Subagent), ..blank },
            (WorksFor::Person, true) => match self.started_with {
                StartedWith::Context => Links { sidechat_source: from, ..blank },
                StartedWith::Copy => Links { created_by: from, ..blank },
                StartedWith::Nothing => Links { created_by: from, child_kind: Some(ChildKind::Side), ..blank },
            },
            (WorksFor::Person, false) => Links { created_by: from.filter(|_| !copy), ..blank },
        }
    }

    /// Sets the older fields of `chat` from its record, over whatever a device that had not seen
    /// the record wrote there since.
    pub fn mirror(&self, chat: &mut Chat) {
        let links = self.links();
        chat.created_by_chat_id = links.created_by.map(str::to_owned);
        chat.child_kind = links.child_kind;
        chat.sidechat_source_chat_id = links.sidechat_source.map(str::to_owned);
        chat.forked_from_chat_id = links.forked_from.map(str::to_owned);
        if self.works_for == WorksFor::Person || chat.delegated_by() != Some(self.from.as_str()) {
            chat.delegation = None;
        }
    }
}

/// What the person changes about a thread, from its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadChange {
    /// It works for the person from now on.
    TakeOver,
    /// It works for the chat it came from.
    HandOver,
    /// It stands in the sidebar, and stays when the chat it came from is deleted.
    Keep,
    /// Back under the chat it came from, and deleted with it.
    PutBack,
}

/// What the line under one of the person's own threads says of where it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    ReadsThisChat,
    ForkOfThisChat,
    OpenedByTheAgent,
    StartedHere,
    TakenOver,
}

impl Origin {
    pub fn words(self) -> &'static str {
        match self {
            Self::ReadsThisChat => "Reads this chat",
            Self::ForkOfThisChat => "Fork of this chat",
            Self::OpenedByTheAgent => "Opened by the agent",
            Self::StartedHere => "Started here",
            Self::TakenOver => "Taken over from the lead",
        }
    }
}

impl Relation<'_> {
    pub fn origin(&self) -> Origin {
        match self.started_with {
            _ if self.taken => Origin::TakenOver,
            StartedWith::Context => Origin::ReadsThisChat,
            StartedWith::Copy => Origin::ForkOfThisChat,
            StartedWith::Nothing if self.by_agent => Origin::OpenedByTheAgent,
            StartedWith::Nothing => Origin::StartedHere,
        }
    }

    /// The person started it, or made it theirs.
    pub fn is_the_persons(&self) -> bool {
        self.works_for == WorksFor::Person && (!self.by_agent || self.taken)
    }

    fn of_record(record: &'_ serde_json::Value) -> Option<Relation<'_>> {
        let word = |key: &str| record[key].clone();
        Some(Relation {
            from: record["from"].as_str()?,
            works_for: serde_json::from_value(word("worksFor")).ok()?,
            goes_with: record["goesWith"].as_bool()?,
            started_with: serde_json::from_value(word("startedWith")).ok()?,
            by_agent: record["byAgent"].as_bool().unwrap_or(false),
            taken: record["taken"].as_bool().unwrap_or(false),
        })
    }
}

/// The fields a chat row says its relation with. The record answers alone where there is one; the
/// others are what every build of Zeron writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Links<'a> {
    pub record: Option<Relation<'a>>,
    pub delegated_by: Option<&'a str>,
    pub sidechat_source: Option<&'a str>,
    pub created_by: Option<&'a str>,
    pub child_kind: Option<ChildKind>,
    pub forked_from: Option<&'a str>,
}

impl<'a> Links<'a> {
    /// Of a chat row still in JSON.
    pub fn of_row(row: &'a serde_json::Value) -> Self {
        Self {
            record: Relation::of_record(&row["thread"]),
            delegated_by: row["delegation"]["delegatedByChatId"].as_str(),
            sidechat_source: row["sidechatSourceChatId"].as_str(),
            created_by: row["createdByChatId"].as_str(),
            child_kind: serde_json::from_value(row["childKind"].clone()).ok(),
            forked_from: row["forkedFromChatId"].as_str(),
        }
    }

    /// `None` for a chat that came from no other.
    pub fn relation(self) -> Option<Relation<'a>> {
        if self.record.is_some() {
            return self.record;
        }
        let copy = self.forked_from.is_some();
        let made = if copy { StartedWith::Copy } else { StartedWith::Nothing };
        if let Some(from) = self.delegated_by {
            return Some(Relation { from, works_for: WorksFor::Lead, goes_with: true, started_with: made, by_agent: true, taken: false });
        }
        if let Some(from) = self.sidechat_source {
            return Some(Relation { from, works_for: WorksFor::Person, goes_with: true, started_with: StartedWith::Context, by_agent: false, taken: false });
        }
        if let Some(from) = self.created_by {
            return Some(Relation {
                from,
                works_for: match self.child_kind {
                    Some(ChildKind::Subagent) => WorksFor::Lead,
                    Some(ChildKind::Side) | None => WorksFor::Person,
                },
                goes_with: copy || self.child_kind.is_some(),
                started_with: made,
                by_agent: !copy && self.child_kind != Some(ChildKind::Side),
                taken: false,
            });
        }
        self.forked_from
            .map(|from| Relation { from, works_for: WorksFor::Person, goes_with: false, started_with: StartedWith::Copy, by_agent: false, taken: false })
    }
}

impl Chat {
    pub fn relation(&self) -> Option<Relation<'_>> {
        let links = Links {
            record: self.thread.as_ref().map(ThreadRecord::relation),
            delegated_by: self.delegated_by(),
            sidechat_source: self.sidechat_source_chat_id.as_deref(),
            created_by: self.created_by_chat_id.as_deref(),
            child_kind: self.child_kind,
            forked_from: self.forked_from_chat_id.as_deref(),
        };
        links.relation().filter(|_| !self.is_system())
    }

    /// As [`Chat::relation`], where a plan step that runs in this chat makes it its lead's.
    pub fn relation_in<'a>(&'a self, steps: &[TaskStep]) -> Option<Relation<'a>> {
        let mut relation = self.relation()?;
        if self.thread.is_none() && relation.works_for == WorksFor::Person && self.created_by_chat_id.is_some() {
            let bound = steps.iter().any(|step| {
                !step.deleted
                    && step.owner_chat_id == relation.from
                    && (step.chat_id.as_deref() == Some(self.id.as_str()) || step.earlier.contains(&self.id))
            });
            if bound {
                relation.works_for = WorksFor::Lead;
            }
        }
        Some(relation)
    }

    /// The threads this one is woken for, but those it is the origin of: they stand in its list already.
    pub fn watched<'a>(&'a self, chat: impl Fn(&str) -> Option<&'a Chat> + 'a) -> impl Iterator<Item = &'a Chat> {
        self.watching
            .iter()
            .filter_map(move |id| chat(id))
            .filter(|c| !c.archived && c.relation().is_none_or(|r| r.from != self.id))
    }

    /// The person took it from its lead: a plan step it ran is without a thread again.
    pub fn left_its_step(&self) -> bool {
        self.thread.as_ref().is_some_and(|record| record.works_for == WorksFor::Person)
    }

    /// Handed over, and its host has not taken note yet.
    pub fn awaits_its_lead(&self) -> bool {
        self.delegation.is_none() && self.thread.as_ref().is_some_and(|record| record.works_for == WorksFor::Lead)
    }

    /// A row of its own in the sidebar, whoever it works for.
    pub fn stands_alone(&self) -> bool {
        !self.is_system() && self.relation().is_none_or(|relation| !relation.goes_with)
    }

    /// What the person may change about the thread, in the order its menu lists it.
    pub fn changes(&self, relation: Relation<'_>, from: Option<&Chat>) -> Vec<ThreadChange> {
        [ThreadChange::TakeOver, ThreadChange::Keep, ThreadChange::PutBack, ThreadChange::HandOver]
            .into_iter()
            .filter(|change| self.changed(relation, from, *change).is_some())
            .collect()
    }

    /// Opened by the person to ask on the side, and used within the day: a bare /btw goes back to it.
    pub fn is_fresh_aside(&self, from: &str, now: DateTime<Utc>) -> bool {
        !self.archived
            && self.relation().is_some_and(|r| {
                r.from == from && r.works_for == WorksFor::Person && r.goes_with && r.started_with == StartedWith::Context
            })
            && now.signed_duration_since(self.last_message_at.unwrap_or(self.created_at)) < chrono::Duration::hours(24)
    }

    /// The record `change` leaves the thread with; none where it does not apply. `from`: the chat
    /// it came from, as it is now.
    pub fn changed(&self, relation: Relation<'_>, from: Option<&Chat>, change: ThreadChange) -> Option<ThreadRecord> {
        let mine = relation.works_for == WorksFor::Person;
        let there = from.is_some_and(|chat| chat.id == relation.from && !chat.archived && !chat.is_system());
        // Its record is what a review, a Compare answer or a Tandem executor is.
        let plain = self
            .delegation
            .as_ref()
            .is_none_or(|d| d.compare.is_none() && !d.tandem && !crate::review::is_review(d));
        let applies = !self.archived
            && match change {
                ThreadChange::TakeOver => !mine && plain,
                ThreadChange::HandOver => mine && there && self.last_message_at.is_some(),
                ThreadChange::Keep => mine && relation.goes_with,
                ThreadChange::PutBack => mine && !relation.goes_with && there,
            };
        applies.then(|| {
            let mut record = ThreadRecord {
                from: relation.from.to_owned(),
                works_for: relation.works_for,
                goes_with: relation.goes_with,
                started_with: relation.started_with,
                by_agent: relation.by_agent,
                taken: relation.taken,
            };
            match change {
                ThreadChange::TakeOver => (record.works_for, record.taken) = (WorksFor::Person, true),
                ThreadChange::HandOver => {
                    (record.works_for, record.goes_with, record.taken) = (WorksFor::Lead, true, false);
                }
                ThreadChange::Keep => record.goes_with = false,
                ThreadChange::PutBack => record.goes_with = true,
            }
            record
        })
    }

    /// A new thread the person opens from this chat: its project, folder and agent, and nothing it said.
    pub fn thread_from(&self, id: String, now: DateTime<Utc>) -> Chat {
        let record = ThreadRecord::opened_from(&self.id);
        let mut chat = Chat {
            id,
            device_id: self.device_id.clone(),
            title: None,
            archived: false,
            cwd: self.cwd.clone(),
            branch: self.branch.clone(),
            checkout_id: self.checkout_id.clone(),
            source_context: None,
            config: self.config.clone().map(|config| crate::entities::ChatConfig { mission: None, tandem: None, ..config }),
            last_message_preview: None,
            last_reply_preview: None,
            last_message_at: None,
            created_at: now,
            harness_session_id: None,
            harness_session_cwd: None,
            harness_session_harness: None,
            space_id: self.space_id.clone(),
            last_seen_at: None,
            room_gen: Some(2),
            thread: None,
            sidechat_source_chat_id: None,
            created_by_chat_id: None,
            child_kind: None,
            watching: Vec::new(),
            order: None,
            forked_from_chat_id: None,
            previous_harnesses: Vec::new(),
            delegation: None,
            settle: None,
            unsettled_at: None,
            work_tree: None,
            sleep: None,
            plan: None,
            plan_pending: false,
            moved: None,
        };
        record.mirror(&mut chat);
        chat.thread = Some(record);
        chat
    }
}

impl ThreadChange {
    pub fn words(self) -> &'static str {
        match self {
            Self::TakeOver => "Take it over",
            Self::HandOver => "Hand to this chat",
            Self::Keep => "Keep in the sidebar",
            Self::PutBack => "Take out of the sidebar",
        }
    }
}

/// The list's sections, in the order they stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadSection {
    WaitingOnYou,
    ReadyForReview,
    Stopped,
    Working,
    Planned,
    Watching,
    Yours,
}

impl ThreadSection {
    pub const ORDER: [Self; 7] = [
        Self::WaitingOnYou,
        Self::ReadyForReview,
        Self::Stopped,
        Self::Working,
        Self::Planned,
        Self::Watching,
        Self::Yours,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::WaitingOnYou => "Waiting on you",
            Self::ReadyForReview => "Ready for review",
            Self::Stopped => "Stopped",
            Self::Working => "Working",
            Self::Planned => "Planned",
            Self::Watching => "Watching",
            Self::Yours => "Your threads",
        }
    }
}

/// Whose row it is in the lead's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RowOf {
    Lead,
    Person,
    /// Another thread this one waits for.
    Watched,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadRow {
    pub key: String,
    pub title: String,
    pub of: RowOf,
    pub state: ThreadState,
    /// Its run was cut off, so it waits for nobody's answer.
    pub cut_off: bool,
    /// Finished, and its lead is reading the result.
    pub reading: bool,
    pub archived: bool,
    pub created: Option<i64>,
    pub updated: Option<i64>,
}

impl ThreadRow {
    /// `None` for one that is done with: it stands in Archived, or nowhere.
    pub fn section(&self) -> Option<ThreadSection> {
        if self.archived {
            return None;
        }
        let asks = self.state == ThreadState::WaitingOnYou && !self.cut_off;
        match self.of {
            _ if asks => Some(ThreadSection::WaitingOnYou),
            RowOf::Person => Some(ThreadSection::Yours),
            RowOf::Lead | RowOf::Watched => match self.state {
                ThreadState::WaitingOnYou => Some(ThreadSection::Stopped),
                ThreadState::Working => Some(ThreadSection::Working),
                ThreadState::Done | ThreadState::Skipped | ThreadState::Cancelled => None,
                _ if self.of == RowOf::Watched => Some(ThreadSection::Watching),
                ThreadState::ReadyForReview if self.reading => Some(ThreadSection::Working),
                ThreadState::ReadyForReview => Some(ThreadSection::ReadyForReview),
                ThreadState::Failed => Some(ThreadSection::Stopped),
                ThreadState::Planned => Some(ThreadSection::Planned),
            },
        }
    }

    fn batch(&self) -> Option<&str> {
        let folds = matches!(
            self.section(),
            Some(ThreadSection::ReadyForReview | ThreadSection::Stopped | ThreadSection::Working)
        );
        stem(&self.title).filter(|_| folds && self.of == RowOf::Lead)
    }
}

/// The engine archives a finished child when the lead's turn ends, a moment
/// after the lead itself reads idle: `LAG` covers that gap and the wake's own.
fn lead_reads(chat: &Chat, lead: Option<&Session>, now: DateTime<Utc>) -> bool {
    const LAG: chrono::Duration = chrono::Duration::seconds(30);
    let Some((d, lead)) = chat.delegation.as_ref().zip(lead) else { return false };
    let goes = d.auto_archive
        && d.kept.is_none()
        && d.status == DelegationStatus::Completed
        && match &chat.order {
            Some(order) => match order.delivery {
                DeliveryState::Disposed => false,
                DeliveryState::Pending | DeliveryState::Delivered => true,
                // Told in an earlier turn, and still here: the lead is at something else now.
                DeliveryState::Acknowledged => {
                    order.told_at.zip(lead.started_at).is_none_or(|(told, began)| told + LAG >= began)
                }
            },
            None => d.delivery != Some(DelegationDelivery::Disposed),
        };
    let Some(done) = d.completed_at.filter(|_| goes) else { return false };
    let turn_running =
        matches!(lead.status, SessionStatus::Working | SessionStatus::AwaitingInput) && !lead.held_by_subagents;
    turn_running
        || lead
            .last_turn_outcome
            .is_none_or(|o| o.status == DoneStatus::Completed && now - o.finished_at.max(done) < LAG)
}

/// (cut off, reading): what a chat's state leaves open about its place in the list.
pub fn standing(
    chat: &Chat,
    state: ThreadState,
    indicator: ChatIndicator,
    lead: Option<&Session>,
    now: DateTime<Utc>,
) -> (bool, bool) {
    (
        state == ThreadState::WaitingOnYou && indicator != ChatIndicator::AwaitingInput,
        state == ThreadState::ReadyForReview && lead_reads(chat, lead, now),
    )
}

/// Which step of a plan each of its threads shows at, by the thread's id: the open one, else the first.
pub fn shown_at<'a>(plan: &[&'a TaskStep]) -> HashMap<&'a str, usize> {
    let mut shows: HashMap<&str, usize> = HashMap::new();
    for (ix, step) in plan.iter().enumerate() {
        let Some(chat) = step.chat_id.as_deref() else { continue };
        if shows.get(chat).is_none_or(|&at| plan[at].outcome.is_some()) {
            shows.insert(chat, ix);
        }
    }
    shows
}

/// Every thread that ran a step, attempts and closed plans included: each stands with its plan, not on its own.
pub fn stepped<'a>(steps: &[&'a TaskStep]) -> HashSet<&'a str> {
    steps.iter().flat_map(|s| s.chat_id.iter().chain(&s.earlier)).map(String::as_str).collect()
}

pub fn row_title(chat: &Chat, step: Option<&TaskStep>) -> String {
    match step {
        Some(step) if chat.title.as_deref().is_none_or(|t| t.trim().is_empty()) => step.title.clone(),
        _ => chat.display_title(),
    }
}

/// What a thread's row says of it: why it failed, else its last words.
pub fn said(chat: &Chat, state: ThreadState) -> Option<&str> {
    chat.delegation
        .as_ref()
        .filter(|d| state == ThreadState::Failed && d.status == DelegationStatus::Failed)
        .and_then(|d| d.summary.as_deref())
        .or(chat.last_message_preview.as_deref())
}

/// A thread already put away, which still counts in its batch.
#[derive(Debug, Clone, PartialEq)]
pub struct GoneThread {
    pub key: String,
    pub title: String,
    pub created: i64,
}

/// One line of the list: a thread, or a batch of threads named alike.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadItem {
    pub key: String,
    pub title: String,
    /// Keys of its rows, as they were given.
    pub rows: Vec<String>,
    /// Keys of its threads that are put away.
    pub gone: Vec<String>,
    pub batch: bool,
    pub at: Option<i64>,
}

const BATCH_MIN: usize = 3;
const BATCH_SPAN_SECS: i64 = 3600;

/// "Review the page (2)" and "Review the page #3" are of the batch "Review the page".
fn stem(title: &str) -> Option<&str> {
    let title = title.trim_end();
    let base = title
        .strip_suffix(')')
        .and_then(|inner| {
            let mut depth = 1;
            inner.char_indices().rev().find_map(|(at, c)| {
                match c {
                    ')' => depth += 1,
                    '(' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then(|| title[..at].trim_end())
            })
        })
        .unwrap_or(title);
    let bare = base.trim_end_matches(|c: char| c.is_ascii_digit());
    let base = if bare.len() < base.len() { bare.strip_suffix('#').unwrap_or(bare).trim_end() } else { base };
    (base.len() < title.len() && !base.is_empty()).then_some(base)
}

/// The list as every app shows it: the sections that have something, in their order.
pub fn arrange(rows: &[ThreadRow], gone: &[GoneThread]) -> Vec<(ThreadSection, Vec<ThreadItem>)> {
    struct Batch<'a> {
        rows: Vec<&'a ThreadRow>,
        gone: Vec<String>,
        first: i64,
    }
    let mut batches: HashMap<&str, Batch> = HashMap::new();
    for row in rows {
        let Some(stem) = row.batch() else { continue };
        let batch = batches.entry(stem).or_insert(Batch { rows: Vec::new(), gone: Vec::new(), first: i64::MAX });
        batch.first = batch.first.min(row.created.or(row.updated).unwrap_or(0));
        batch.rows.push(row);
    }
    let settled = rows
        .iter()
        .filter(|row| row.of == RowOf::Lead && row.state == ThreadState::Done && !row.archived)
        .map(|row| (row.title.as_str(), row.created.or(row.updated).unwrap_or(0), &row.key));
    for (title, created, key) in settled.chain(gone.iter().map(|g| (g.title.as_str(), g.created, &g.key))) {
        if let Some(batch) = stem(title).and_then(|stem| batches.get_mut(stem))
            && created >= batch.first - BATCH_SPAN_SECS
        {
            batch.gone.push(key.clone());
        }
    }
    let mut by: HashMap<ThreadSection, Vec<ThreadItem>> = HashMap::new();
    for row in rows {
        let Some(section) = row.section() else { continue };
        let batch = row
            .batch()
            .and_then(|stem| Some((stem, batches.get(stem)?)))
            .filter(|(_, batch)| batch.rows.len() + batch.gone.len() >= BATCH_MIN);
        let Some((stem, batch)) = batch else {
            by.entry(section).or_default().push(ThreadItem {
                key: row.key.clone(),
                title: row.title.clone(),
                rows: vec![row.key.clone()],
                gone: Vec::new(),
                batch: false,
                at: row.updated,
            });
            continue;
        };
        if batch.rows[0].key != row.key {
            continue;
        }
        let has = |section| batch.rows.iter().any(|row| row.section() == Some(section));
        let section = [ThreadSection::Working, ThreadSection::Stopped]
            .into_iter()
            .find(|section| has(*section))
            .unwrap_or(ThreadSection::ReadyForReview);
        by.entry(section).or_default().push(ThreadItem {
            key: format!("batch:{stem}"),
            title: stem.to_owned(),
            rows: batch.rows.iter().map(|row| row.key.clone()).collect(),
            gone: batch.gone.clone(),
            batch: true,
            at: batch.rows.iter().filter_map(|row| row.updated).max(),
        });
    }
    for section in [ThreadSection::ReadyForReview, ThreadSection::Stopped, ThreadSection::Yours] {
        if let Some(items) = by.get_mut(&section) {
            items.sort_by(|a, b| (b.at, &a.key).cmp(&(a.at, &b.key)));
        }
    }
    ThreadSection::ORDER
        .into_iter()
        .filter_map(|section| Some((section, by.remove(&section)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(fields: serde_json::Value) -> Chat {
        let mut chat = serde_json::json!({
            "id": "c", "deviceId": "mac", "title": "A chat", "createdAt": "2026-12-22T10:00:00Z", "archived": false,
        });
        chat.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(chat).unwrap()
    }

    #[test]
    fn every_way_a_chat_is_made_answers_who_it_works_for_and_whether_it_goes_with_its_chat() {
        use {StartedWith::*, WorksFor::*};
        let delegation = serde_json::json!({
            "delegatedByChatId": "lead", "depth": 1, "anchor": "m", "wake": "always", "status": "running", "startedAt": "2026-12-22T10:00:00Z",
        });
        for (made_by, fields, expected) in [
            ("the person, New chat", serde_json::json!({}), None),
            ("create_thread", serde_json::json!({ "createdByChatId": "lead" }), Some((Person, false, Nothing))),
            ("create_chat", serde_json::json!({ "createdByChatId": "lead", "childKind": "subagent", "delegation": delegation }), Some((Lead, true, Nothing))),
            ("create_chat on another device", serde_json::json!({ "createdByChatId": "lead", "childKind": "subagent" }), Some((Lead, true, Nothing))),
            ("the phone's side chat", serde_json::json!({ "createdByChatId": "lead", "childKind": "side" }), Some((Person, true, Nothing))),
            ("/btw", serde_json::json!({ "sidechatSourceChatId": "lead" }), Some((Person, true, Context))),
            ("fork into a side chat", serde_json::json!({ "createdByChatId": "lead", "forkedFromChatId": "lead" }), Some((Person, true, Copy))),
            ("fork", serde_json::json!({ "forkedFromChatId": "lead" }), Some((Person, false, Copy))),
            ("a kind from a newer device", serde_json::json!({ "createdByChatId": "lead", "childKind": "hologram" }), Some((Person, false, Nothing))),
        ] {
            let chat = chat(fields);
            let relation = chat.relation();
            assert_eq!(relation.map(|r| (r.works_for, r.goes_with, r.started_with)), expected, "{made_by}");
            assert!(relation.is_none_or(|r| r.from == "lead"), "{made_by}");
        }
    }

    #[test]
    fn a_record_answers_alone_and_an_older_build_reads_the_same_from_the_fields_it_mirrors() {
        use {StartedWith::*, WorksFor::*};
        for works_for in [Person, Lead] {
            for goes_with in [true, false] {
                for started_with in [Nothing, Context, Copy] {
                    let record = ThreadRecord { from: "lead".into(), works_for, goes_with, started_with, by_agent: false, taken: false };
                    let mut chat = chat(serde_json::json!({}));
                    chat.thread = Some(record.clone());
                    record.mirror(&mut chat);
                    assert_eq!(chat.relation(), Some(record.relation()));
                    let row = serde_json::to_value(&chat).unwrap();
                    assert_eq!(Links::of_row(&row).relation(), Some(record.relation()));
                    chat.thread = None;
                    let old = chat.relation().unwrap();
                    let case = (works_for, goes_with, started_with);
                    assert_eq!(old.works_for, works_for, "{case:?}");
                    match case {
                        // What works for a lead always went with it.
                        (Lead, false, _) => {}
                        _ => assert_eq!(old.goes_with, goes_with, "{case:?}"),
                    }
                    // No older field says "reads its chat, and stays"; a lead's never said it reads.
                    if started_with != Context || (works_for, goes_with) == (Person, true) {
                        assert_eq!(old.started_with, started_with, "{case:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_thread_changes_hands_and_a_late_write_of_its_old_lead_s_does_not_bring_it_back() {
        let lead = Chat { id: "lead".into(), ..chat(serde_json::json!({})) };
        let delegation = serde_json::json!({
            "delegatedByChatId": "lead", "depth": 1, "anchor": "m", "wake": "always", "status": "running", "startedAt": "2026-12-22T10:00:00Z",
        });
        let mut thread = chat(serde_json::json!({
            "createdByChatId": "lead", "childKind": "subagent", "delegation": delegation, "lastMessageAt": "2026-12-22T10:05:00Z",
        }));
        let change = |chat: &Chat, lead: &Chat, change| chat.changed(chat.relation().unwrap(), Some(lead), change);
        assert_eq!(change(&thread, &lead, ThreadChange::Keep), None);
        let late = thread.delegation.clone();
        let taken = change(&thread, &lead, ThreadChange::TakeOver).unwrap();
        thread.thread = Some(taken.clone());
        thread.delegation = late;
        taken.mirror(&mut thread);
        assert_eq!((thread.delegated_by(), thread.relation().unwrap().origin()), (None, Origin::TakenOver));
        assert!(thread.is_person_opened());
        let kept = change(&thread, &lead, ThreadChange::Keep).unwrap();
        kept.mirror(&mut thread);
        thread.thread = Some(kept);
        assert!(thread.stands_alone());
        let gone = Chat { archived: true, ..lead.clone() };
        assert_eq!(change(&thread, &gone, ThreadChange::HandOver), None);
        assert_eq!(change(&thread, &gone, ThreadChange::PutBack), None);
        let handed = change(&thread, &lead, ThreadChange::HandOver).unwrap();
        assert_eq!((handed.works_for, handed.goes_with, handed.taken), (WorksFor::Lead, true, false));
        handed.mirror(&mut thread);
        thread.thread = Some(handed);
        assert!(thread.awaits_its_lead());
        assert_eq!(crate::entities::chat_state(&thread, ChatIndicator::Idle), ThreadState::Working);
    }

    #[test]
    fn a_finished_child_is_being_read_only_in_the_turn_that_was_told_of_it() {
        let at = |minute: u32| format!("2026-12-24T10:{minute:02}:00Z");
        let now: DateTime<Utc> = at(30).parse().unwrap();
        let read = |delivery: &str, told: u32, began: u32| {
            let child = chat(serde_json::json!({
                "createdByChatId": "lead", "childKind": "subagent",
                "delegation": {
                    "delegatedByChatId": "lead", "depth": 1, "anchor": "m", "wake": "always", "status": "completed",
                    "startedAt": at(0), "completedAt": at(9), "autoArchive": true, "delivery": "disposed",
                },
                "order": {
                    "by": "lead", "id": "o", "message": "m", "turn": "t", "title": "Count", "at": at(0),
                    "seen": "completed", "delivery": delivery, "toldAt": at(told),
                },
            }));
            assert!(child.order.is_some());
            let lead: Session = serde_json::from_value(serde_json::json!({
                "chatId": "lead", "deviceId": "mac", "status": "working", "startedAt": at(began), "updatedAt": at(30),
            }))
            .unwrap();
            lead_reads(&child, Some(&lead), now)
        };
        assert!(read("acknowledged", 10, 10), "whatever an older build left on the delegation");
        assert!(!read("acknowledged", 10, 20), "a later turn is about something else");
        assert!(!read("disposed", 10, 10));
    }

    #[test]
    fn a_question_stands_first_whoever_leads_it_and_a_batch_is_one_line() {
        let row = |key: &str, title: &str, of, state| ThreadRow {
            key: key.into(),
            title: title.into(),
            of,
            state,
            cut_off: false,
            reading: false,
            archived: false,
            created: Some(100),
            updated: Some(100),
        };
        use ThreadState::*;
        let rows = [
            row("mine", "Why does it round up?", RowOf::Person, ReadyForReview),
            row("mine-busy", "Plan the sale", RowOf::Person, Working),
            row("mine-asks", "Pick a name", RowOf::Person, WaitingOnYou),
            row("r1", "Review the page (1)", RowOf::Lead, ReadyForReview),
            row("r2", "Review the page #2", RowOf::Lead, Working),
            ThreadRow { cut_off: true, ..row("cut", "Retrain the matcher", RowOf::Lead, WaitingOnYou) },
            row("over", "Shrink the photos", RowOf::Lead, Done),
        ];
        let gone = [GoneThread { key: "r0".into(), title: "Review the page (0)".into(), created: 50 }];
        let list: Vec<_> = arrange(&rows, &gone)
            .into_iter()
            .map(|(section, items)| (section, items.into_iter().map(|item| (item.title, item.rows, item.gone)).collect::<Vec<_>>()))
            .collect();
        let one = |title: &str, key: &str| (title.to_owned(), vec![key.to_owned()], Vec::<String>::new());
        assert_eq!(
            list,
            [
                (ThreadSection::WaitingOnYou, vec![one("Pick a name", "mine-asks")]),
                (ThreadSection::Stopped, vec![one("Retrain the matcher", "cut")]),
                (ThreadSection::Working, vec![("Review the page".into(), vec!["r1".into(), "r2".into()], vec!["r0".into()])]),
                (ThreadSection::Yours, vec![one("Why does it round up?", "mine"), one("Plan the sale", "mine-busy")]),
            ]
        );
    }
}
