use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::project_actions::persist_json;

pub const MAX_WATCHED_THREADS: usize = 50;

const STORE_FILE: &str = "thread-watches.json";
const STORE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadWatchesFile {
    version: u32,
    #[serde(default)]
    watches: BTreeMap<String, BTreeSet<String>>,
    /// Kept on disk so a turn the engine lost in a restart still reads as ended.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    marks: BTreeMap<String, Mark>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mark {
    #[serde(default)]
    busy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<String>,
    #[serde(default)]
    failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Finished,
    Stopped,
    Failed,
}

/// A watched thread as the caller reads it now: `busy` while its turn, its
/// subagents, its held background work or its delegated children still run.
pub struct Look<'a> {
    pub thread: &'a str,
    pub busy: bool,
    pub turn: Option<&'a str>,
    pub ended: Ended,
}

#[derive(Debug, Default, PartialEq)]
pub struct Observed {
    pub wakes: Vec<(String, Vec<(String, Ended)>)>,
    pub again: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Finishes {
    typed: HashMap<String, DateTime<Utc>>,
    /// Watchers a finish wake reached while idle, about a thread that watches
    /// them back (directly or through others): the turn that wake starts is
    /// the engine's echo, and counting its end would let the cycle wake
    /// itself forever. A plain chain still hears of it.
    woken: BTreeSet<String>,
    pending: BTreeMap<String, BTreeMap<String, Ended>>,
    flush_at: Option<DateTime<Utc>>,
}

struct ThreadWatchesInner {
    path: PathBuf,
    state: Mutex<ThreadWatchesFile>,
    finishes: Mutex<Finishes>,
}

#[derive(Clone)]
pub struct ThreadWatches {
    inner: Arc<ThreadWatchesInner>,
}

impl ThreadWatches {
    pub fn open(profile_store_root: &Path) -> Result<Self, EngineError> {
        std::fs::create_dir_all(profile_store_root)?;
        let path = profile_store_root.join(STORE_FILE);
        let state = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<ThreadWatchesFile>(&bytes) {
                Ok(file) if file.version == STORE_VERSION => file,
                Ok(_) | Err(_) => {
                    tracing::warn!(path = %path.display(), "unreadable thread watches; starting empty");
                    empty_file()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => empty_file(),
            Err(err) => return Err(err.into()),
        };
        Ok(Self {
            inner: Arc::new(ThreadWatchesInner {
                path,
                state: Mutex::new(state),
                finishes: Mutex::default(),
            }),
        })
    }

    pub fn watched_by(&self, watcher: &str) -> Vec<String> {
        lock(&self.inner.state)
            .watches
            .get(watcher)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn watchers_of(&self, chat_id: &str) -> Vec<String> {
        lock(&self.inner.state)
            .watches
            .iter()
            .filter(|(_, watched)| watched.contains(chat_id))
            .map(|(watcher, _)| watcher.clone())
            .collect()
    }

    pub fn change(
        &self,
        watcher: &str,
        add: &[String],
        remove: &[String],
        live: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>, EngineError> {
        let mut state = lock(&self.inner.state);
        let mut next = state.clone();
        next.watches.retain(|watcher, watched| {
            watched.retain(|id| live(id));
            live(watcher) && !watched.is_empty()
        });
        let watched = next.watches.entry(watcher.to_string()).or_default();
        for id in remove {
            watched.remove(id);
        }
        watched.extend(add.iter().cloned());
        if watched.len() > MAX_WATCHED_THREADS {
            return Err(EngineError::Other(format!(
                "a chat may watch at most {MAX_WATCHED_THREADS} threads"
            )));
        }
        let now: Vec<String> = watched.iter().cloned().collect();
        if now.is_empty() {
            next.watches.remove(watcher);
        }
        if next.watches != state.watches {
            persist_json(&self.inner.path, &next)?;
            *state = next;
        }
        Ok(now)
    }

    pub fn marked(&self, thread: &str) -> bool {
        lock(&self.inner.state).marks.contains_key(thread)
    }

    pub fn person_typed(&self, chat_id: &str, now: DateTime<Utc>) {
        let hold = chrono::Duration::milliseconds(crate::takeover::PERSON_HOLD_MS);
        let mut finishes = lock(&self.inner.finishes);
        finishes.typed.retain(|_, at| now - *at < hold);
        finishes.typed.insert(chat_id.to_owned(), now);
        finishes.woken.remove(chat_id);
    }

    /// A finish wake that never reached its watcher starts no echo turn.
    pub fn wake_failed(&self, watcher: &str) {
        lock(&self.inner.finishes).woken.remove(watcher);
    }

    /// Folds the watched threads that finished since the last look into one
    /// wake per watcher `eligible` names; a turn the person drove, or one a
    /// finish wake started in an idle watcher of a watch cycle, wakes no one.
    pub fn observe(
        &self,
        looks: &[Look<'_>],
        eligible: impl Fn(&str, &str) -> bool,
        now: DateTime<Utc>,
    ) -> Observed {
        let hold = chrono::Duration::milliseconds(crate::takeover::PERSON_HOLD_MS);
        let fold = chrono::Duration::from_std(crate::takeover::FOLD).unwrap_or_default();
        let mut state = lock(&self.inner.state);
        let mut finishes = lock(&self.inner.finishes);
        let mut marks = state.marks.clone();
        let watched: BTreeSet<String> = state.watches.values().flatten().cloned().collect();
        marks.retain(|id, _| watched.contains(id));
        for look in looks.iter().filter(|look| watched.contains(look.thread)) {
            let mark = Mark {
                busy: look.busy,
                turn: look.turn.map(str::to_owned),
                failed: !look.busy && look.ended == Ended::Failed,
            };
            let Some(before) = marks.insert(look.thread.to_owned(), mark.clone()) else {
                continue;
            };
            let ended = !mark.busy
                && (before.busy
                    || (mark.turn.is_some() && mark.turn != before.turn)
                    || (mark.failed && !before.failed));
            let drove = finishes
                .typed
                .get(look.thread)
                .is_some_and(|at| now - *at < hold);
            let echo = ended && finishes.woken.remove(look.thread);
            if !ended || drove || echo {
                continue;
            }
            for (watcher, threads) in &state.watches {
                if threads.contains(look.thread) && eligible(watcher, look.thread) {
                    finishes
                        .pending
                        .entry(watcher.clone())
                        .or_default()
                        .insert(look.thread.to_owned(), look.ended);
                }
            }
        }
        if marks != state.marks {
            let next = ThreadWatchesFile {
                marks,
                ..state.clone()
            };
            match persist_json(&self.inner.path, &next) {
                Ok(()) => *state = next,
                Err(err) => tracing::warn!(error = %err, "saving watched threads' marks failed"),
            }
        }
        if finishes.pending.is_empty() {
            finishes.flush_at = None;
            return Observed::default();
        }
        let flush_at = *finishes.flush_at.get_or_insert(now + fold);
        if flush_at > now {
            return Observed {
                wakes: Vec::new(),
                again: Some(flush_at),
            };
        }
        finishes.flush_at = None;
        let wakes: Vec<(String, Vec<(String, Ended)>)> = std::mem::take(&mut finishes.pending)
            .into_iter()
            .map(|(watcher, threads)| (watcher, threads.into_iter().collect()))
            .collect();
        for (watcher, threads) in &wakes {
            let idle = !looks.iter().any(|look| look.thread == *watcher && look.busy);
            if idle
                && threads
                    .iter()
                    .any(|(thread, _)| watches_back(&state.watches, thread, watcher))
            {
                finishes.woken.insert(watcher.clone());
            }
        }
        Observed { wakes, again: None }
    }
}

/// Whether `from` watches `to`, directly or through threads it watches.
fn watches_back(watches: &BTreeMap<String, BTreeSet<String>>, from: &str, to: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![from];
    while let Some(id) = next.pop() {
        for watched in watches.get(id).into_iter().flatten() {
            if watched == to {
                return true;
            }
            if seen.insert(watched.as_str()) {
                next.push(watched);
            }
        }
    }
    false
}

fn empty_file() -> ThreadWatchesFile {
    ThreadWatchesFile {
        version: STORE_VERSION,
        watches: BTreeMap::new(),
        marks: BTreeMap::new(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watches_survive_reopen_and_drop_gone_chats() {
        let dir = tempfile::tempdir().unwrap();
        let watches = ThreadWatches::open(dir.path()).unwrap();
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        watches
            .change("lead", &ids(&["a", "b"]), &[], |_| true)
            .unwrap();
        watches
            .change("other", &ids(&["a"]), &[], |_| true)
            .unwrap();
        let reopened = ThreadWatches::open(dir.path()).unwrap();
        assert_eq!(reopened.watched_by("lead"), ids(&["a", "b"]));
        let mut watchers = reopened.watchers_of("a");
        watchers.sort();
        assert_eq!(watchers, ids(&["lead", "other"]));

        let now = reopened
            .change("lead", &[], &ids(&["a"]), |id| id != "other")
            .unwrap();
        assert_eq!(now, ids(&["b"]));
        assert!(reopened.watchers_of("a").is_empty());
        assert!(reopened.watched_by("other").is_empty());
    }

    #[test]
    fn ends_fold_into_one_wake_skip_the_persons_turns_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let watches = ThreadWatches::open(dir.path()).unwrap();
        watches
            .change("lead", &["a".into(), "b".into()], &[], |_| true)
            .unwrap();
        let t0 = Utc::now();
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        let look = |thread, busy, turn, ended| Look {
            thread,
            busy,
            turn,
            ended,
        };
        let all = |_: &str, _: &str| true;
        let wake = |ends: &[(&str, Ended)]| {
            vec![(
                "lead".to_string(),
                ends.iter()
                    .map(|(id, end)| (id.to_string(), *end))
                    .collect(),
            )]
        };

        let working = [
            look("a", true, None, Ended::Finished),
            look("b", true, None, Ended::Finished),
        ];
        assert_eq!(watches.observe(&working, all, at(0)), Observed::default());
        let a_done = [
            look("a", false, Some("t1"), Ended::Finished),
            look("b", true, None, Ended::Finished),
        ];
        let folding = watches.observe(&a_done, all, at(1));
        assert!(folding.wakes.is_empty());
        assert_eq!(folding.again, Some(at(31)));
        let both = [
            look("a", false, Some("t1"), Ended::Finished),
            look("b", false, None, Ended::Failed),
        ];
        assert!(watches.observe(&both, all, at(10)).wakes.is_empty());
        let woken = watches.observe(&both, all, at(31));
        assert_eq!(
            woken.wakes,
            wake(&[("a", Ended::Finished), ("b", Ended::Failed)])
        );

        watches.person_typed("a", at(40));
        watches.observe(&[look("a", true, Some("t1"), Ended::Finished)], all, at(41));
        let driven = [look("a", false, Some("t2"), Ended::Finished)];
        assert_eq!(watches.observe(&driven, all, at(50)), Observed::default());

        watches.observe(&[look("b", true, None, Ended::Failed)], all, at(60));
        let restarted = ThreadWatches::open(dir.path()).unwrap();
        let lost = [look("b", false, None, Ended::Stopped)];
        assert!(restarted.observe(&lost, all, at(70)).wakes.is_empty());
        assert_eq!(
            restarted.observe(&lost, all, at(100)).wakes,
            wake(&[("b", Ended::Stopped)])
        );
    }

    #[test]
    fn chats_that_watch_each_other_do_not_wake_each_other_for_their_wake_turns() {
        let dir = tempfile::tempdir().unwrap();
        let watches = ThreadWatches::open(dir.path()).unwrap();
        watches.change("a", &["b".into()], &[], |_| true).unwrap();
        watches.change("b", &["a".into()], &[], |_| true).unwrap();
        let t0 = Utc::now();
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        let look = |thread, busy, turn| Look {
            thread,
            busy,
            turn,
            ended: Ended::Finished,
        };
        let all = |_: &str, _: &str| true;
        let wake = |watcher: &str, thread: &str| {
            vec![(watcher.to_string(), vec![(thread.to_string(), Ended::Finished)])]
        };

        watches.observe(&[look("a", false, None), look("b", true, None)], all, at(0));
        let b_done = [look("a", false, None), look("b", false, Some("b1"))];
        watches.observe(&b_done, all, at(1));
        assert_eq!(watches.observe(&b_done, all, at(31)).wakes, wake("a", "b"));

        // a's wake turn ends: b hears nothing of it.
        watches.observe(&[look("a", true, None), look("b", false, Some("b1"))], all, at(32));
        let a_woke = [look("a", false, Some("a1")), look("b", false, Some("b1"))];
        assert_eq!(watches.observe(&a_woke, all, at(40)), Observed::default());
        assert_eq!(watches.observe(&a_woke, all, at(80)), Observed::default());

        // a's own next turn still wakes b, and b's wake turn wakes no one.
        watches.observe(&[look("a", true, Some("a1")), look("b", false, Some("b1"))], all, at(90));
        let a_own = [look("a", false, Some("a2")), look("b", false, Some("b1"))];
        watches.observe(&a_own, all, at(91));
        assert_eq!(watches.observe(&a_own, all, at(121)).wakes, wake("b", "a"));
        watches.observe(&[look("a", false, Some("a2")), look("b", true, Some("b1"))], all, at(130));
        let b_woke = [look("a", false, Some("a2")), look("b", false, Some("b2"))];
        assert_eq!(watches.observe(&b_woke, all, at(131)), Observed::default());
        assert_eq!(watches.observe(&b_woke, all, at(170)), Observed::default());

        // A wake that lands in a busy watcher joins a turn it did not start: that end counts.
        watches.observe(&[look("a", true, Some("a2")), look("b", true, Some("b2"))], all, at(180));
        let b_own = [look("a", true, Some("a2")), look("b", false, Some("b3"))];
        watches.observe(&b_own, all, at(181));
        assert_eq!(watches.observe(&b_own, all, at(211)).wakes, wake("a", "b"));
        let a_after = [look("a", false, Some("a3")), look("b", false, Some("b3"))];
        watches.observe(&a_after, all, at(220));
        assert_eq!(watches.observe(&a_after, all, at(250)).wakes, wake("b", "a"));
    }

    #[test]
    fn a_watcher_woken_in_a_chain_still_wakes_its_own_watcher() {
        let dir = tempfile::tempdir().unwrap();
        let watches = ThreadWatches::open(dir.path()).unwrap();
        watches.change("c", &["a".into()], &[], |_| true).unwrap();
        watches.change("a", &["b".into()], &[], |_| true).unwrap();
        let t0 = Utc::now();
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        let look = |thread, busy, turn| Look {
            thread,
            busy,
            turn,
            ended: Ended::Finished,
        };
        let all = |_: &str, _: &str| true;
        let wake = |watcher: &str, thread: &str| {
            vec![(watcher.to_string(), vec![(thread.to_string(), Ended::Finished)])]
        };

        watches.observe(&[look("a", false, None), look("b", true, None)], all, at(0));
        let b_done = [look("a", false, None), look("b", false, Some("b1"))];
        watches.observe(&b_done, all, at(1));
        assert_eq!(watches.observe(&b_done, all, at(31)).wakes, wake("a", "b"));
        watches.observe(&[look("a", true, None), look("b", false, Some("b1"))], all, at(32));
        let a_done = [look("a", false, Some("a1")), look("b", false, Some("b1"))];
        watches.observe(&a_done, all, at(40));
        assert_eq!(watches.observe(&a_done, all, at(70)).wakes, wake("c", "a"));
    }
}
