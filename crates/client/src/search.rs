//! What one query finds past the threads' own rows: projects and tasks from the
//! workspace, then the words in threads and the files, which only the computers have.

use std::collections::VecDeque;
use std::time::Duration;

use serde::Deserialize;
use zeron_doc::MessageRole;
use zeron_proto::fold::{fold, fold_char};
use zeron_rpc::methods;

use crate::client::Client;
use crate::error::ClientError;
use crate::workspace::{ProjectView, SessionRow, TaskRow, WorkspaceSnapshot};

/// A computer reads about 300 threads a second, so a pass goes newest first in
/// batches: the first is small to answer soon.
const FIRST_BATCH: usize = 60;
const BATCH: usize = 150;
/// One computer that is slow to answer holds back the others' words in a batch no longer than this.
const PATIENCE: Duration = Duration::from_secs(10);
const FILE_PROJECTS: usize = 6;
const FILES_PER_PROJECT: usize = 5;
const FILES: usize = 12;
/// How far into a found message's words the first match may stand: a row shows two lines.
const LEAD: usize = 36;

pub(crate) fn terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(fold).collect()
}

pub(crate) fn all_in(text: &str, terms: &[String]) -> bool {
    let text = fold(text);
    terms.iter().all(|term| text.contains(term.as_str()))
}

/// A found message's words as a row shows them: links by their names, the first match near the start.
fn shown(snippet: &str, terms: &[String]) -> String {
    let text = without_targets(snippet);
    let mut folded = String::new();
    // Which character each folded byte came from.
    let mut from = Vec::new();
    for (index, c) in text.chars().enumerate() {
        fold_char(c, &mut folded);
        from.resize(folded.len(), index);
    }
    let found = terms
        .iter()
        .filter_map(|term| folded.find(term.as_str()))
        .min()
        .and_then(|byte| from.get(byte).copied());
    let Some(found) = found.filter(|found| *found > LEAD) else {
        return text;
    };
    let chars: Vec<char> = text.chars().collect();
    let start = (found - LEAD..found)
        .find(|index| chars[*index].is_whitespace())
        .map_or(found, |index| index + 1);
    format!("…{}", chars[start..].iter().collect::<String>())
}

