//! What the phone asks its computers for Today's card: the runs, the accounts and the pull requests.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;
use serde_json::json;
use tokio::sync::{Mutex, OwnedMutexGuard};
use zeron_proto::{ChangeRequestFilter, ChangeRequestListItem, TodayRunsRequest, capabilities};
use zeron_rpc::methods;

use super::{Client, fresh};
use crate::error::ClientError;
use crate::{lock, now_ms};

const RUNS_FRESH_MS: i64 = 30_000;
const PULL_REQUESTS_FRESH_MS: i64 = 3 * 60_000;
/// A page refused with nothing to show for it: GitHub may be well again soon.
const REFUSED_FRESH_MS: i64 = 30_000;
/// How old a page a computer kept may be: it gives that one for a month.
const KEPT_PAGE_MS: i64 = 10 * 60_000;
/// How long the list waits for the answer to a question that is out before it asks itself.
const WAITS_FOR_ANOTHER: Duration = Duration::from_secs(8);
/// What the card counts of a repository.
const FILTERS: [ChangeRequestFilter; 2] = [
    ChangeRequestFilter::Authored,
    ChangeRequestFilter::Reviewing,
];

/// What a computer was asked, and which of its answers are shown. The list asks each time it comes on screen.
#[derive(Default)]
pub(super) struct Asked {
    figures: Line,
    pull_requests: Line,
    /// Questions so far. An answer never covers a later question's; the clock can't tell which that is, it may be set.
    count: u64,
    day_start: i64,
    /// The question whose runs are shown, and when it was asked.
    runs: (u64, i64),
    /// The last question whose runs did not come.
    lost: u64,
    accounts: u64,
    /// One for each repository of the computer and each of [`FILTERS`].
    pages: BTreeMap<PageKey, Page>,
}

type PageKey = (String, usize);

#[derive(Default)]
struct Page {
    asked: u64,
    /// When the last question that was answered was asked, and how long that will do.
    read: (i64, i64),
    /// The last questions that GitHub answered, and that the computer answered with what it kept.
    github: u64,
    kept: u64,
    shown: Option<Vec<ChangeRequestListItem>>,
}

/// Who asks waits for a question that is out, a person who pulls does not.
#[derive(Default, Clone)]
struct Line {
    out: Arc<Mutex<()>>,
    waits: Arc<Mutex<()>>,
}

impl Line {
    /// The outer `None`: another waits already, and asks for both.
    async fn turn(self, anew: bool) -> Option<Option<OwnedMutexGuard<()>>> {
        if anew {
            return Some(self.out.try_lock_owned().ok());
        }
        let _waits = self.waits.try_lock_owned().ok()?;
        let turn = tokio::time::timeout(WAITS_FOR_ANOTHER, self.out.lock_owned());
        Some(turn.await.ok())
    }
}

impl Asked {
    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }
}

impl Client {
    pub async fn refresh_today(&self) {
        self.ask_for_today(false).await;
    }

    /// The person asked for new figures: only an answer to a question sent after this will do.
    pub async fn refresh_today_now(&self) {
        self.ask_for_today(true).await;
    }

    async fn ask_for_today(&self, anew: bool) {
        let hosts: Vec<(String, bool)> = self
            .workspace()
            .devices
            .iter()
            .filter(|d| d.is_execution_host && d.online)
            .map(|d| {
                let page = capabilities::PULL_REQUESTS_PAGE_V1;
                (d.id.clone(), d.capabilities.iter().any(|c| c == page))
            })
            .collect();
        let figures = async {
            let questions = join_all(hosts.iter().map(|(id, _)| self.ask_for_figures(id, anew)));
            // A computer that needed no asking has not failed, nor one that answered a later question.
            let failed = hosts
                .iter()
                .zip(questions.await)
                .all(|((id, _), question)| {
                    question.is_some_and(|question| {
                        self.today_asked(id, |asked| asked.runs.0 < question)
                    })
                });
            if failed {
                self.inner.workspace.set_today_refresh(false);
                self.inner.recompute_workspace();
            }
        };
        let paged = hosts.iter().filter(|(_, pages)| *pages);
        let pull_requests = join_all(paged.map(|(id, _)| self.ask_for_pull_requests(id, anew)));
        tokio::join!(figures, pull_requests);
    }

    fn today_asked<T>(&self, device_id: &str, with: impl FnOnce(&mut Asked) -> T) -> T {
        let mut hosts = lock(&self.inner.today_asked);
        with(hosts.entry(device_id.to_owned()).or_default())
    }

