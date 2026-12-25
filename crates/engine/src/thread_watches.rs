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
    /// Per woken watcher, the threads whose ends led to its wake, through
    /// earlier wakes too: what the wake row records as its cause.
    pub causes: BTreeMap<String, Vec<String>>,
    pub again: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Finishes {
    typed: HashMap<String, DateTime<Utc>>,
    pending: BTreeMap<String, BTreeMap<String, Ended>>,
    causes: BTreeMap<String, BTreeSet<String>>,
    flush_at: Option<DateTime<Utc>>,
}

struct ThreadWatchesInner {
    path: PathBuf,
    state: Mutex<ThreadWatchesFile>,
    finishes: Mutex<Finishes>,
    fold: Mutex<chrono::Duration>,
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
                fold: Mutex::new(
                    chrono::Duration::from_std(crate::takeover::FOLD).unwrap_or_default(),
                ),
            }),
        })
    }

    pub fn set_fold(&self, fold: chrono::Duration) {
        *lock(&self.inner.fold) = fold;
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
    }

    /// Folds the watched threads that finished since the last look into one
    /// wake per watcher `eligible` names; a turn the person drove wakes no
    /// one. `caused_by(thread, since)` names the threads whose ends started
    /// the thread's turn after `since` through a finish wake, read from its
    /// synced transcript: such an end never wakes one of them, so watchers
    /// that watch each other, on any devices, stop after one wake.
    pub fn observe(
        &self,
        looks: &[Look<'_>],
        eligible: impl Fn(&str, &str) -> bool,
        caused_by: impl Fn(&str, Option<&str>) -> BTreeSet<String>,
        now: DateTime<Utc>,
    ) -> Observed {
        let hold = chrono::Duration::milliseconds(crate::takeover::PERSON_HOLD_MS);
        let fold = *lock(&self.inner.fold);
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
            if !ended || drove {
                continue;
            }
            let causes = caused_by(look.thread, before.turn.as_deref());
            for (watcher, threads) in &state.watches {
                if threads.contains(look.thread)
                    && !causes.contains(watcher)
                    && eligible(watcher, look.thread)
                {
                    finishes
                        .pending
                        .entry(watcher.clone())
                        .or_default()
                        .insert(look.thread.to_owned(), look.ended);
                    let led = finishes.causes.entry(watcher.clone()).or_default();
                    led.extend(causes.iter().cloned());
                    led.insert(look.thread.to_owned());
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
                again: Some(flush_at),
                ..Observed::default()
            };
        }
        finishes.flush_at = None;
        let wakes = std::mem::take(&mut finishes.pending)
            .into_iter()
            .map(|(watcher, threads)| (watcher, threads.into_iter().collect()))
            .collect();
        let causes = std::mem::take(&mut finishes.causes)
            .into_iter()
            .map(|(watcher, threads)| (watcher, threads.into_iter().collect()))
            .collect();
        Observed {
            wakes,
            causes,
            again: None,
        }
    }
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

    /// The chats' synced transcripts as watches read them: the causes the
    /// wake row that started each thread's latest turn carries.
    #[derive(Default)]
    struct Started(std::cell::RefCell<BTreeMap<String, BTreeSet<String>>>);

    impl Started {
        fn by_wake(&self, observed: &Observed, watcher: &str) {
            let causes = observed.causes[watcher].iter().cloned().collect();
            self.0.borrow_mut().insert(watcher.to_owned(), causes);
        }
        fn own(&self, thread: &str) {
            self.0.borrow_mut().remove(thread);
        }
        fn caused_by(&self) -> impl Fn(&str, Option<&str>) -> BTreeSet<String> + '_ {
            |thread, _| self.0.borrow().get(thread).cloned().unwrap_or_default()
        }
    }

    fn look<'a>(thread: &'a str, busy: bool, turn: Option<&'static str>) -> Look<'a> {
        Look {
            thread,
            busy,
            turn,
            ended: Ended::Finished,
        }
    }

    fn wake(watcher: &str, thread: &str) -> Vec<(String, Vec<(String, Ended)>)> {
        vec![(watcher.to_string(), vec![(thread.to_string(), Ended::Finished)])]
    }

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
        let none = |_: &str, _: Option<&str>| BTreeSet::new();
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
        assert_eq!(watches.observe(&working, all, none, at(0)), Observed::default());
        let a_done = [
            look("a", false, Some("t1"), Ended::Finished),
            look("b", true, None, Ended::Finished),
        ];
        let folding = watches.observe(&a_done, all, none, at(1));
        assert!(folding.wakes.is_empty());
        assert_eq!(folding.again, Some(at(31)));
        let both = [
            look("a", false, Some("t1"), Ended::Finished),
            look("b", false, None, Ended::Failed),
        ];
        assert!(watches.observe(&both, all, none, at(10)).wakes.is_empty());
        let woken = watches.observe(&both, all, none, at(31));
        assert_eq!(
            woken.wakes,
            wake(&[("a", Ended::Finished), ("b", Ended::Failed)])
        );

        watches.person_typed("a", at(40));
        watches.observe(&[look("a", true, Some("t1"), Ended::Finished)], all, none, at(41));
        let driven = [look("a", false, Some("t2"), Ended::Finished)];
        assert_eq!(watches.observe(&driven, all, none, at(50)), Observed::default());

        watches.observe(&[look("b", true, None, Ended::Failed)], all, none, at(60));
        let restarted = ThreadWatches::open(dir.path()).unwrap();
        let lost = [look("b", false, None, Ended::Stopped)];
        assert!(restarted.observe(&lost, all, none, at(70)).wakes.is_empty());
        assert_eq!(
            restarted.observe(&lost, all, none, at(100)).wakes,
            wake(&[("b", Ended::Stopped)])
        );
    }

    #[test]
    fn chats_that_watch_each_other_on_two_devices_wake_each_other_once() {
        let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let one = ThreadWatches::open(d1.path()).unwrap();
        let two = ThreadWatches::open(d2.path()).unwrap();
        one.change("a", &["b".into()], &[], |_| true).unwrap();
        two.change("b", &["a".into()], &[], |_| true).unwrap();
        let started = Started::default();
        let t0 = Utc::now();
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        let all = |_: &str, _: &str| true;
        let both = |looks: &[Look<'_>], s: i64| {
            (
                one.observe(looks, all, started.caused_by(), at(s)),
                two.observe(looks, all, started.caused_by(), at(s)),
            )
        };

        both(&[look("a", false, None), look("b", true, None)], 0);
        both(&[look("a", false, None), look("b", false, Some("b1"))], 1);
        let (woke_a, _) = both(&[look("a", false, None), look("b", false, Some("b1"))], 31);
        assert_eq!(woke_a.wakes, wake("a", "b"));
        started.by_wake(&woke_a, "a");

        // a's wake turn ends: b, on the other device, hears nothing of it.
        both(&[look("a", true, None), look("b", false, Some("b1"))], 32);
        let a_woke = [look("a", false, Some("a1")), look("b", false, Some("b1"))];
        assert_eq!(both(&a_woke, 40), (Observed::default(), Observed::default()));
        assert_eq!(both(&a_woke, 70), (Observed::default(), Observed::default()));

        // a's own next turn still wakes b, and b's wake turn wakes no one.
        started.own("a");
        both(&[look("a", true, Some("a1")), look("b", false, Some("b1"))], 90);
        let a_own = [look("a", false, Some("a2")), look("b", false, Some("b1"))];
        both(&a_own, 91);
        let (_, woke_b) = both(&a_own, 121);
        assert_eq!(woke_b.wakes, wake("b", "a"));
        started.by_wake(&woke_b, "b");
        both(&[look("a", false, Some("a2")), look("b", true, Some("b1"))], 130);
        let b_woke = [look("a", false, Some("a2")), look("b", false, Some("b2"))];
        assert_eq!(both(&b_woke, 131), (Observed::default(), Observed::default()));
        assert_eq!(both(&b_woke, 170), (Observed::default(), Observed::default()));

        // A wake that lands in a busy watcher joins a turn it did not start: that end counts.
        started.own("a");
        started.own("b");
        both(&[look("a", true, Some("a2")), look("b", true, Some("b2"))], 180);
        let b_own = [look("a", true, Some("a2")), look("b", false, Some("b3"))];
        both(&b_own, 181);
        assert_eq!(both(&b_own, 211).0.wakes, wake("a", "b"));
        let a_after = [look("a", false, Some("a3")), look("b", false, Some("b3"))];
        both(&a_after, 220);
        assert_eq!(both(&a_after, 250).1.wakes, wake("b", "a"));
    }

    #[test]
    fn a_chain_passes_its_wake_on_and_a_longer_cycle_stops() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
        let stores: Vec<_> = dirs.iter().map(|d| ThreadWatches::open(d.path()).unwrap()).collect();
        stores[0].change("a", &["b".into()], &[], |_| true).unwrap();
        stores[1].change("c", &["a".into()], &[], |_| true).unwrap();
        stores[2].change("b", &["c".into()], &[], |_| true).unwrap();
        let started = Started::default();
        let t0 = Utc::now();
        let at = |s: i64| t0 + chrono::Duration::seconds(s);
        let all = |_: &str, _: &str| true;
        let each = |looks: &[Look<'_>], s: i64| -> Vec<Observed> {
            stores
                .iter()
                .map(|store| store.observe(looks, all, started.caused_by(), at(s)))
                .collect()
        };

        each(&[look("a", false, None), look("b", true, None), look("c", false, None)], 0);
        let b_done = [look("a", false, None), look("b", false, Some("b1")), look("c", false, None)];
        each(&b_done, 1);
        let woke = each(&b_done, 31);
        assert_eq!(woke[0].wakes, wake("a", "b"));
        started.by_wake(&woke[0], "a");

        // The chain: c watches a, so a's wake turn wakes c, naming both ends behind it.
        each(&[look("a", true, None), look("b", false, Some("b1")), look("c", false, None)], 32);
        let a_done = [look("a", false, Some("a1")), look("b", false, Some("b1")), look("c", false, None)];
        each(&a_done, 40);
        let woke = each(&a_done, 70);
        assert_eq!(woke[1].wakes, wake("c", "a"));
        assert_eq!(woke[1].causes["c"], vec!["a".to_string(), "b".to_string()]);
        started.by_wake(&woke[1], "c");

        // The cycle closes at b, whose end started it all: c's wake turn wakes no one.
        each(&[look("a", false, Some("a1")), look("b", false, Some("b1")), look("c", true, None)], 72);
        let c_done = [look("a", false, Some("a1")), look("b", false, Some("b1")), look("c", false, Some("c1"))];
        assert!(each(&c_done, 80).iter().all(|o| *o == Observed::default()));
        assert!(each(&c_done, 120).iter().all(|o| *o == Observed::default()));
    }
}
