use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use zeron_proto::{Chat, Session};

use crate::EngineError;
use crate::project_actions::persist_json;

pub const PERSON_HOLD_MS: i64 = 10 * 60 * 1000;
pub const FOLD: Duration = Duration::from_secs(30);
pub const CLOSE_WAIT: Duration = Duration::from_secs(3);

const STORE_FILE: &str = "takeover.json";
const STORE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TakeoverFile {
    version: u32,
    #[serde(default)]
    holder: Option<String>,
    #[serde(default)]
    typed: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tabs {
    #[serde(default)]
    pub open: Vec<String>,
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub viewing: Vec<String>,
}

impl Tabs {
    fn keeps(&self, id: &str) -> Option<&'static str> {
        let has = |list: &[String]| list.iter().any(|open| open == id);
        if !has(&self.open) {
            Some("it has no tab")
        } else if has(&self.pinned) {
            Some("its tab is pinned")
        } else if has(&self.viewing) {
            Some("the person is looking at it")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeoverView {
    pub holder: Option<String>,
    pub managed: Vec<String>,
    pub person: Vec<String>,
    pub tabs: Option<Tabs>,
    pub close_tabs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Joined,
    TurnEnded,
    Errored,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    turn: Option<String>,
    errored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relay {
    pub thread: String,
    pub request: String,
}

struct State {
    file: TakeoverFile,
    tabs: Option<Tabs>,
    closing: BTreeSet<String>,
    relays: HashMap<(String, String), Relay>,
    seen: Option<HashMap<String, Seen>>,
    changes: BTreeMap<String, BTreeSet<Change>>,
    flush_at: Option<tokio::time::Instant>,
}

struct Inner {
    path: PathBuf,
    state: Mutex<State>,
    poke: Notify,
    view: watch::Sender<TakeoverView>,
}

#[derive(Clone)]
pub struct Takeover {
    inner: Arc<Inner>,
}

impl Takeover {
    pub fn open(profile_store_root: &Path) -> Result<Self, EngineError> {
        std::fs::create_dir_all(profile_store_root)?;
        let path = profile_store_root.join(STORE_FILE);
        let file = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<TakeoverFile>(&bytes) {
                Ok(file) if file.version == STORE_VERSION => file,
                Ok(_) | Err(_) => {
                    tracing::warn!(path = %path.display(), "unreadable takeover; starting with none");
                    empty_file()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => empty_file(),
            Err(err) => return Err(err.into()),
        };
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                state: Mutex::new(State {
                    file,
                    tabs: None,
                    closing: BTreeSet::new(),
                    relays: HashMap::new(),
                    seen: None,
                    changes: BTreeMap::new(),
                    flush_at: None,
                }),
                poke: Notify::new(),
                view: watch::Sender::new(TakeoverView::default()),
            }),
        })
    }

    pub fn tabs(&self) -> Option<Tabs> {
        lock(&self.inner.state).tabs.clone()
    }

    pub fn holder(&self) -> Option<String> {
        lock(&self.inner.state).file.holder.clone()
    }

    pub fn watch(&self) -> watch::Receiver<TakeoverView> {
        self.inner.view.subscribe()
    }

    pub fn view(&self) -> TakeoverView {
        self.inner.view.borrow().clone()
    }

    pub async fn poked(&self) {
        self.inner.poke.notified().await
    }

    fn write(&self, state: &mut State, next: TakeoverFile) -> Result<(), EngineError> {
        if next != state.file {
            persist_json(&self.inner.path, &next)?;
            state.file = next;
        }
        self.inner.poke.notify_one();
        Ok(())
    }

    pub fn start(&self, chat_id: &str) -> Result<Result<(), String>, EngineError> {
        let mut state = lock(&self.inner.state);
        match state.file.holder.as_deref() {
            Some(holder) if holder == chat_id => return Ok(Ok(())),
            Some(holder) => return Ok(Err(holder.to_owned())),
            None => {}
        }
        let next = TakeoverFile {
            holder: Some(chat_id.to_owned()),
            typed: BTreeMap::new(),
            ..state.file.clone()
        };
        state.seen = None;
        state.changes.clear();
        state.flush_at = None;
        self.write(&mut state, next)?;
        Ok(Ok(()))
    }

    pub fn release(&self) -> Result<(), EngineError> {
        let mut state = lock(&self.inner.state);
        state.seen = None;
        state.changes.clear();
        state.flush_at = None;
        state.closing.clear();
        state.relays.clear();
        self.write(&mut state, empty_file())
    }

    pub fn person_typed(&self, chat_id: &str, now_ms: i64) -> Result<(), EngineError> {
        let mut state = lock(&self.inner.state);
        if state
            .file
            .holder
            .as_deref()
            .is_none_or(|holder| holder == chat_id)
        {
            return Ok(());
        }
        let mut next = state.file.clone();
        next.typed.retain(|_, at| now_ms - *at < PERSON_HOLD_MS);
        next.typed.insert(chat_id.to_owned(), now_ms);
        self.write(&mut state, next)
    }

    fn person_holds(state: &State, chat_id: &str, now_ms: i64) -> bool {
        state
            .file
            .typed
            .get(chat_id)
            .is_some_and(|at| now_ms - *at < PERSON_HOLD_MS)
    }

    pub fn set_tabs(&self, tabs: Tabs) {
        let mut state = lock(&self.inner.state);
        state.closing.retain(|id| tabs.keeps(id).is_none());
        state.tabs = Some(tabs);
        self.inner.poke.notify_one();
    }

    pub fn close_tabs(&self, ids: &[String]) -> (Vec<String>, Vec<(String, &'static str)>) {
        let mut state = lock(&self.inner.state);
        let mut asked = Vec::new();
        let mut kept = Vec::new();
        for id in ids {
            match state.tabs.as_ref().map(|tabs| tabs.keeps(id)) {
                None => kept.push((id.clone(), "the app has not said which tabs are open")),
                Some(Some(why)) => kept.push((id.clone(), why)),
                Some(None) => asked.push(id.clone()),
            }
        }
        state.closing.extend(asked.iter().cloned());
        self.inner.poke.notify_one();
        (asked, kept)
    }

    pub fn give_up_closing(&self, ids: &[String]) {
        let mut state = lock(&self.inner.state);
        for id in ids {
            state.closing.remove(id);
        }
        self.inner.poke.notify_one();
    }

    pub fn relay(&self, holder: &str, ask: &str, relay: Relay) {
        lock(&self.inner.state)
            .relays
            .insert((holder.to_owned(), ask.to_owned()), relay);
    }

    pub fn take_relay(&self, chat_id: &str, request_id: &str) -> Option<Relay> {
        lock(&self.inner.state)
            .relays
            .remove(&(chat_id.to_owned(), request_id.to_owned()))
    }

    pub fn observe(
        &self,
        chats: &[Chat],
        sessions: &[Session],
        device: &str,
        settle_after_days: u32,
        now: DateTime<Utc>,
        flush: bool,
    ) -> Observed {
        let mut state = lock(&self.inner.state);
        if !flush {
            self.inner.poke.notify_one();
        }
        let now_ms = now.timestamp_millis();
        let Some(holder) = state.file.holder.clone() else {
            let view = TakeoverView {
                tabs: state.tabs.clone(),
                ..TakeoverView::default()
            };
            self.inner.view.send_if_modified(|old| replace(old, view));
            return Observed::default();
        };
        let scope: Vec<&Chat> = chats
            .iter()
            .filter(|chat| in_scope(chat, &holder, device))
            .filter(|chat| {
                let session = sessions.iter().find(|s| s.chat_id == chat.id);
                let status = zeron_proto::view::thread_status(session, now);
                !(matches!(status, "idle" | "errored")
                    && chat.settled_at(settle_after_days, now).is_some())
            })
            .collect();
        let (person, managed): (Vec<&Chat>, Vec<&Chat>) = scope
            .into_iter()
            .partition(|chat| Self::person_holds(&state, &chat.id, now_ms));
        let first_look = state.seen.is_none();
        let mut seen = state.seen.take().unwrap_or_default();
        let mut next = HashMap::new();
        let mut found: Vec<(String, Change)> = Vec::new();
        for chat in &managed {
            let session = sessions.iter().find(|s| s.chat_id == chat.id);
            let mark = Seen {
                turn: session.and_then(|s| s.last_completed_turn.clone()),
                errored: zeron_proto::view::thread_status(session, now) == "errored",
            };
            match seen.remove(&chat.id) {
                None if first_look => {}
                None => found.push((chat.id.clone(), Change::Joined)),
                Some(before) => {
                    if mark.turn.is_some() && mark.turn != before.turn {
                        found.push((chat.id.clone(), Change::TurnEnded));
                    }
                    if mark.errored && !before.errored {
                        found.push((chat.id.clone(), Change::Errored));
                    }
                }
            }
            next.insert(chat.id.clone(), mark);
        }
        state.seen = Some(next);
        if !found.is_empty() && state.flush_at.is_none() {
            state.flush_at = Some(tokio::time::Instant::now() + FOLD);
        }
        for (id, change) in found {
            state.changes.entry(id).or_default().insert(change);
        }
        let managed_ids: Vec<String> = managed.iter().map(|chat| chat.id.clone()).collect();
        state.changes.retain(|id, _| managed_ids.contains(id));
        let due = flush
            && state
                .flush_at
                .is_some_and(|at| at <= tokio::time::Instant::now());
        let changes = if due {
            state.flush_at = None;
            std::mem::take(&mut state.changes)
        } else {
            BTreeMap::new()
        };
        if state.changes.is_empty() {
            state.flush_at = None;
        }
        let hold_ends = person
            .iter()
            .filter_map(|chat| state.file.typed.get(&chat.id))
            .min()
            .map(|at| Duration::from_millis((at + PERSON_HOLD_MS - now_ms).max(0) as u64 + 50));
        let again = match (state.flush_at, hold_ends) {
            (Some(flush), Some(hold)) => Some(flush.min(tokio::time::Instant::now() + hold)),
            (Some(flush), None) => Some(flush),
            (None, Some(hold)) => Some(tokio::time::Instant::now() + hold),
            (None, None) => None,
        };
        let view = TakeoverView {
            holder: Some(holder.clone()),
            managed: managed_ids,
            person: person.iter().map(|chat| chat.id.clone()).collect(),
            tabs: state.tabs.clone(),
            close_tabs: state.closing.iter().cloned().collect(),
        };
        self.inner.view.send_if_modified(|old| replace(old, view));
        Observed {
            holder: Some(holder),
            changes,
            again,
        }
    }
}

#[derive(Default)]
pub struct Observed {
    pub holder: Option<String>,
    pub changes: BTreeMap<String, BTreeSet<Change>>,
    pub again: Option<tokio::time::Instant>,
}

pub fn in_scope(chat: &Chat, holder: &str, device: &str) -> bool {
    chat.device_id == device
        && chat.id != holder
        && !chat.archived
        && !chat.is_system()
        && chat
            .relation()
            .is_none_or(|r| r.works_for == zeron_proto::threads::WorksFor::Person)
}

// Reads the approval's own wording, so a doubtful one goes to the person.
pub fn irreversible(question: &str) -> bool {
    let text: String = question
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !matches!(c, '\\' | '\'' | '"'))
        .collect();
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| !word.is_empty())
        .collect();
    let has = |word: &str| words.contains(&word);
    let any = |list: &[&str]| list.iter().any(|word| has(word));
    let pair = |a: &str, b: &str| words.windows(2).any(|w| w[0] == a && w[1] == b);
    any(&["push", "merge"])
        || any(&[
            "rm", "rmdir", "unlink", "delete", "--delete", "-delete", "remove", "truncate",
            "destroy", "trash",
        ])
        || (has("git")
            && ((has("reset") && has("--hard"))
                || (has("restore") && any(&["--worktree", "-w"]))
                || (has("switch") && has("--discard-changes"))
                || (has("clean") && words.iter().any(|w| w.starts_with('-') && w.contains('f')))
                // A name after it may be a file as well as a branch: only a new branch is safe.
                || words.iter().enumerate().any(|(i, word)| {
                    *word == "checkout" && words.get(i + 1) != Some(&"-b")
                })))
        || pair("git", "clean")
        || pair("stash", "drop")
        || pair("stash", "clear")
        || pair("drop", "table")
        || pair("drop", "database")
        || (has("branch") && has("-d"))
        || (has("git") && has("restore") && !has("--staged"))
        || any(&["--force", "--force-with-lease"])
        || (has("mv") && has("-f"))
        || any(&["shred", "dd", "mkfs"])
        || any(&[
            "publish",
            "deploy",
            "send",
            "post",
            "sendmail",
            "mail",
            "scp",
            "rsync",
            "ssh",
            "sftp",
            "ftp",
            "nc",
            "netcat",
            "telnet",
            "aws",
            "gcloud",
            "kubectl",
            "terraform",
        ])
        || any(&["eval", "osascript", "sudo"])
        || (any(&[
            "sh", "bash", "zsh", "python", "python3", "node", "deno", "bun", "ruby", "perl", "php",
        ]) && any(&["-c", "-e", "-lc", "-ic", "--eval"]))
        || (any(&["curl", "wget"])
            && (any(&["put", "patch", "-d", "-t"])
                || question.contains(" -F")
                || words.iter().any(|word| {
                    (word.starts_with("-x") && word.len() > 2 && *word != "-xget")
                        || ["--data", "--form", "--json", "--upload", "--post", "--body"]
                            .iter()
                            .any(|flag| word.starts_with(flag))
                })))
        || (has("gh") && any(&["create", "comment", "edit", "close", "review", "api"]))
}

