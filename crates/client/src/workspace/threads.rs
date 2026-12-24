use std::collections::HashMap;

use chrono::{DateTime, Utc};
use zeron_doc::WorkspaceState;
use zeron_proto::threads::{self, GoneThread, RowOf, ThreadChange, ThreadRow, ThreadSection, WorksFor};
use zeron_proto::{Chat, ChatIndicator, Session, TaskStep, ThreadState, route_preview};

use super::view::WorkspaceSnapshot;

/// The mark a line stands with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadMark {
    Asks,
    Done,
    Failed,
    Working,
    Planned,
    /// The person's own, with something new in it.
    Unseen,
    Quiet,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadLine {
    pub key: String,
    pub chat_id: Option<String>,
    pub title: String,
    pub line: String,
    pub mark: ThreadMark,
    pub at_ms: Option<i64>,
    pub yours: bool,
    pub can_stop: bool,
    pub can_archive: bool,
    /// What its menu changes about it, in order.
    pub changes: Vec<ThreadChange>,
    /// A batch's own threads; empty for a thread.
    pub batch: Vec<ThreadLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadGroup {
    pub section: ThreadSection,
    pub title: &'static str,
    pub lines: Vec<ThreadLine>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadList {
    pub groups: Vec<ThreadGroup>,
    pub archived: u32,
}

struct Known<'a> {
    row: ThreadRow,
    chat: Option<&'a Chat>,
    step: Option<&'a TaskStep>,
}

pub(crate) fn list(
    lead: &str,
    state: &WorkspaceState,
    steps: &[TaskStep],
    snapshot: &WorkspaceSnapshot,
    now: DateTime<Utc>,
) -> ThreadList {
    let session = |id: &str| -> Option<&Session> { state.sessions.iter().find(|s| s.chat_id == id) };
    let lead_session = session(lead);
    let indicator = |chat: &Chat| {
        let shown = snapshot.session(&chat.id).map_or(ChatIndicator::Idle, |row| row.indicator);
        zeron_proto::view::task_thread_status(shown, session(&chat.id), now)
    };
    let plan = state.chats.iter().find(|c| c.id == lead);
    let every = route_preview::plan_steps(lead, steps);
    let steps: Vec<&TaskStep> = every
        .iter()
        .copied()
        .filter(|step| plan.is_none_or(|chat| chat.in_current_plan(step)))
        .collect();
    let row = |chat: &Chat, step: Option<&TaskStep>, of, key: String, state: ThreadState| {
        let (cut_off, reading) = threads::standing(chat, state, indicator(chat), lead_session, now);
        ThreadRow {
            key,
            title: threads::row_title(chat, step),
            of,
            state,
            cut_off,
            reading,
            archived: chat.archived,
            created: Some(chat.created_at.timestamp()),
            updated: Some(chat.last_message_at.unwrap_or(chat.created_at).timestamp()),
        }
    };
    let mut known: Vec<Known> = Vec::new();
    let shown = threads::shown_at(&steps);
    for (ix, step) in steps.iter().enumerate() {
        let chat = step
            .chat_id
            .as_deref()
            .and_then(|id| state.chats.iter().find(|c| c.id == id))
            .filter(|c| !c.left_its_step());
        let place = zeron_proto::step_state(step, chat, chat.map(indicator));
        let key = format!("step:{}", step.id);
        match chat {
            Some(chat) if shown.get(chat.id.as_str()) != Some(&ix) => {}
            Some(chat) => known.push(Known { row: row(chat, Some(step), RowOf::Lead, key, place), chat: Some(chat), step: Some(step) }),
            None => known.push(Known {
                row: ThreadRow {
                    key,
                    title: step.title.clone(),
                    of: RowOf::Lead,
                    state: place,
                    cut_off: false,
                    reading: false,
                    archived: false,
                    created: None,
                    updated: None,
                },
                chat: None,
                step: Some(step),
            }),
        }
    }
    let stepped = threads::stepped(&every);
    let all: Vec<TaskStep> = every.iter().map(|s| (*s).clone()).collect();
    let mut gone = Vec::new();
    let mut children: Vec<(&Chat, WorksFor)> = state
        .chats
        .iter()
        .filter(|c| !stepped.contains(c.id.as_str()) || c.left_its_step())
        .filter_map(|c| Some((c, c.relation_in(&all).filter(|r| r.from == lead)?.works_for)))
        .collect();
    children.sort_by(|(a, _), (b, _)| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    for (chat, works_for) in children {
        let of = match works_for {
            WorksFor::Lead if chat.archived => {
                gone.push(GoneThread {
                    key: chat.id.clone(),
                    title: chat.display_title(),
                    created: chat.created_at.timestamp(),
                });
                continue;
            }
            WorksFor::Lead => RowOf::Lead,
            WorksFor::Person if chat.archived || chat.is_old_aside(now) => continue,
            WorksFor::Person => RowOf::Person,
        };
        let key = if of == RowOf::Person { format!("yours:{}", chat.id) } else { format!("owned:{}", chat.id) };
        known.push(Known { row: row(chat, None, of, key, zeron_proto::chat_state(chat, indicator(chat))), chat: Some(chat), step: None });
    }
    for chat in plan.iter().flat_map(|c| c.watched(|id| state.chats.iter().find(|c| c.id == id))) {
        let place = zeron_proto::chat_state(chat, indicator(chat));
        known.push(Known { row: row(chat, None, RowOf::Watched, format!("peer:{}", chat.id), place), chat: Some(chat), step: None });
    }
    let rows: Vec<ThreadRow> = known.iter().map(|k| k.row.clone()).collect();
    let by_key: HashMap<&str, &Known> = known.iter().map(|k| (k.row.key.as_str(), k)).collect();
    let line = |section: ThreadSection, k: &Known| {
        let changes = k
            .chat
            .and_then(|c| Some(c.changes(c.relation_in(&all).filter(|r| r.from == lead)?, plan)))
            .unwrap_or_default();
        ThreadLine { changes, ..line(section, k, k.chat.and_then(|c| session(&c.id))) }
    };
    let groups = threads::arrange(&rows, &gone)
        .into_iter()
        .map(|(section, items)| ThreadGroup {
            section,
            title: section.title(),
            lines: items
                .into_iter()
                .filter_map(|item| {
                    let members: Vec<&Known> = item.rows.iter().filter_map(|key| by_key.get(key.as_str()).copied()).collect();
                    let first = members.first()?;
                    if !item.batch {
                        return Some(line(section, first));
                    }
                    let batch: Vec<ThreadLine> =
                        members.iter().map(|k| line(k.row.section().unwrap_or(section), k)).collect();
                    Some(ThreadLine {
                        key: item.key,
                        chat_id: None,
                        title: item.title,
                        line: batch_words(section, &members, item.gone.len()),
                        mark: match section {
                            ThreadSection::Working => ThreadMark::Working,
                            ThreadSection::Stopped => ThreadMark::Failed,
                            _ => ThreadMark::Done,
                        },
                        at_ms: item.at.map(|at| at * 1000),
                        yours: false,
                        can_stop: false,
                        can_archive: section != ThreadSection::Working,
                        changes: Vec::new(),
                        batch,
                    })
                })
                .collect(),
        })
        .collect();
    let settled = rows.iter().filter(|r| r.section().is_none()).count();
    ThreadList { groups, archived: (gone.len() + settled) as u32 }
}

fn line(section: ThreadSection, known: &Known, session: Option<&Session>) -> ThreadLine {
    let Known { row, chat, step } = known;
    let said = chat
        .and_then(|c| threads::said(c, row.state))
        .or_else(|| step.map(|s| s.notes.as_str()))
        .and_then(|text| text.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or_default();
    let delegation = chat.and_then(|c| c.delegation.as_ref());
    let kept = delegation.and_then(|d| d.kept.as_deref()).filter(|_| section == ThreadSection::ReadyForReview);
    let note = delegation.filter(|d| d.is_running()).and_then(|d| d.progress.as_ref()).map(|p| p.note.as_str());
    let relation = chat.and_then(|c| c.relation()).filter(|_| section == ThreadSection::Yours);
    let words = match (relation, kept) {
        (Some(relation), _) if relation.goes_with => relation.origin().words().to_owned(),
        (Some(relation), _) => format!("{} · in the sidebar", relation.origin().words()),
        (_, Some(why)) => format!("Kept for you: {why}"),
        _ if row.reading => "Done, the lead is reading the report".to_owned(),
        _ if row.cut_off && said.is_empty() => "Cut off before it finished".to_owned(),
        _ if row.cut_off => format!("Cut off: {said}"),
        _ => note.unwrap_or(said).to_owned(),
    };
    let working = row.state == ThreadState::Working;
    let acts = chat.is_some() && row.of != RowOf::Watched;
    ThreadLine {
        key: row.key.clone(),
        chat_id: chat.map(|c| c.id.clone()),
        title: row.title.clone(),
        line: words,
        mark: match section {
            ThreadSection::WaitingOnYou => ThreadMark::Asks,
            ThreadSection::ReadyForReview => ThreadMark::Done,
            ThreadSection::Stopped => ThreadMark::Failed,
            ThreadSection::Working if row.reading => ThreadMark::Done,
            ThreadSection::Working => ThreadMark::Working,
            ThreadSection::Planned => ThreadMark::Planned,
            ThreadSection::Watching | ThreadSection::Yours => match row.state {
                ThreadState::Working => ThreadMark::Working,
                ThreadState::Failed => ThreadMark::Failed,
                _ if chat.is_some_and(|c| zeron_proto::view::has_unseen_activity(c, session)) => ThreadMark::Unseen,
                _ => ThreadMark::Quiet,
            },
        },
        at_ms: session
            .filter(|_| working)
            .and_then(|s| s.started_at)
            .map(|at| at.timestamp_millis())
            .or(row.updated.map(|at| at * 1000)),
        yours: row.of == RowOf::Person,
        can_stop: acts && (working || section == ThreadSection::WaitingOnYou),
        can_archive: acts
            && match section {
                ThreadSection::ReadyForReview | ThreadSection::Stopped => true,
                ThreadSection::Yours => !working,
                _ => false,
            },
        changes: Vec::new(),
        batch: Vec::new(),
    }
}

fn batch_words(section: ThreadSection, members: &[&Known], gone: usize) -> String {
    let count = |f: &dyn Fn(&ThreadRow) -> bool| members.iter().filter(|k| f(&k.row)).count();
    let failed = count(&|r| r.state == ThreadState::Failed);
    let cut_off = count(&|r| r.cut_off);
    let working = count(&|r| r.state == ThreadState::Working);
    let total = members.len() + gone;
    let mut said = match section {
        ThreadSection::Working => vec![format!("{} of {total} done", total - failed - cut_off - working)],
        ThreadSection::ReadyForReview => vec![format!("All {total} done")],
        _ => Vec::new(),
    };
    for (n, word) in [(failed, "failed"), (cut_off, "cut off")] {
        if n > 0 {
            said.push(format!("{n} {word}"));
        }
    }
    said.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_chat_on_another_device_watches_is_listed_once_and_only_to_read() {
        let chat = |id: &str, more: serde_json::Value| -> Chat {
            let mut row = serde_json::json!({
                "id": id, "deviceId": "mac", "title": id, "archived": false,
                "createdAt": "2026-12-20T10:00:00Z", "lastMessageAt": "2026-12-20T11:00:00Z",
            });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(row).unwrap()
        };
        let state = WorkspaceState {
            chats: vec![
                chat("lead", serde_json::json!({ "watching": ["gone", "opened", "peer", "put-away"] })),
                chat("peer", serde_json::json!({})),
                chat("opened", serde_json::json!({ "createdByChatId": "lead" })),
                chat("put-away", serde_json::json!({ "archived": true })),
            ],
            devices: Vec::new(),
            sessions: Vec::new(),
            spaces: Vec::new(),
            tasks: Vec::new(),
        };
        let shown = list("lead", &state, &[], &WorkspaceSnapshot::default(), Utc::now());
        let rows: Vec<(&str, &str, bool)> = shown
            .groups
            .iter()
            .flat_map(|g| g.lines.iter().map(|l| (g.title, l.title.as_str(), l.can_stop || l.can_archive || !l.changes.is_empty())))
            .collect();
        assert_eq!(rows, [("Watching", "peer", false), ("Your threads", "opened", true)]);
    }
}