/// `[name](target)` as its name, one the snippet cuts short too.
fn without_targets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let (name, target) = (&rest[..at], &rest[at + 2..]);
        let end = target.find(')');
        if end.is_some_and(|end| !target[..end].contains(['/', ':', '#'])) {
            out.push_str(&rest[..at + 2]);
            rest = target;
            continue;
        }
        match name.rfind('[') {
            Some(open) => {
                out.push_str(name[..open].strip_suffix('!').unwrap_or(&name[..open]));
                out.push_str(&name[open + 1..]);
            }
            None => out.push_str(name),
        }
        rest = end.map_or("", |end| &target[end + 1..]);
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageHit {
    pub chat_id: String,
    pub entry_id: String,
    pub snippet: String,
    pub from_person: bool,
    pub created_at_ms: i64,
    /// How many of the thread's messages match.
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MessagePage {
    pub hits: Vec<MessageHit>,
    pub more: bool,
    /// Computers that said they were on and did not answer.
    pub unreached: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub project_id: String,
    pub project_name: String,
    pub device_id: String,
    pub device_name: String,
}

#[derive(Deserialize)]
struct Found {
    threads: Vec<FoundThread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundThread {
    chat_id: String,
    matched: Vec<String>,
    hit_count: u32,
    hits: Vec<FoundHit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundHit {
    entry_id: String,
    role: MessageRole,
    created_at: i64,
    snippet: String,
}

struct Pass {
    /// (computer, thread), newest thread first.
    left: VecDeque<(String, String)>,
    started: bool,
    silent: Vec<String>,
}

/// One query's walk through the words in threads.
pub struct MessageSearch {
    client: Client,
    terms: Vec<String>,
    pass: tokio::sync::Mutex<Pass>,
}

impl MessageSearch {
    pub async fn next(&self) -> MessagePage {
        let mut pass = self.pass.lock().await;
        let size = if pass.started { BATCH } else { FIRST_BATCH };
        pass.started = true;
        let mut batch: Vec<(String, String)> = Vec::new();
        while batch.len() < size
            && let Some(next) = pass.left.pop_front()
        {
            if !pass.silent.contains(&next.0) {
                batch.push(next);
            }
        }
        let mut asks: Vec<(&str, Vec<&str>)> = Vec::new();
        for (device, chat) in &batch {
            match asks.iter_mut().find(|(asked, _)| asked == device) {
                Some((_, chats)) => chats.push(chat),
                None => asks.push((device, vec![chat])),
            }
        }
        let answers =
            futures::future::join_all(asks.into_iter().map(|(device, chats)| async move {
                let params = serde_json::json!({
                    "chatIds": chats, "terms": self.terms, "limit": chats.len(), "hits": 1,
                });
                let call = self
                    .client
                    .host_call::<Found>(device, methods::SEARCH_THREADS, params);
                let answer = tokio::time::timeout(PATIENCE, call)
                    .await
                    .unwrap_or_else(|_| Err(ClientError::HostUnavailable(device.to_owned())));
                (device, answer)
            }))
            .await;
        let snapshot = self.client.workspace();
        let mut page = MessagePage::default();
        for (device, answer) in answers {
            match answer {
                Ok(found) => page
                    .hits
                    .extend(found.threads.into_iter().filter_map(|thread| {
                        let whole = thread.matched.len() == self.terms.len();
                        let hit = thread.hits.into_iter().next().filter(|_| whole)?;
                        Some(MessageHit {
                            chat_id: thread.chat_id,
                            entry_id: hit.entry_id,
                            snippet: shown(&hit.snippet, &self.terms),
                            from_person: hit.role == MessageRole::User,
                            created_at_ms: hit.created_at,
                            count: thread.hit_count,
                        })
                    })),
                Err(error) => {
                    tracing::info!(%error, device, "thread search");
                    pass.silent.push(device.to_owned());
                    page.unreached.push(device_name(&snapshot, device));
                }
            }
        }
        page.hits
            .sort_by_key(|hit| batch.iter().position(|(_, chat)| *chat == hit.chat_id));
        page.more = pass
            .left
            .iter()
            .any(|(device, _)| !pass.silent.contains(device));
        page
    }
}

fn device_name(snapshot: &WorkspaceSnapshot, id: &str) -> String {
    snapshot
        .device(id)
        .map_or_else(|| "Unknown device".to_owned(), |device| device.name.clone())
}

fn newest_first(snapshot: &WorkspaceSnapshot) -> Vec<&SessionRow> {
    let mut rows: Vec<&SessionRow> = snapshot.sessions.values().map(|row| &**row).collect();
    rows.sort_by(|a, b| {
        b.last_activity_ms
            .cmp(&a.last_activity_ms)
            .then(a.id.cmp(&b.id))
    });
    rows
}

fn touched(project: &ProjectView) -> i64 {
    project
        .sessions
        .iter()
        .map(|row| row.last_activity_ms)
        .max()
        .unwrap_or(project.created_at_ms)
}

impl WorkspaceSnapshot {
    pub fn search_projects(&self, query: &str) -> Vec<ProjectView> {
        let terms = terms(query);
        if terms.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<&ProjectView> = self
            .projects
            .iter()
            .filter(|p| all_in(&p.name, &terms))
            .collect();
        found.sort_by_key(|project| std::cmp::Reverse(touched(project)));
        found.into_iter().cloned().collect()
    }

    pub fn search_tasks(&self, query: &str) -> Vec<TaskRow> {
        let terms = terms(query);
        if terms.is_empty() {
            return Vec::new();
        }
        let page = &self.tasks;
        [&page.needs_you, &page.working, &page.to_do, &page.done]
            .into_iter()
            .flatten()
            .filter(|task| all_in(&format!("{}\n{}", task.title, task.notes), &terms))
            .cloned()
            .collect()
    }

    /// Computers with threads that are off now, so nothing in those threads can be read.
    pub fn unsearched_devices(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for row in newest_first(self) {
            if !row.is_cloud && !row.device_online {
                let name = device_name(self, &row.device_id);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }
}

impl Client {
    pub fn search_messages(&self, query: &str) -> MessageSearch {
        let snapshot = self.workspace();
        // (A sleeping cloud machine would be woken for it.)
        let left = newest_first(&snapshot)
            .into_iter()
            .filter(|row| row.device_online && !row.is_cloud)
            .map(|row| (row.device_id.clone(), row.id.clone()))
            .collect();
        MessageSearch {
            client: self.clone(),
            terms: terms(query),
            pass: tokio::sync::Mutex::new(Pass {
                left,
                started: false,
                silent: Vec::new(),
            }),
        }
    }

    /// Files by name in the projects used last.
    pub async fn search_recent_files(&self, query: &str) -> Vec<FileHit> {
        let terms = terms(query);
        if terms.is_empty() {
            return Vec::new();
        }
        let snapshot = self.workspace();
        let mut projects: Vec<&ProjectView> = snapshot
            .projects
            .iter()
            .filter(|p| p.device_online && !p.is_cloud)
            .collect();
        projects.sort_by_key(|project| std::cmp::Reverse(touched(project)));
        projects.truncate(FILE_PROJECTS);
        let found = futures::future::join_all(projects.iter().map(|project| {
            self.search_files(&project.device_id, None, Some(project.id.clone()), query)
        }))
        .await;
        projects
            .iter()
            .zip(found)
            .flat_map(|(project, files)| {
                let files = files.unwrap_or_else(|error| {
                    tracing::info!(%error, project = project.id, "file search");
                    Vec::new()
                });
                files
                    .into_iter()
                    .filter(|file| !file.is_dir && all_in(&file.path, &terms))
                    .take(FILES_PER_PROJECT)
                    .map(|file| FileHit {
                        path: file.path,
                        project_id: project.id.clone(),
                        project_name: project.name.clone(),
                        device_id: project.device_id.clone(),
                        device_name: device_name(&snapshot, &project.device_id),
                    })
                    .collect::<Vec<_>>()
            })
            .take(FILES)
            .collect()
    }
}
