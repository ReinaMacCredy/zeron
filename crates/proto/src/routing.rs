//! Settings > Routing: which harness and model each delegated role runs on,
//! and what happens when the routed harness is out of quota. Owned by the
//! engine; the desktop and the phone edit it over `Get/SetRoutingSettings`.
use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::{HarnessId, RouteTarget};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Worker,
    Validator,
    Research,
    Design,
    General,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Worker,
        Role::Validator,
        Role::Research,
        Role::Design,
        Role::General,
    ];

    pub fn parse(name: &str) -> Option<Role> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "worker" | "implementation" => Role::Worker,
            "validator" | "review" | "test" => Role::Validator,
            "research" => Role::Research,
            "design" => Role::Design,
            "general" => Role::General,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Role::Worker => "worker",
            Role::Validator => "validator",
            Role::Research => "research",
            Role::Design => "design",
            Role::General => "general",
        }
    }

    pub fn names() -> String {
        Role::ALL.map(Role::name).join(", ")
    }

    pub fn summary(self) -> &'static str {
        match self {
            Role::Worker => "Write and change code, incl. tests",
            Role::Validator => "Review a diff or finished step, run tests and QA",
            Role::Research => "Read code, docs and the web, report back",
            Role::Design => "Shape an approach or a UI before code",
            Role::General => "Anything else",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RoleRoute {
    #[default]
    Off,
    SameAsParent,
    Target(RouteTarget),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutOfQuota {
    #[default]
    Native,
    NextInList,
    Wait,
    Ask,
}

impl OutOfQuota {
    pub const ALL: [OutOfQuota; 4] = [
        OutOfQuota::Native,
        OutOfQuota::NextInList,
        OutOfQuota::Wait,
        OutOfQuota::Ask,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OutOfQuota::Native => "Native sub-agent",
            OutOfQuota::NextInList => "Next in fallback list",
            OutOfQuota::Wait => "Wait for reset",
            OutOfQuota::Ask => "Ask me",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            OutOfQuota::Native => {
                "Run the work as the chat's own sub-agent, on the chat's model. If native \
                 sub-agents are Off, open a Zeron child on the chat's model instead. Mid-run: \
                 switch the child to the chat's model. A limit that resets within 30 minutes \
                 waits for the reset instead."
            }
            OutOfQuota::NextInList => "Try the next harness below that still has quota.",
            OutOfQuota::Wait => "Start or resume when the window resets, like auto-resume today.",
            OutOfQuota::Ask => "Stop and ask in the chat, with the options above.",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MidRun {
    Ask,
    After10s,
    #[default]
    After30s,
}

impl MidRun {
    pub const ALL: [(MidRun, &'static str); 3] = [
        (MidRun::Ask, "Ask"),
        (MidRun::After10s, "10 s"),
        (MidRun::After30s, "30 s"),
    ];

    pub fn delay_ms(self) -> Option<i64> {
        match self {
            MidRun::Ask => None,
            MidRun::After10s => Some(10_000),
            MidRun::After30s => Some(30_000),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NativePolicy {
    #[default]
    SameModelOnly,
    Always,
    Off,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RoutingSettings {
    pub roles: BTreeMap<Role, RoleRoute>,
    pub out_of_quota: OutOfQuota,
    pub fallback: Vec<RouteTarget>,
    pub mid_run: MidRun,
    pub native: NativePolicy,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_notes: BTreeMap<String, String>,
}

pub const DEFAULT_MODEL_NOTES: [(&str, &str); 9] = [
    (
        "claude-haiku-5-5",
        "Cheapest. Search, logs, summaries, classification.",
    ),
    (
        "claude-sonnet-5-5",
        "Low cost. Well-scoped coding from a spec, bug fixes, repeated review and investigation. Start at medium.",
    ),
    (
        "claude-opus-5-5",
        "Mid cost. Everyday engineering, multi-part features, UI work, computer use and screenshots. Start at medium.",
    ),
    (
        "claude-fable-5-2",
        "High cost. Major refactors, architecture, leading many agents, deep research. Start at medium.",
    ),
    (
        "gpt-6-luna",
        "Cheapest. Narrow, high-volume work with a checkable result: search, logs, summaries.",
    ),
    (
        "gpt-6.1-sol",
        "Low cost. Complex coding and long agent runs; the default GPT coding model. Start at medium.",
    ),
    (
        "gpt-6.1-terra",
        "Low cost. Code review, screenshots and visual checks, precise computer use, writing. Start at medium.",
    ),
    (
        "gpt-6-astra",
        "Highest cost. Only when Sol at high is not enough.",
    ),
    (
        "swe-2-1",
        "Cheapest Devin model. Narrow work with a checkable result: search, summaries, reading web pages.",
    ),
];

pub fn default_model_note(model: &str) -> Option<&'static str> {
    DEFAULT_MODEL_NOTES
        .iter()
        .find(|(id, _)| *id == model)
        .map(|(_, note)| *note)
}

impl RoutingSettings {
    pub fn model_note<'a>(&'a self, model: &str) -> Option<&'a str> {
        self.model_notes
            .get(model)
            .map(String::as_str)
            .or_else(|| default_model_note(model))
            .filter(|note| !note.trim().is_empty())
    }

    pub fn route(&self, role: Role) -> &RoleRoute {
        static OFF: RoleRoute = RoleRoute::Off;
        self.roles.get(&role).unwrap_or(&OFF)
    }

    pub fn targets(&self) -> impl Iterator<Item = &RouteTarget> {
        self.roles
            .values()
            .filter_map(|route| match route {
                RoleRoute::Target(target) => Some(target),
                _ => None,
            })
            .chain(&self.fallback)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuotaState {
    pub known: bool,
    pub used_fraction: Option<f64>,
    pub resets_at: Option<i64>,
    pub exhausted: bool,
    /// Model groups whose own window is spent while the harness still has room, each with its reset.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub exhausted_models: BTreeMap<String, Option<i64>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<QuotaLimit>,
}

/// One usage window. `models` is the group it binds, such as `fable` or `claude & gpt`; `None` binds every model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuotaLimit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<String>,
    pub window: String,
    pub used_fraction: f64,
    pub resets_at: Option<i64>,
}

impl QuotaLimit {
    pub fn spent(&self) -> bool {
        self.used_fraction >= 1.0
    }

    fn covers(&self, model: &str) -> bool {
        self.models
            .as_deref()
            .is_none_or(|group| group_covers(group, model))
    }

    /// What these windows leave together: the fullest one, or the last reset among the spent ones.
    pub fn binding<'a>(
        limits: impl Iterator<Item = &'a QuotaLimit> + Clone,
    ) -> Option<(f64, Option<i64>)> {
        let fullest = limits
            .clone()
            .max_by(|a, b| a.used_fraction.total_cmp(&b.used_fraction))?;
        let resets_at = match fullest.spent() {
            true => limits
                .filter(|limit| limit.spent())
                .filter_map(|limit| limit.resets_at)
                .max(),
            false => fullest.resets_at,
        };
        Some((fullest.used_fraction, resets_at))
    }
}

fn group_covers(group: &str, model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    group.split(" & ").any(|name| model.contains(name))
}

impl QuotaState {
    /// What a child on `model` meets: the windows every model draws on and its own group's.
    pub fn for_model(&self, model: Option<&str>) -> QuotaState {
        let Some(model) = model else {
            return self.clone();
        };
        let limits: Vec<QuotaLimit> = self
            .limits
            .iter()
            .filter(|limit| limit.covers(model))
            .cloned()
            .collect();
        let mut state = QuotaState {
            limits,
            ..self.clone()
        };
        state
            .exhausted_models
            .retain(|group, _| group_covers(group, model));
        if let Some(resets_at) = state.exhausted_models.values().max() {
            state.known = true;
            state.used_fraction = Some(1.0);
            state.resets_at = match self.exhausted {
                true => self.resets_at.max(*resets_at),
                false => *resets_at,
            };
            state.exhausted = true;
        } else if !self.exhausted
            && let Some((used, resets_at)) = QuotaLimit::binding(state.limits.iter())
        {
            state.used_fraction = Some(used);
            state.resets_at = resets_at;
        }
        state
    }

    /// The quota as an agent reads it, one line per model group: `week 80%, resets in 1d12h`.
    pub fn summary(&self, now: i64) -> BTreeMap<String, String> {
        const ALL: &str = "all models";
        let line = |what: String, resets_at: Option<i64>| match resets_at.filter(|at| *at > now) {
            Some(at) => {
                let left = crate::stats_view::duration((at - now).max(60_000) as u64);
                format!("{what}, resets in {left}")
            }
            None => what,
        };
        let used = |fraction: f64| match fraction >= 1.0 {
            true => "spent".to_string(),
            // Never 100% while a request still goes through.
            false => format!("{}%", (fraction * 100.0).round().min(99.0)),
        };
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for limit in &self.limits {
            let group = limit.models.as_deref().unwrap_or(ALL).to_string();
            let text = format!("{} {}", limit.window, used(limit.used_fraction));
            groups
                .entry(group)
                .or_default()
                .push(line(text, limit.resets_at));
        }
        let shown = |group: Option<&str>| {
            self.limits
                .iter()
                .any(|limit| limit.spent() && limit.models.as_deref() == group)
        };
        // A limit met mid-run, before a usage reading shows it.
        for (group, resets_at) in &self.exhausted_models {
            if !shown(Some(group)) {
                groups
                    .entry(group.clone())
                    .or_default()
                    .insert(0, line("spent".into(), *resets_at));
            }
        }
        let every_group_spent = !self.limits.is_empty()
            && self.limits.iter().all(|limit| {
                limit
                    .models
                    .as_ref()
                    .is_some_and(|group| self.exhausted_models.contains_key(group))
            });
        if self.exhausted && !shown(None) && !every_group_spent {
            groups
                .entry(ALL.into())
                .or_default()
                .insert(0, line("spent".into(), self.resets_at));
        } else if groups.is_empty()
            && let Some(fraction) = self.used_fraction.filter(|fraction| *fraction > 0.0)
        {
            groups.insert(ALL.into(), vec![line(used(fraction), self.resets_at)]);
        }
        groups
            .into_iter()
            .map(|(group, lines)| (group, lines.join("; ")))
            .collect()
    }
}

/// The Claude model family a model id, alias or usage-window label names.
pub fn model_family(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    ["fable", "opus", "sonnet", "haiku"]
        .into_iter()
        .find(|family| name.contains(family))
}

/// `PreviewRoutes` reply rows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fallback {
    pub target: Option<RouteTarget>,
    pub native: bool,
    pub reason: String,
    pub resets_at: Option<i64>,
    pub multiplier: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Row {
    pub role: String,
    pub source: String,
    pub target: Option<RouteTarget>,
    pub multiplier: Option<f64>,
    pub quota: QuotaState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preview {
    pub base: Option<RouteTarget>,
    pub rows: Vec<Row>,
    pub guidance: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub quotas: BTreeMap<String, QuotaState>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_notes: BTreeMap<String, String>,
}

impl Row {
    pub fn fell_back(&self) -> bool {
        self.source == "fell_back" || self.fallback.is_some()
    }

    /// "Falling back: ..." under a role whose route is out of quota.
    pub fn fallback_line(&self) -> Option<String> {
        if !self.fell_back() {
            return None;
        }
        Some(match &self.fallback {
            Some(fallback) => {
                let line = match (&fallback.target, fallback.native) {
                    (Some(target), true) => format!(
                        "Falling back: {} native sub-agent",
                        short_name(target.harness)
                    ),
                    (Some(target), false) => format!("Falling back: {}", target_label(target)),
                    (None, _) => format!("Out of quota: {}", fallback.reason),
                };
                match until(fallback.resets_at) {
                    Some(until) => format!("{line} {until}"),
                    None => line,
                }
            }
            None => {
                let to = self
                    .target
                    .as_ref()
                    .map_or_else(|| "the chat's model".to_string(), target_label);
                match &self.reason {
                    Some(reason) => format!("Falling back: {to} ({reason})"),
                    None => format!("Falling back: {to}"),
                }
            }
        })
    }
}

pub fn short_name(harness: HarnessId) -> &'static str {
    let name = harness.display_name();
    name.split(' ').next().unwrap_or(name)
}

pub fn target_label(target: &RouteTarget) -> String {
    match &target.model {
        Some(model) => format!("{} {model}", target.harness.display_name()),
        None => target.harness.display_name().to_string(),
    }
}

pub fn multiplier_text(multiplier: f64) -> String {
    let text = format!("{multiplier:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}x")
}

fn until(resets_at: Option<i64>) -> Option<String> {
    let at = Utc.timestamp_millis_opt(resets_at?).single()?;
    Some(format!(
        "until {}",
        at.with_timezone(&chrono::Local).format("%-I:%M %p")
    ))
}