fn replace(old: &mut TakeoverView, new: TakeoverView) -> bool {
    if *old == new {
        return false;
    }
    *old = new;
    true
}

fn empty_file() -> TakeoverFile {
    TakeoverFile {
        version: STORE_VERSION,
        holder: None,
        typed: BTreeMap::new(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_that_cannot_be_undone_is_the_persons() {
        for question in [
            "Execute `git push origin main`",
            "Execute `gh pr merge 12 --squash`",
            "Execute `rm -rf build`",
            "Execute `git reset --hard HEAD~1`",
            "Execute `git branch -D old`",
            "Use slack_post_message",
            "Execute `curl -X PUT --data @a.json https://example.com`",
            "Execute `npm publish`",
            "Execute `git -C /repo p\\ush origin main`",
            "Execute `curl -XPOST https://example.com`",
            "Execute `curl --data-raw x https://example.com`",
            "Execute `python3 -c 'import shutil; shutil.rmtree(\"x\")'`",
            "Execute `bash -lc 'make release'`",
            "Execute `git checkout -- src/lib.rs`",
            "Execute `git checkout .`",
            "Execute `git checkout -f main`",
            "Execute `git checkout HEAD src/lib.rs`",
            "Execute `git checkout -b new && git checkout .`",
            "Execute `git switch --discard-changes main`",
            "Execute `git restore --staged --worktree src/lib.rs`",
            "Execute `git reset -q --hard`",
            "Execute `git -C app clean -fd`",
            "Execute `mv -f new.txt old.txt`",
            "Execute `curl -F file=@a.zip https://example.com`",
        ] {
            assert!(irreversible(question), "{question}");
        }
        for question in [
            "Execute `cargo test -p zeron-mcp --release`",
            "Execute `curl -o main.jpg https://example.com/a.jpg`",
            "Edit src/lib.rs",
            "Execute `git commit -m wip`",
            "Execute `git merge-base main HEAD`",
            "Execute `mkdir -p out/reports`",
            "Execute `curl -X GET https://example.com/a.json`",
            "Execute `python3 scripts/check.py`",
            "Execute `git restore --staged src/lib.rs`",
            "Execute `git checkout -b feature`",
            "Execute `git switch main`",
            "Execute `git reset -q HEAD src/lib.rs`",
            "Execute `git stash`",
            "Execute `curl -f https://example.com/a.json`",
        ] {
            assert!(!irreversible(question), "{question}");
        }
    }

    #[test]
    fn a_takeover_survives_reopen_and_has_one_holder() {
        let dir = tempfile::tempdir().unwrap();
        let takeover = Takeover::open(dir.path()).unwrap();
        assert_eq!(takeover.start("lead").unwrap(), Ok(()));
        assert_eq!(takeover.start("other").unwrap(), Err("lead".to_string()));
        let reopened = Takeover::open(dir.path()).unwrap();
        assert_eq!(reopened.holder().as_deref(), Some("lead"));
        reopened.set_tabs(Tabs {
            open: ["a", "b", "c"].map(String::from).to_vec(),
            pinned: vec!["a".into()],
            viewing: vec!["b".into()],
        });
        let (asked, kept) = reopened.close_tabs(&["a", "b", "c", "d"].map(String::from));
        assert_eq!(asked, ["c"]);
        assert_eq!(
            kept,
            [
                ("a".to_string(), "its tab is pinned"),
                ("b".to_string(), "the person is looking at it"),
                ("d".to_string(), "it has no tab"),
            ]
        );
        reopened.release().unwrap();
        assert_eq!(Takeover::open(dir.path()).unwrap().holder(), None);
    }
}