    /// The runs and the accounts, each shown when it comes. `None` when those shown will do.
    async fn ask_for_figures(&self, device_id: &str, anew: bool) -> Option<u64> {
        let line = self.today_asked(device_id, |asked| asked.figures.clone());
        let turn = line.turn(anew).await?;
        let (question, at, day_start) = self.today_asked(device_id, |asked| {
            let day = zeron_proto::today::work_day_start(chrono::Local::now()).timestamp_millis();
            if asked.day_start != day {
                asked.day_start = day;
                asked.runs.1 = 0;
            }
            let now = now_ms();
            let shown = !anew && fresh(asked.runs.1, now - RUNS_FRESH_MS);
            (!shown).then(|| (asked.next(), now, day))
        })?;
        let workspace = &self.inner.workspace;
        let runs = async {
            let request = TodayRunsRequest {
                since_ms: day_start,
                chat_ids: None,
            };
            let runs = self
                .host_call(device_id, methods::GET_TODAY_RUNS, json!(request))
                .await;
            match runs {
                Ok(runs) => {
                    self.today_asked(device_id, |asked| {
                        if asked.day_start == day_start && asked.runs.0 < question {
                            asked.runs = (question, at);
                            // A later question that failed is what the card tells of.
                            if asked.lost < question {
                                workspace.set_today_refresh(true);
                            }
                            workspace.put_today(device_id, Some(runs), None);
                        }
                    });
                    self.inner.recompute_workspace();
                }
                Err(_) => {
                    self.today_asked(device_id, |asked| asked.lost = asked.lost.max(question))
                }
            }
            drop(turn);
        };
        let accounts = async {
            let accounts = self
                .host_call(device_id, methods::LIST_AGENT_ACCOUNTS, json!({}))
                .await;
            if let Ok(accounts) = accounts {
                self.today_asked(device_id, |asked| {
                    if asked.accounts < question {
                        asked.accounts = question;
                        workspace.put_today(device_id, None, Some(accounts));
                    }
                });
                self.inner.recompute_workspace();
            }
        };
        tokio::join!(runs, accounts);
        Some(question)
    }

    async fn ask_for_pull_requests(&self, device_id: &str, anew: bool) {
        let line = self.today_asked(device_id, |asked| asked.pull_requests.clone());
        let Some(_turn) = line.turn(anew).await else {
            return;
        };
        let question = self.today_asked(device_id, Asked::next);
        let Ok(repositories) = self.checked_out_repositories(device_id, anew).await else {
            return;
        };
        let mut pages: Vec<PageKey> = repositories
            .into_iter()
            .flat_map(|(name, _)| (0..FILTERS.len()).map(move |filter| (name.clone(), filter)))
            .collect();
        self.show_pull_requests(device_id, |shown| {
            shown.retain(|page, _| pages.contains(page));
            let now = now_ms();
            pages.retain(|page| {
                let (at, lasts) = shown.entry(page.clone()).or_default().read;
                anew || !fresh(at, now - lasts)
            });
        });
        if pages.is_empty() {
            return;
        }
        let asks = pages
            .into_iter()
            .map(|page| self.ask_for_page(device_id, page, question, anew));
        join_all(asks).await;
        self.inner.recompute_workspace();
    }

    /// The page the computer kept shows while GitHub is asked for one that is not old.
    async fn ask_for_page(&self, device_id: &str, page: PageKey, question: u64, anew: bool) {
        let at = now_ms();
        let (repository, filter) = (page.0.as_str(), FILTERS[page.1]);
        let ask = |refresh| self.pull_request_page(device_id, repository, filter, None, refresh);
        let before = self.today_asked(device_id, |asked| {
            let page = asked.pages.get_mut(&page)?;
            page.asked = question;
            Some((page.github, page.shown.is_some()))
        });
        let Some((github, shown)) = before else {
            return;
        };
        let kept = async {
            let kept = ask(false).await?;
            // The computer's clock may be ahead of this one's.
            let young = kept
                .fetched_at
                .is_none_or(|at| (now_ms() - at.timestamp_millis()).abs() < KEPT_PAGE_MS);
            self.show_pull_requests(device_id, |pages| {
                // What GitHub answered since is newer than what the computer kept then.
                if let Some(page) = pages.get_mut(&page)
                    && page.github == github
                    && page.kept < question
                {
                    (page.kept, page.shown) = (question, Some(kept.items));
                }
            });
            Ok::<_, ClientError>(young)
        };
        let new = async {
            let new = ask(true).await?;
            self.show_pull_requests(device_id, |pages| {
                if let Some(page) = pages.get_mut(&page)
                    && page.github < question
                {
                    (page.github, page.shown) = (question, Some(new.items));
                }
            });
            Ok::<_, ClientError>(())
        };
        let (shown, answer) = if !anew {
            match kept.await {
                Ok(true) => (true, Ok(())),
                Ok(false) => (true, new.await),
                Err(error) => (shown, Err(error)),
            }
        } else if shown {
            (true, new.await)
        } else {
            // Together: with nothing kept the computer asks GitHub once for both.
            let (kept, new) = tokio::join!(kept, new);
            (kept.is_ok(), new)
        };
        let read = match answer {
            Ok(()) => (at, PULL_REQUESTS_FRESH_MS),
            // GitHub is out of reach, or the account can't read this one. What is shown stays.
            Err(ClientError::HostError(_)) if shown => (at, PULL_REQUESTS_FRESH_MS),
            Err(ClientError::HostError(_)) => (at, REFUSED_FRESH_MS),
            Err(_) => (0, 0),
        };
        self.today_asked(device_id, |asked| {
            if let Some(page) = asked.pages.get_mut(&page)
                && page.asked == question
            {
                page.read = read;
            }
        });
    }

    /// A page of a repository that is not listed any more has no place to show.
    fn show_pull_requests(
        &self,
        device_id: &str,
        change: impl FnOnce(&mut BTreeMap<PageKey, Page>),
    ) {
        let changed = self.today_asked(device_id, |asked| {
            change(&mut asked.pages);
            let items = asked.pages.values().filter_map(|page| page.shown.as_ref());
            let workspace = &self.inner.workspace;
            workspace.put_today_pull_requests(device_id, items.flatten().cloned().collect())
        });
        if changed {
            // The computer's pages come all at once.
            self.inner.presence_changed();
        }
    }
}
