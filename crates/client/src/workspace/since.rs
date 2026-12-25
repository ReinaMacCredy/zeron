//! What moved from one snapshot to the next, for an app that keeps a list of its own: each row once, and the
//! lists as ids.

use std::collections::HashSet;
use std::sync::Arc;

use super::{ProjectView, SessionRow, WorkspaceSnapshot};

/// Goes on top of the snapshot `since`, and of no other.
#[derive(Debug, Clone)]
pub struct WorkspaceChange {
    /// 0 is the empty list: everything is here, for a copy that starts over.
    pub since: u64,
    pub now: Arc<WorkspaceSnapshot>,
    /// New or changed rows of the lists below.
    pub rows: Vec<Arc<SessionRow>>,
    /// Rows no list holds any more.
    pub gone: Vec<String>,
    pub moved: MovedLists,
}

/// The parts of the snapshot that say something else. A list does when its rows, their order or its heads are
/// others, not when a row of it changed.
#[derive(Debug, Clone, Copy)]
pub struct MovedLists {
    pub pinned: bool,
    pub sections: bool,
    pub recent: bool,
    pub groups: bool,
    pub settled: bool,
    pub nested: bool,
    pub archived: bool,
    pub projects: bool,
    pub devices: bool,
    pub tasks: bool,
    pub today: bool,
}

impl WorkspaceChange {
    pub(super) fn between(old: &WorkspaceSnapshot, now: Arc<WorkspaceSnapshot>) -> Self {
        let (had, has) = (listed(old), listed(&now));
        let holds = |rows: &[&Arc<SessionRow>], row: &Arc<SessionRow>| {
            rows.binary_search_by_key(&Arc::as_ptr(row), |r| Arc::as_ptr(r))
                .is_ok()
        };
        let rows: Vec<Arc<SessionRow>> = has
            .iter()
            .filter(|row| !holds(&had, row))
            .map(|row| Arc::clone(row))
            .collect();
        let ids: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        let gone = had
            .iter()
            .filter(|old| !holds(&has, old) && !ids.contains(old.id.as_str()))
            .map(|row| row.id.clone())
            .collect();
        let first = old.revision == 0;
        let (was, is) = (&old.front, &now.front);
        let moved = MovedLists {
            pinned: !same_ids(&was.pinned, &is.pinned),
            sections: !same(&was.sections, &is.sections, |a, b| {
                (&a.id, &a.name, a.collapsed) == (&b.id, &b.name, b.collapsed)
                    && same_ids(&a.sessions, &b.sessions)
            }),
            recent: !same_ids(&was.recent, &is.recent),
            groups: !same(&was.groups, &is.groups, |a, b| {
                (&a.id, &a.name) == (&b.id, &b.name) && same_ids(&a.sessions, &b.sessions)
            }),
            settled: !same_ids(&was.settled, &is.settled),
            nested: was.nested.len() != is.nested.len()
                || is.nested.iter().any(|(lead, rows)| {
                    !was.nested.get(lead).is_some_and(|old| same_ids(old, rows))
                }),
            archived: !same_ids(&old.archived, &now.archived),
            projects: !same(&old.projects, &now.projects, |a, b| {
                a == b || head(a) == head(b)
            }),
            devices: old.devices != now.devices,
            tasks: first || old.tasks != now.tasks,
            today: first || old.today != now.today,
        };
        Self {
            since: old.revision,
            now,
            rows,
            gone,
            moved,
        }
    }
}

/// Every row an app shows, once, by address: an unchanged row is the same one from snapshot to snapshot.
/// Projects, chats without one and pull requests only list these again.
fn listed(snapshot: &WorkspaceSnapshot) -> Vec<&Arc<SessionRow>> {
    let front = &snapshot.front;
    let mut rows: Vec<&Arc<SessionRow>> = [
        &front.pinned,
        &front.recent,
        &front.settled,
        &snapshot.archived,
    ]
    .into_iter()
    .chain(front.sections.iter().map(|section| &section.sessions))
    .chain(front.groups.iter().map(|group| &group.sessions))
    .chain(front.nested.values())
    .flatten()
    .collect();
    rows.sort_unstable_by_key(|row| Arc::as_ptr(row));
    rows.dedup_by_key(|row| Arc::as_ptr(row));
    rows
}

fn same<T>(old: &[T], new: &[T], says: impl Fn(&T, &T) -> bool) -> bool {
    old.len() == new.len() && old.iter().zip(new).all(|(a, b)| says(a, b))
}

fn same_ids(old: &[Arc<SessionRow>], new: &[Arc<SessionRow>]) -> bool {
    same(old, new, |a, b| Arc::ptr_eq(a, b) || a.id == b.id)
}

fn head(project: &ProjectView) -> ProjectView {
    ProjectView {
        sessions: Vec::new(),
        ..project.clone()
    }
}
