use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde::Deserialize;
use zeron_proto::plan_usage::window_model;
use zeron_proto::{AgentUsageWindow, ChildRoute, HarnessId, RouteTarget};

use super::{NativePolicy, OutOfQuota, QuotaState, Resolved, RoutingSettings};
use crate::agent_accounts::AgentAccounts;
use crate::resume_schedule::RESET_SLACK_MS;

const STALE_MS: i64 = 15 * 60 * 1000;
const UNKNOWN_RESET_MS: i64 = 60 * 60 * 1000;
/// A reset this close is cheaper to wait out on the same model than a switch to another one.
const SHORT_WAIT_MS: i64 = 30 * 60 * 1000;

fn resets_soon(resets_at: Option<i64>, now: i64) -> bool {
    resets_at.is_some_and(|at| at - now <= SHORT_WAIT_MS)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CachedQuota {
    pub used_fraction: f64,
    pub resets_at: Option<i64>,
    pub fetched_at: i64,
    pub exhausted_models: BTreeMap<String, Option<i64>>,
    /// The provider said it refuses requests, whatever the windows read.
    pub refused: bool,
}

impl CachedQuota {
    pub fn from_windows(harness: HarnessId, windows: &[AgentUsageWindow], fetched_at: i64) -> Self {
        let model = |window: &AgentUsageWindow| window_model(harness, &window.label);
        let exhausted_models = windows
            .iter()
            .filter(|window| window.used_fraction >= 1.0)
            .filter_map(|window| {
                let reset = window.resets_at.map(|at| at.timestamp_millis());
                Some((model(window)?.to_string(), reset))
            })
            .collect();
        let windows: Vec<&AgentUsageWindow> =
            windows.iter().filter(|w| model(w).is_none()).collect();
        let used_fraction = windows
            .iter()
            .map(|window| f64::from(window.used_fraction))
            .fold(0.0, f64::max);
        let exhausted = windows.iter().filter(|window| window.used_fraction >= 1.0);
        let resets_at = exhausted
            .filter_map(|window| window.resets_at.map(|at| at.timestamp_millis()))
            .max()
            .or_else(|| {
                windows
                    .iter()
                    .filter_map(|window| window.resets_at.map(|at| at.timestamp_millis()))
                    .min()
            });
        CachedQuota {
            used_fraction,
            resets_at,
            fetched_at,
            exhausted_models,
            refused: false,
        }
    }

    /// A refusal with no spent window names no reset of its own.
    pub fn refused(mut self, refused: bool) -> Self {
        self.refused = refused;
        if refused && self.used_fraction < 1.0 {
            self.resets_at = None;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memo {
    pub until: i64,
    pub noted_at: i64,
}

/// `memo` is a harness-wide limit; `models` are limits on one model's own window, keyed by family.
pub fn merge(
    cache: Option<CachedQuota>,
    memo: Option<Memo>,
    models: &BTreeMap<String, Memo>,
    now: i64,
) -> QuotaState {
    let cache = cache.filter(|cache| now - cache.fetched_at <= STALE_MS);
    let holds = |memo: &Memo| {
        memo.until > now
            && cache
                .as_ref()
                .is_none_or(|cache| cache.fetched_at <= memo.noted_at)
    };
    let mut exhausted_models: BTreeMap<String, Option<i64>> = cache
        .iter()
        .flat_map(|cache| &cache.exhausted_models)
        .filter(|(_, at)| at.is_none_or(|at| at > now))
        .map(|(family, at)| (family.clone(), *at))
        .collect();
    exhausted_models.extend(
        models
            .iter()
            .filter(|(_, memo)| holds(memo))
            .map(|(family, memo)| (family.clone(), Some(memo.until))),
    );
    if let Some(memo) = memo.filter(|memo| holds(memo)) {
        return QuotaState {
            known: true,
            used_fraction: Some(1.0),
            resets_at: Some(memo.until),
            exhausted: true,
            exhausted_models,
        };
    }
    match cache {
        Some(cache) => {
            let exhausted = (cache.used_fraction >= 1.0 || cache.refused)
                && cache.resets_at.is_none_or(|at| at > now);
            QuotaState {
                known: true,
                used_fraction: Some(cache.used_fraction),
                resets_at: cache.resets_at,
                exhausted,
                exhausted_models,
            }
        }
        None => QuotaState {
            known: !exhausted_models.is_empty(),
            exhausted_models,
            ..QuotaState::default()
        },
    }
}

/// `ZERON_FAKE_QUOTA=<harness>:<fraction>:<secs>` stands in for the accounts cache in Dev proofs.
fn fake(harness: HarnessId, now: i64) -> Option<CachedQuota> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let spec = std::env::var("ZERON_FAKE_QUOTA").ok()?;
    spec.split(',').find_map(|entry| {
        let mut parts = entry.trim().split(':');
        let named: HarnessId = serde_json::from_value(serde_json::json!(parts.next()?)).ok()?;
        let fraction: f64 = parts.next()?.parse().ok()?;
        let secs: i64 = parts.next().unwrap_or("3600").parse().ok()?;
        (named == harness).then_some(CachedQuota {
            used_fraction: fraction,
            resets_at: Some(now + secs * 1000),
            fetched_at: now,
            ..CachedQuota::default()
        })
    })
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Limited {
    harness: HarnessId,
    /// The login that met it; `None` when the run's login is unknown, which then counts for any.
    account: Option<String>,
    model: Option<String>,
}

impl Limited {
    fn counts_for(&self, account: Option<&str>) -> bool {
        self.account.is_none() || account.is_none() || self.account.as_deref() == account
    }
}

#[derive(Default)]
pub struct QuotaBook {
    accounts: OnceLock<AgentAccounts>,
    limited: Mutex<HashMap<Limited, Memo>>,
}

impl QuotaBook {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn set_accounts(&self, accounts: AgentAccounts) {
        let _ = self.accounts.set(accounts);
    }

    pub(crate) fn accounts(&self) -> Option<&AgentAccounts> {
        self.accounts.get()
    }

    fn in_use(&self, harness: HarnessId) -> Option<String> {
        self.accounts.get()?.in_use(harness)
    }

    pub fn note_limit(
        &self,
        harness: HarnessId,
        model: Option<&str>,
        resets_at: Option<i64>,
        now: i64,
    ) {
        self.note_limit_on(harness, self.in_use(harness), model, resets_at, now);
    }

    pub fn note_limit_on(
        &self,
        harness: HarnessId,
        account: Option<String>,
        model: Option<&str>,
        resets_at: Option<i64>,
        now: i64,
    ) {
        let stated = resets_at.filter(|at| *at > now);
        let memo = Memo {
            until: stated.unwrap_or(now + UNKNOWN_RESET_MS),
            // Out of credits, the windows still read half empty: a reading taken right after says nothing.
            noted_at: stated.map_or(now + STALE_MS, |_| now),
        };
        let key = Limited {
            harness,
            account,
            model: model.map(str::to_owned),
        };
        self.limited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, memo);
    }

    /// A completed run on `model` shows the harness and that model's own window have room.
    pub fn clear(&self, harness: HarnessId, model: Option<&str>) {
        self.clear_on(harness, self.in_use(harness).as_deref(), model);
    }

    pub fn clear_on(&self, harness: HarnessId, account: Option<&str>, model: Option<&str>) {
        let family = model.and_then(zeron_proto::routing::model_family);
        self.limited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|of, _| {
                of.harness != harness
                    || !of.counts_for(account)
                    || of.model.as_deref().is_some_and(|s| Some(s) != family)
            });
    }

    /// The quota of the login `harness` runs on now.
    pub fn state(&self, harness: HarnessId, now: i64) -> QuotaState {
        let cache = fake(harness, now).or_else(|| {
            self.accounts
                .get()
                .and_then(|accounts| accounts.cached_quota(harness))
        });
        self.state_on(harness, self.in_use(harness).as_deref(), cache, now)
    }

    fn state_on(
        &self,
        harness: HarnessId,
        account: Option<&str>,
        cache: Option<CachedQuota>,
        now: i64,
    ) -> QuotaState {
        let mut limited = None;
        let mut models = BTreeMap::new();
        for (of, memo) in self
            .limited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(of, _)| of.harness == harness && of.counts_for(account))
        {
            match &of.model {
                None => {
                    limited = limited
                        .filter(|held: &Memo| held.until >= memo.until)
                        .or(Some(*memo));
                }
                Some(model) => {
                    models.insert(model.clone(), *memo);
                }
            }
        }
        merge(cache, limited, &models, now)
    }

    /// Another signed-in login of `harness` to move to: known room first, the most of it, then one with no reading.
    pub(crate) fn next_account(
        &self,
        harness: HarnessId,
        tried: &HashSet<String>,
        now: i64,
    ) -> Option<String> {
        self.accounts
            .get()?
            .others(harness)
            .into_iter()
            .filter(|other| !tried.contains(&other.id))
            .map(|other| {
                let state = self.state_on(harness, Some(&other.id), other.quota, now);
                (other.id, state)
            })
            .filter(|(_, state)| !state.exhausted)
            .min_by(|(_, a), (_, b)| {
                let used = |state: &QuotaState| state.used_fraction.unwrap_or(2.0);
                used(a).total_cmp(&used(b))
            })
            .map(|(id, _)| id)
    }

    /// What a route meets: a run on a spent login moves to another one that has quota, so the harness still does.
    pub fn route_state(&self, harness: HarnessId, moves: bool, now: i64) -> QuotaState {
        let state = self.state(harness, now);
        if moves && state.exhausted && self.next_account(harness, &HashSet::new(), now).is_some() {
            return QuotaState::default();
        }
        state
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuotaChoice {
    Native,
    Fallback,
    Wait,
}

pub struct Gate<'a> {
    pub settings: &'a RoutingSettings,
    pub owner: Option<RouteTarget>,
    pub step: bool,
    pub offered: &'a [HarnessId],
    pub choice: Option<QuotaChoice>,
    pub quota: &'a dyn Fn(HarnessId) -> QuotaState,
    pub now: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Gated {
    Run(Resolved),
    UseNative { route: ChildRoute, message: String },
    Exhausted(String),
}

pub fn clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|| "its reset".to_string())
}

pub fn gate(resolved: Resolved, gate: &Gate) -> Gated {
    let Some(route) = resolved.route.clone() else {
        return Gated::Run(resolved);
    };
    let (Some(harness), Some(_)) = (resolved.harness, route.table.as_ref()) else {
        return Gated::Run(resolved);
    };
    if route.source != ChildRoute::ROUTED {
        return Gated::Run(resolved);
    }
    let all = (gate.quota)(harness);
    let quota = all.for_model(resolved.model.as_deref());
    if !quota.exhausted {
        return Gated::Run(resolved);
    }
    let role = route.role.clone().unwrap_or_default();
    let resets_at = quota.resets_at;
    let until = resets_at.map_or_else(|| "its reset".to_string(), clock);
    let name = match resolved.model.as_deref().filter(|_| !all.exhausted) {
        Some(model) => format!("{model} on {}", harness.display_name()),
        None => harness.display_name().to_string(),
    };
    let out = format!("{name} out of quota");
    let fell_back = |reason: String| ChildRoute {
        source: ChildRoute::FELL_BACK.to_string(),
        reason: Some(reason),
        quota: true,
        resets_at,
        ..route.clone()
    };
    let parent = gate.owner.as_ref();
    let on_parent = || {
        Gated::Run(Resolved {
            harness: parent.map(|config| config.harness),
            model: parent.and_then(|config| config.model.clone()),
            reasoning: parent.and_then(|config| config.reasoning),
            route: Some(fell_back(out.clone())),
        })
    };
    let wait = || {
        Gated::Run(Resolved {
            route: Some(ChildRoute {
                wait_until: Some(resets_at.unwrap_or(gate.now + UNKNOWN_RESET_MS) + RESET_SLACK_MS),
                resets_at,
                reason: Some(out.clone()),
                ..route.clone()
            }),
            ..resolved.clone()
        })
    };
    let next_in_list = || {
        gate.settings
            .fallback
            .iter()
            .find(|target| {
                gate.offered.contains(&target.harness)
                    && !(gate.quota)(target.harness)
                        .for_model(target.model.as_deref())
                        .exhausted
            })
            .map_or_else(wait, |target: &RouteTarget| {
                Gated::Run(Resolved {
                    harness: Some(target.harness),
                    model: target.model.clone(),
                    reasoning: target.reasoning,
                    route: Some(fell_back(out.clone())),
                })
            })
    };
    let policy = match gate.choice {
        Some(QuotaChoice::Native) => OutOfQuota::Native,
        Some(QuotaChoice::Fallback) => OutOfQuota::NextInList,
        Some(QuotaChoice::Wait) => OutOfQuota::Wait,
        None if gate.settings.out_of_quota == OutOfQuota::Native
            && resets_soon(resets_at, gate.now) =>
        {
            OutOfQuota::Wait
        }
        None => gate.settings.out_of_quota,
    };
    match policy {
        OutOfQuota::Native => {
            let parent_harness = parent.map(|config| config.harness);
            if parent.is_some_and(|config| {
                (gate.quota)(config.harness)
                    .for_model(config.model.as_deref())
                    .exhausted
            }) {
                return next_in_list();
            }
            if !gate.step
                && parent_harness == Some(HarnessId::ClaudeCode)
                && gate.settings.native != NativePolicy::Off
            {
                return Gated::UseNative {
                    route: fell_back(out.clone()),
                    message: format!(
                        "No child was created: {name} is out of quota until {until}, and Settings > Routing falls back to your native sub-agent. Run this task with your own sub-agent tool (Agent) on this chat's model now; after {until}, {role} routes to {name} again.",
                    ),
                };
            }
            on_parent()
        }
        OutOfQuota::NextInList => next_in_list(),
        OutOfQuota::Wait => wait(),
        OutOfQuota::Ask => Gated::Exhausted(format!(
            "quota_exhausted: {name} is out of quota until {until}, so the {role} route cannot start. Ask the person with ask_user whether to run it as your native sub-agent, on the next harness in the fallback list, or wait for the reset, then call again with quotaChoice native, fallback or wait.",
        )),
    }
}

pub fn offer(
    settings: &RoutingSettings,
    child: HarnessId,
    owner: Option<RouteTarget>,
    offered: &[HarnessId],
    quota: &dyn Fn(HarnessId) -> QuotaState,
    resets_at: Option<i64>,
    now: i64,
) -> zeron_proto::LimitOffer {
    let usable = |target: &RouteTarget| {
        target.harness != child
            && offered.contains(&target.harness)
            && !quota(target.harness)
                .for_model(target.model.as_deref())
                .exhausted
    };
    let listed = || {
        settings
            .fallback
            .iter()
            .find(|target| usable(target))
            .cloned()
    };
    let to = match settings.out_of_quota {
        OutOfQuota::NextInList => listed(),
        _ => owner.filter(|owner| usable(owner)).or_else(listed),
    };
    let preselect = match (&to, settings.out_of_quota) {
        (None, _) | (_, OutOfQuota::Wait) => zeron_proto::OfferChoice::Wait,
        (_, OutOfQuota::Native) if resets_soon(resets_at, now) => zeron_proto::OfferChoice::Wait,
        _ => zeron_proto::OfferChoice::Switch,
    };
    let act_at = match settings.out_of_quota {
        OutOfQuota::Ask => None,
        _ => settings.mid_run.delay_ms().map(|delay| now + delay),
    };
    zeron_proto::LimitOffer {
        to,
        preselect,
        act_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::tests::owner;
    use crate::routing::{Request, Role, RoleRoute, resolve};
    use zeron_proto::ChatConfig;

    const NOW: i64 = 1_000_000_000;

    fn codex() -> RouteTarget {
        RouteTarget {
            harness: HarnessId::Codex,
            model: Some("gpt-6-luna".into()),
            reasoning: None,
        }
    }

    fn claude(model: &str) -> RouteTarget {
        RouteTarget {
            harness: HarnessId::ClaudeCode,
            model: Some(model.into()),
            reasoning: None,
        }
    }

    fn settings(policy: OutOfQuota) -> RoutingSettings {
        let mut settings = RoutingSettings {
            out_of_quota: policy,
            ..RoutingSettings::default()
        };
        settings
            .roles
            .insert(Role::Worker, RoleRoute::Target(codex()));
        settings
    }

    fn parent(harness: HarnessId) -> ChatConfig {
        ChatConfig {
            harness,
            model: Some(match harness {
                HarnessId::ClaudeCode => "claude-opus-5-5".into(),
                _ => "gpt-5.6-sol".into(),
            }),
            ..owner()
        }
    }

    const OFFERED: [HarnessId; 3] = [HarnessId::ClaudeCode, HarnessId::Codex, HarnessId::Grok];

    fn run(
        settings: &RoutingSettings,
        owner: &ChatConfig,
        exhausted: &[HarnessId],
        step: bool,
        choice: Option<QuotaChoice>,
    ) -> Gated {
        let request = Request {
            role: Some(Role::Worker),
            ..Request::default()
        };
        let resolved = resolve(
            &request,
            Some(&crate::routing::target_of(owner)),
            settings,
            &OFFERED,
        );
        let quota = |harness| QuotaState {
            known: true,
            used_fraction: Some(if exhausted.contains(&harness) {
                1.0
            } else {
                0.3
            }),
            resets_at: Some(NOW + 3_600_000),
            exhausted: exhausted.contains(&harness),
            ..QuotaState::default()
        };
        gate(
            resolved,
            &Gate {
                settings,
                owner: Some(crate::routing::target_of(owner)),
                step,
                offered: &OFFERED,
                choice,
                quota: &quota,
                now: NOW,
            },
        )
    }

    fn ran(gated: Gated) -> Resolved {
        match gated {
            Gated::Run(resolved) => resolved,
            other => panic!("expected a child, got {other:?}"),
        }
    }

    #[test]
    fn a_route_with_quota_runs_as_routed() {
        let resolved = ran(run(
            &settings(OutOfQuota::Native),
            &parent(HarnessId::ClaudeCode),
            &[],
            false,
            None,
        ));
        assert_eq!(resolved.harness, Some(HarnessId::Codex));
        assert_eq!(resolved.route.unwrap().source, "routed");
    }

    #[test]
    fn native_policy_hands_a_claude_parent_its_own_sub_agent() {
        let claude_parent = parent(HarnessId::ClaudeCode);
        match run(
            &settings(OutOfQuota::Native),
            &claude_parent,
            &[HarnessId::Codex],
            false,
            None,
        ) {
            Gated::UseNative { route, message } => {
                assert_eq!(route.source, "fell_back");
                assert_eq!(route.resets_at, Some(NOW + 3_600_000));
                assert!(message.contains("native sub-agent"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        let step = ran(run(
            &settings(OutOfQuota::Native),
            &claude_parent,
            &[HarnessId::Codex],
            true,
            None,
        ));
        assert_eq!(step.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(step.route.unwrap().source, "fell_back");

        let mut off = settings(OutOfQuota::Native);
        off.native = NativePolicy::Off;
        let child = ran(run(&off, &claude_parent, &[HarnessId::Codex], false, None));
        assert_eq!(child.harness, Some(HarnessId::ClaudeCode));
        assert_eq!(child.route.unwrap().source, "fell_back");

        let other = ran(run(
            &settings(OutOfQuota::Native),
            &parent(HarnessId::Grok),
            &[HarnessId::Codex],
            false,
            None,
        ));
        assert_eq!(other.harness, Some(HarnessId::Grok));
    }

    #[test]
    fn a_parent_on_the_exhausted_harness_takes_the_fallback_list() {
        let mut settings = settings(OutOfQuota::Native);
        settings.fallback = vec![codex(), claude("claude-sonnet-5-5")];
        let child = ran(run(
            &settings,
            &parent(HarnessId::Codex),
            &[HarnessId::Codex],
            false,
            None,
        ));
        assert_eq!(child.model.as_deref(), Some("claude-sonnet-5-5"));
        let route = child.route.unwrap();
        assert_eq!(route.source, "fell_back");
        assert_eq!(route.reason.as_deref(), Some("Codex out of quota"));
    }

    #[test]
    fn next_in_list_skips_exhausted_entries_and_waits_when_none_has_quota() {
        let mut settings = settings(OutOfQuota::NextInList);
        settings.fallback = vec![
            claude("claude-opus-5-5"),
            RouteTarget {
                harness: HarnessId::Grok,
                model: Some("grok-4.7".into()),
                reasoning: None,
            },
        ];
        let owner = parent(HarnessId::ClaudeCode);
        let child = ran(run(
            &settings,
            &owner,
            &[HarnessId::Codex, HarnessId::ClaudeCode],
            false,
            None,
        ));
        assert_eq!(child.harness, Some(HarnessId::Grok));
        let waiting = ran(run(
            &settings,
            &owner,
            &[HarnessId::Codex, HarnessId::ClaudeCode, HarnessId::Grok],
            false,
            None,
        ));
        assert_eq!(waiting.harness, Some(HarnessId::Codex));
        assert_eq!(
            waiting.route.unwrap().wait_until,
            Some(NOW + 3_600_000 + RESET_SLACK_MS)
        );
    }

    #[test]
    fn ask_refuses_until_a_quota_choice_is_given() {
        let settings = settings(OutOfQuota::Ask);
        let owner = parent(HarnessId::ClaudeCode);
        match run(&settings, &owner, &[HarnessId::Codex], false, None) {
            Gated::Exhausted(message) => assert!(message.starts_with("quota_exhausted:")),
            other => panic!("{other:?}"),
        }
        let waited = ran(run(
            &settings,
            &owner,
            &[HarnessId::Codex],
            false,
            Some(QuotaChoice::Wait),
        ));
        assert!(waited.route.unwrap().wait_until.is_some());
        assert!(matches!(
            run(
                &settings,
                &owner,
                &[HarnessId::Codex],
                false,
                Some(QuotaChoice::Native)
            ),
            Gated::UseNative { .. }
        ));
    }

    #[test]
    fn stale_cache_routes_normally_and_a_limit_memo_wins() {
        let full = CachedQuota {
            used_fraction: 1.0,
            resets_at: Some(NOW + 60_000),
            fetched_at: NOW - STALE_MS - 1,
            ..CachedQuota::default()
        };
        let none = BTreeMap::new();
        assert!(!merge(Some(full.clone()), None, &none, NOW).known);
        let fresh = CachedQuota {
            fetched_at: NOW - 1_000,
            ..full
        };
        assert!(merge(Some(fresh.clone()), None, &none, NOW).exhausted);
        let noted = |until, noted_at| Some(Memo { until, noted_at });
        let memo = merge(None, noted(NOW + 5_000, NOW - 2_000), &none, NOW);
        assert!(memo.exhausted && memo.resets_at == Some(NOW + 5_000));
        assert!(!merge(None, noted(NOW - 1, NOW - 2_000), &none, NOW).known);
        let probed_after = CachedQuota {
            used_fraction: 0.1,
            ..fresh
        };
        assert!(
            !merge(
                Some(probed_after.clone()),
                noted(NOW + 5_000, NOW - 2_000),
                &none,
                NOW
            )
            .exhausted,
            "a usage probe fetched after the limit wins"
        );
        assert!(merge(Some(probed_after), noted(NOW + 5_000, NOW), &none, NOW).exhausted);
    }

    #[test]
    fn a_spent_model_window_blocks_only_that_model() {
        let reset = NOW + 7_200_000;
        let window = |label: &str, used_fraction| AgentUsageWindow {
            label: label.into(),
            used_fraction,
            resets_at: chrono::DateTime::from_timestamp_millis(reset),
        };
        let windows = [
            window("Session", 0.2),
            window("Week", 0.4),
            window("Fable", 1.0),
            window("Opus", 0.3),
        ];
        let probed = merge(
            Some(CachedQuota::from_windows(
                HarnessId::ClaudeCode,
                &windows,
                NOW,
            )),
            None,
            &BTreeMap::new(),
            NOW,
        );
        let book = QuotaBook::new();
        book.note_limit(HarnessId::ClaudeCode, Some("fable"), Some(reset), NOW);
        let noted = book.state(HarnessId::ClaudeCode, NOW);
        for state in [probed, noted] {
            assert!(!state.exhausted, "{state:?}");
            assert!(state.used_fraction.unwrap_or(0.0) < 1.0, "{state:?}");
            let fable = state.for_model(Some("claude-fable-5-2"));
            assert!(
                fable.exhausted && fable.resets_at == Some(reset),
                "{fable:?}"
            );
            assert!(!state.for_model(Some("claude-opus-5-5")).exhausted);
            let owner = crate::routing::target_of(&parent(HarnessId::ClaudeCode));
            for (model, refused) in [("claude-fable-5-2", true), ("claude-opus-5-5", false)] {
                let mut settings = settings(OutOfQuota::Ask);
                settings
                    .roles
                    .insert(Role::Worker, RoleRoute::Target(claude(model)));
                let request = Request {
                    role: Some(Role::Worker),
                    ..Request::default()
                };
                let resolved = resolve(&request, Some(&owner), &settings, &OFFERED);
                let quota = |_| state.clone();
                let gated = gate(
                    resolved,
                    &Gate {
                        settings: &settings,
                        owner: Some(owner.clone()),
                        step: false,
                        offered: &OFFERED,
                        choice: None,
                        quota: &quota,
                        now: NOW,
                    },
                );
                match gated {
                    Gated::Exhausted(message) if refused => {
                        assert!(message.contains(model), "{message}")
                    }
                    Gated::Run(ran) if !refused => assert_eq!(ran.model.as_deref(), Some(model)),
                    other => panic!("{model}: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn the_quota_book_reads_memory_only() {
        let book = QuotaBook::new();
        let dir = tempfile::tempdir().unwrap();
        book.set_accounts(AgentAccounts::new(
            crate::agent_accounts::AgentAccountsConfig::detect(dir.path()),
        ));
        assert!(!book.state(HarnessId::Codex, NOW).known);
        book.note_limit(HarnessId::Grok, None, None, NOW);
        let grok = book.state(HarnessId::Grok, NOW);
        assert!(grok.exhausted);
        assert_eq!(grok.resets_at, Some(NOW + UNKNOWN_RESET_MS));
        book.clear(HarnessId::Grok, None);
        assert!(!book.state(HarnessId::Grok, NOW).known);
    }

    #[test]
    fn a_mid_run_offer_switches_to_the_owner_or_the_list_and_counts_down() {
        use zeron_proto::OfferChoice;
        let quota = |harness| QuotaState {
            exhausted: harness == HarnessId::Codex,
            ..QuotaState::default()
        };
        let mut settings = settings(OutOfQuota::Native);
        let owner = Some(claude("claude-opus-5-5"));
        let native = offer(
            &settings,
            HarnessId::Codex,
            owner.clone(),
            &OFFERED,
            &quota,
            Some(NOW + 3_600_000),
            NOW,
        );
        assert_eq!(native.to, owner);
        assert_eq!(native.preselect, OfferChoice::Switch);
        assert_eq!(native.act_at, Some(NOW + 30_000));
        let soon = offer(
            &settings,
            HarnessId::Codex,
            owner.clone(),
            &OFFERED,
            &quota,
            Some(NOW + 8 * 60_000),
            NOW,
        );
        assert_eq!(
            (soon.to, soon.preselect),
            (owner.clone(), OfferChoice::Wait),
            "a reset minutes away waits on the same model"
        );

        settings.out_of_quota = OutOfQuota::NextInList;
        settings.fallback = vec![codex(), claude("claude-sonnet-5-5")];
        settings.mid_run = crate::routing::MidRun::Ask;
        let listed = offer(
            &settings,
            HarnessId::Codex,
            owner.clone(),
            &OFFERED,
            &quota,
            None,
            NOW,
        );
        assert_eq!(listed.to, Some(claude("claude-sonnet-5-5")));
        assert_eq!(listed.act_at, None);

        settings.fallback = vec![codex()];
        let none = offer(
            &settings,
            HarnessId::Codex,
            owner,
            &OFFERED,
            &quota,
            None,
            NOW,
        );
        assert_eq!((none.to, none.preselect), (None, OfferChoice::Wait));
    }
}
