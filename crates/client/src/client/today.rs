//! What the phone asks its computers for Today's card: the runs, the accounts and the pull requests.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::json;
use zeron_proto::{ChangeRequestFilter, ChangeRequestListItem, TodayRunsRequest, capabilities};
use zeron_rpc::methods;

use super::{Client, fresh};
use crate::error::{ClientError, Result};
use crate::{lock, now_ms};

const RUNS_FRESH_MS: i64 = 30_000;
const PULL_REQUESTS_FRESH_MS: i64 = 3 * 60_000;
/// How old a page a computer kept may be: it gives that one for a month.
const KEPT_PAGE_MS: i64 = 10 * 60_000;
/// Pull requests asked for longer ago than this never come.
const PULL_REQUESTS_LOST_MS: i64 = 60_000;
/// How long the list waits for the answer to a question that is out before it asks itself.
const WAITS_FOR_ANOTHER: Duration = Duration::from_secs(8);
/// For each the computer starts GitHub's own program.
const REPOSITORIES_AT_ONCE: usize = 4;

/// What a computer was asked, and which of its answers are shown. The list asks each time it comes on screen.
#[derive(Default)]
pub(super) struct Asked {
    /// Held while a question is out.
    turn: Arc<tokio::sync::Mutex<()>>,
    /// Questions so far. An answer never covers a later question's; the clock can't tell which that is, it may be set.
    count: u64,
    day_start: i64,
    runs: Stamp,
    accounts: Stamp,
    /// The last time every repository was read.
    pull_requests: Stamp,
    /// The question whose pull requests are on their way.
    awaited: Stamp,
    /// What is shown of each repository, and since which question.
    repositories: BTreeMap<String, (u64, Vec<ChangeRequestListItem>)>,
}

#[derive(Default, Clone, Copy)]
struct Stamp {
    question: u64,
    at: i64,
}

impl Stamp {
    fn moves_to(&mut self, question: &Question) -> bool {
        let later = question.number > self.question;
        if later {
            (self.question, self.at) = (question.number, question.at);
        }
        later
    }
}

