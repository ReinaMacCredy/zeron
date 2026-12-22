//! What a chat is to the one it came from, and the one list of a chat's threads every app draws.
//!
//! There are no kinds of thread. Two facts decide how one behaves: who it works for, and whether it
//! goes with the chat it came from. A new way to start a chat is a preset of the two, never a third.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DoneStatus;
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
}

/// What the line under one of the person's own threads says of where it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    ReadsThisChat,
    ForkOfThisChat,
    OpenedByTheAgent,
    StartedHere,
}

impl Origin {
    pub fn words(self) -> &'static str {
        match self {
            Self::ReadsThisChat => "Reads this chat",
            Self::ForkOfThisChat => "Fork of this chat",
            Self::OpenedByTheAgent => "Opened by the agent",
            Self::StartedHere => "Started here",
        }
    }
}

impl Relation<'_> {
    pub fn origin(&self) -> Origin {
        match self.started_with {
            StartedWith::Context => Origin::ReadsThisChat,
            StartedWith::Copy => Origin::ForkOfThisChat,
            StartedWith::Nothing if self.goes_with => Origin::StartedHere,
            StartedWith::Nothing => Origin::OpenedByTheAgent,
        }
    }
}

/// The fields a chat row says its relation with, as every build of Zeron writes them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Links<'a> {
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
            delegated_by: row["delegation"]["delegatedByChatId"].as_str(),
            sidechat_source: row["sidechatSourceChatId"].as_str(),
            created_by: row["createdByChatId"].as_str(),
            child_kind: serde_json::from_value(row["childKind"].clone()).ok(),
            forked_from: row["forkedFromChatId"].as_str(),
        }
    }

    /// `None` for a chat that came from no other.
    pub fn relation(self) -> Option<Relation<'a>> {
        let copy = self.forked_from.is_some();
        let made = if copy { StartedWith::Copy } else { StartedWith::Nothing };
        if let Some(from) = self.delegated_by {
            return Some(Relation { from, works_for: WorksFor::Lead, goes_with: true, started_with: made });
        }
        if let Some(from) = self.sidechat_source {
            return Some(Relation { from, works_for: WorksFor::Person, goes_with: true, started_with: StartedWith::Context });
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
            });
        }
        self.forked_from
            .map(|from| Relation { from, works_for: WorksFor::Person, goes_with: false, started_with: StartedWith::Copy })
    }
}

impl Chat {
    pub fn relation(&self) -> Option<Relation<'_>> {
        let links = Links {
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
        if relation.works_for == WorksFor::Person && self.created_by_chat_id.is_some() {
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
        && d.delivery != Some(DelegationDelivery::Disposed);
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