struct Question<'a> {
    device_id: &'a str,
    number: u64,
    at: i64,
    day_start: i64,
    /// Nothing kept will do: every folder is asked for its repository again, and GitHub for its pull requests.
    anew: bool,
    pull_requests: bool,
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
        let asks = hosts
            .iter()
            .map(|(device_id, pages)| self.ask_host_for_today(device_id, *pages, anew));
        let loaded = futures::future::join_all(asks).await;
        // A host that needed no asking has not failed.
        if loaded.iter().all(|loaded| *loaded == Some(false)) {
            self.inner.workspace.set_today_refresh(false);
            self.inner.recompute_workspace();
        }
    }

    /// Whether the host gave its share; `None` when that is there already.
    async fn ask_host_for_today(&self, device_id: &str, pages: bool, anew: bool) -> Option<bool> {
        let (turn, before) = self.today_asked(device_id, |asked| (asked.turn.clone(), asked.count));
        // A person who pulls waits for nobody.
        let turn = match anew {
            true => turn.try_lock_owned().ok(),
            false => tokio::time::timeout(WAITS_FOR_ANOTHER, turn.lock_owned())
                .await
                .ok(),
        };
        // A project that came or went is not in the pull requests shown.
        let same_projects = self.known_repositories(device_id).is_some();
        let question = self.today_asked(device_id, |asked| {
            let day = zeron_proto::today::work_day_start(chrono::Local::now()).timestamp_millis();
            if asked.day_start != day {
                asked.day_start = day;
                asked.runs.at = 0;
            }
            let now = now_ms();
            if !anew && (asked.count > before || fresh(asked.runs.at, now - RUNS_FRESH_MS)) {
                return None;
            }
            let shown =
                same_projects && fresh(asked.pull_requests.at, now - PULL_REQUESTS_FRESH_MS);
            let awaited = fresh(asked.awaited.at, now - PULL_REQUESTS_LOST_MS);
            asked.count += 1;
            let question = Question {
                device_id,
                number: asked.count,
                at: now,
                day_start: day,
                anew,
                pull_requests: pages && (anew || !shown && !awaited),
            };
            if question.pull_requests {
                asked.awaited.moves_to(&question);
            }
            Some(question)
        })?;

        let request = TodayRunsRequest {
            since_ms: question.day_start,
            chat_ids: None,
        };
        let (runs, accounts) = tokio::join!(
            self.answer(device_id, methods::GET_TODAY_RUNS, json!(request)),
            self.answer(device_id, methods::LIST_AGENT_ACCOUNTS, json!({})),
        );
        let (loaded, silent) = (runs.is_some(), runs.is_none() && accounts.is_none());
        let overtaken = self.today_asked(device_id, |asked| {
            let runs = runs.filter(|_| {
                asked.day_start == question.day_start && asked.runs.moves_to(&question)
            });
            let accounts = accounts.filter(|_| asked.accounts.moves_to(&question));
            let workspace = &self.inner.workspace;
            if runs.is_some() {
                workspace.set_today_refresh(true);
            }
            workspace.put_today(device_id, runs, accounts);
            asked.runs.question > question.number
        });
        // The pull requests take seconds more.
        drop(turn);
        if !silent {
            self.inner.recompute_workspace();
        }
        if question.pull_requests {
            if !silent {
                self.ask_for_pull_requests(&question).await;
            }
            self.today_asked(device_id, |asked| {
                if asked.awaited.question == question.number {
                    asked.awaited.at = 0;
                }
            });
        }
        (loaded || !overtaken).then_some(loaded)
    }

    fn today_asked<T>(&self, device_id: &str, with: impl FnOnce(&mut Asked) -> T) -> T {
        let mut hosts = lock(&self.inner.today_asked);
        with(hosts.entry(device_id.to_owned()).or_default())
    }

    async fn answer<T: DeserializeOwned>(
        &self,
        device_id: &str,
        method: &'static str,
        params: serde_json::Value,
    ) -> Option<T> {
        self.host_call(device_id, method, params).await.ok()
    }

    async fn ask_for_pull_requests(&self, question: &Question<'_>) {
        let device_id = question.device_id;
        let known = self.known_repositories(device_id);
        let repositories = match known.filter(|_| !question.anew) {
            Some(known) => known,
            None => match self.pull_request_repositories(device_id).await {
                Ok(found) => found,
                Err(_) => return,
            },
        };
        let repositories: Vec<String> = repositories.into_iter().map(|(name, _)| name).collect();
        self.show_pull_requests(device_id, |shown| {
            shown.retain(|name, _| repositories.contains(name));
        });
        let mut answers = futures::stream::iter(repositories)
            .map(|repository| self.ask_for_repository(question, repository))
            .buffer_unordered(REPOSITORIES_AT_ONCE);
        let (mut answered, mut refused, mut lost) = (false, false, false);
        while let Some(answer) = answers.next().await {
            match answer {
                Ok(()) => answered = true,
                // One repository the account can't read does not hide the others.
                Err(ClientError::HostError(_)) => refused = true,
                Err(_) => lost = true,
            }
        }
        if !lost && (answered || !refused) {
            self.today_asked(device_id, |asked| asked.pull_requests.moves_to(question));
        }
    }

    /// The page the computer kept shows while GitHub is asked for one that is not old.
    async fn ask_for_repository(&self, question: &Question<'_>, repository: String) -> Result<()> {
        let device_id = question.device_id;
        let show = |items| {
            self.show_pull_requests(device_id, |shown| {
                let shown = shown.entry(repository.clone()).or_default();
                if shown.0 <= question.number {
                    *shown = (question.number, items);
                }
            });
        };
        if !question.anew {
            let (items, young) = self.first_pages(device_id, &repository, false).await?;
            show(items);
            if young {
                return Ok(());
            }
        }
        match self.first_pages(device_id, &repository, true).await {
            Ok((items, _)) => show(items),
            // GitHub is out of reach, or the account can't read this one. What is shown stays.
            Err(ClientError::HostError(_)) => {
                if !self.today_asked(device_id, |asked| {
                    asked.repositories.contains_key(&repository)
                }) {
                    show(self.first_pages(device_id, &repository, false).await?.0);
                }
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// The pull requests a repository has for the person, and whether they are not old.
    async fn first_pages(
        &self,
        device_id: &str,
        repository: &str,
        refresh: bool,
    ) -> Result<(Vec<ChangeRequestListItem>, bool)> {
        let (mut items, mut young) = (Vec::new(), true);
        for filter in [
            ChangeRequestFilter::Authored,
            ChangeRequestFilter::Reviewing,
        ] {
            let page = self
                .pull_request_page(device_id, repository, filter, None, refresh)
                .await?;
            // The computer's clock may be ahead of this one's.
            young &= page
                .fetched_at
                .is_none_or(|at| (now_ms() - at.timestamp_millis()).abs() < KEPT_PAGE_MS);
            items.extend(page.items);
        }
        Ok((items, young))
    }

    fn show_pull_requests(
        &self,
        device_id: &str,
        change: impl FnOnce(&mut BTreeMap<String, (u64, Vec<ChangeRequestListItem>)>),
    ) {
        let changed = self.today_asked(device_id, |asked| {
            change(&mut asked.repositories);
            let items = asked.repositories.values().flat_map(|(_, items)| items);
            let workspace = &self.inner.workspace;
            workspace.put_today_pull_requests(device_id, items.cloned().collect())
        });
        if changed {
            self.inner.recompute_workspace();
        }
    }
}
