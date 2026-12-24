use chrono::{DateTime, Utc};

use crate::routing::QuotaLimit;
use crate::{AgentUsageWindow, HarnessId};

pub fn from_reply(
    harness: HarnessId,
    body: &serde_json::Value,
) -> Option<(Vec<AgentUsageWindow>, Option<String>)> {
    match harness {
        HarnessId::ClaudeCode => claude_gateway(body).or_else(|| claude(body).map(|windows| (windows, None))),
        HarnessId::Codex => codex(body),
        HarnessId::Antigravity => antigravity(body),
        _ => None,
    }
}

pub fn antigravity(body: &serde_json::Value) -> Option<(Vec<AgentUsageWindow>, Option<String>)> {
    let groups = body.get("groups")?.as_array()?;
    let mut ranked = Vec::new();
    for group in groups {
        let name = group
            .get("displayName")
            .or_else(|| group.get("display_name"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let (group_rank, group_label) = antigravity_group(name);
        for bucket in group.get("buckets").and_then(|b| b.as_array()).into_iter().flatten() {
            if bucket.get("disabled").and_then(|d| d.as_bool()) == Some(true) {
                continue;
            }
            let Some(remaining) = bucket
                .get("remainingFraction")
                .or_else(|| bucket.get("remaining_fraction"))
                .and_then(|v| v.as_f64())
            else {
                continue;
            };
            let (span_rank, span) = antigravity_span(bucket);
            ranked.push((
                (group_rank, group_label.clone(), span_rank),
                AgentUsageWindow {
                    label: format!("{group_label} {span}"),
                    used_fraction: (1.0 - remaining).clamp(0.0, 1.0) as f32,
                    resets_at: parse_when(bucket.get("resetTime").or_else(|| bucket.get("reset_time"))),
                },
            ));
        }
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0));
    let plan = ["paidTier", "currentTier"]
        .iter()
        .filter_map(|tier| body.get(*tier))
        .find(|tier| tier.get("id").and_then(|id| id.as_str()).is_some_and(|id| id != "free-tier"))
        .and_then(|tier| tier.get("name")?.as_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    Some((ranked.into_iter().map(|(_, window)| window).collect(), plan))
}

fn antigravity_group(name: &str) -> (u8, String) {
    let lower = name.to_ascii_lowercase();
    if lower.contains("gemini") {
        (0, crate::ANTIGRAVITY_USAGE_GEMINI.to_owned())
    } else if lower.contains("claude") || lower.contains("gpt") {
        (1, crate::ANTIGRAVITY_USAGE_OTHER.to_owned())
    } else {
        let short = name.trim().trim_end_matches(" models").trim_end_matches(" Models").trim();
        (2, if short.is_empty() { "Models".to_owned() } else { short.to_owned() })
    }
}

fn antigravity_span(bucket: &serde_json::Value) -> (u8, String) {
    let window = bucket.get("window").and_then(|w| w.as_str()).unwrap_or_default();
    match window.to_ascii_lowercase().as_str() {
        "5h" => (0, "Session".to_owned()),
        "daily" | "day" | "1d" => (1, "Day".to_owned()),
        "weekly" | "week" | "7d" => (2, "Week".to_owned()),
        "monthly" | "month" | "30d" => (3, "Month".to_owned()),
        _ => {
            let name = bucket
                .get("displayName")
                .or_else(|| bucket.get("display_name"))
                .and_then(|n| n.as_str())
                .map(|n| n.trim_end_matches(" Remaining").trim_end_matches(" Limit").trim())
                .filter(|n| !n.is_empty())
                .unwrap_or("Limit");
            (4, name.to_owned())
        }
    }
}

/// Summary of the gateway's active key. Credits track observed traffic across calendar months.
pub fn claude_gateway(body: &serde_json::Value) -> Option<(Vec<AgentUsageWindow>, Option<String>)> {
    if body.get("schema")?.as_str()? != "zeron.claude-usage.v1" {
        return None;
    }
    let keys = body.get("keys")?.as_array()?;
    if keys.is_empty() {
        return Some((vec![], Some("Gateway · No upstream keys configured".into())));
    }
    if body.get("active_key")?.is_null() {
        return Some((vec![], Some("Gateway · All keys out of credit".into())));
    }
    let active = body.get("active_key")?.as_str()?;
    let key = keys.iter().find(|k| k["label"].as_str() == Some(active))?;
    let requests = key["month"]["requests"].as_u64()?;
    let label: String = active.chars().filter(|c| !c.is_control()).take(48).collect();
    let mut plan = format!("{label} · {requests} requests this month");
    let mut windows = vec![];
    if let (Some(budget), Some(left)) = (key["starting_credit_usd"].as_f64(), key["estimated_remaining_usd"].as_f64())
        && budget.is_finite() && budget > 0. && left.is_finite() && left >= 0.
    {
        plan = format!("{label} · ${left:.2} est. left · {requests} requests this month");
        windows.push(AgentUsageWindow {
            label: "Credit used".into(),
            used_fraction: (1. - left / budget).clamp(0., 1.) as f32,
            resets_at: None,
        });
    }
    Some((windows, Some(plan)))
}

/// A usage window as a limit on the models it binds: Claude's per-model weeks, Antigravity's model groups.
pub fn limit(harness: HarnessId, window: &AgentUsageWindow) -> QuotaLimit {
    let label = window.label.as_str();
    let (models, span) = match harness {
        HarnessId::ClaudeCode => match crate::routing::model_family(label) {
            Some(family) => (Some(family), "week"),
            None => (None, label),
        },
        HarnessId::Antigravity => [
            crate::ANTIGRAVITY_USAGE_GEMINI,
            crate::ANTIGRAVITY_USAGE_OTHER,
        ]
        .into_iter()
        .find_map(|group| Some((Some(group), label.strip_prefix(group)?.trim())))
        .or_else(|| {
            label
                .rsplit_once(' ')
                .map(|(group, span)| (Some(group), span))
        })
        .unwrap_or((None, label)),
        _ => (None, label),
    };
    QuotaLimit {
        models: models.map(str::to_ascii_lowercase),
        window: span.to_ascii_lowercase(),
        used_fraction: f64::from(window.used_fraction),
        resets_at: window.resets_at.map(|at| at.timestamp_millis()),
    }
}

/// The group in [`limit`] that `model` draws on, for a limit the provider reports without naming one.
pub fn limit_group(harness: HarnessId, model: &str) -> Option<String> {
    match harness {
        HarnessId::ClaudeCode => crate::routing::model_family(model).map(str::to_owned),
        HarnessId::Antigravity => {
            let model = model.to_ascii_lowercase();
            let (rank, group) = antigravity_group(&model);
            (rank < 2).then(|| group.to_ascii_lowercase())
        }
        _ => None,
    }
}

/// The windows that bind `model`, named without the group they belong to.
pub fn model_windows(harness: HarnessId, model: &str, windows: &[AgentUsageWindow]) -> Vec<AgentUsageWindow> {
    let group = limit_group(harness, model);
    let pool = cursor_pool(model);
    windows
        .iter()
        .filter_map(|window| {
            let models = limit(harness, window).models;
            let bound = match harness {
                HarnessId::Cursor => !CURSOR_POOLS.contains(&window.label.as_str()) || window.label == pool,
                _ => models.is_none() || models == group,
            };
            let label = match (harness, &models) {
                (HarnessId::Antigravity, Some(group)) => window.label[group.len()..].trim_start(),
                _ => window.label.as_str(),
            };
            bound.then(|| AgentUsageWindow {
                label: if label == "Session" { "5h" } else { label }.to_owned(),
                ..window.clone()
            })
        })
        .collect()
}

const CURSOR_POOLS: [&str; 2] = ["Cursor", "Other"];

fn cursor_pool(model: &str) -> &'static str {
    let id = model.split_once('/').map_or(model, |(_, id)| id);
    let own = ["default", "auto", "composer", "vega", "grok", "cursor-grok"]
        .into_iter()
        .any(|name| id.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.'])));
    CURSOR_POOLS[usize::from(!own)]
}

/// Claude's `/api/oauth/usage`: the 5-hour session and weekly buckets, each
/// a 0-100 `utilization` with an RFC3339 `resets_at`, then the per-model
/// weekly limits (`limits[]` rows of kind `weekly_scoped`, named by model),
/// falling back to the older `seven_day_<model>` buckets.
pub fn claude(body: &serde_json::Value) -> Option<Vec<AgentUsageWindow>> {
    let bucket = |key: &str, label: &str| {
        let w = body.get(key)?;
        Some(AgentUsageWindow {
            label: label.to_string(),
            used_fraction: (w.get("utilization")?.as_f64()? / 100.0) as f32,
            resets_at: parse_when(w.get("resets_at")),
        })
    };
    let mut windows: Vec<AgentUsageWindow> = [("five_hour", "Session"), ("seven_day", "Week")]
        .into_iter()
        .filter_map(|(key, label)| bucket(key, label))
        .collect();
    if windows.is_empty() {
        return None;
    }
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let scoped: Vec<AgentUsageWindow> = body
        .get("limits")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter(|row| row.get("kind").and_then(|v| v.as_str()) == Some("weekly_scoped"))
        .filter_map(|row| {
            let model = row.pointer("/scope/model")?;
            let label = text(model, "display_name").or_else(|| text(model, "id"))?;
            Some(AgentUsageWindow {
                label,
                used_fraction: (row.get("percent")?.as_f64()? / 100.0) as f32,
                resets_at: parse_when(row.get("resets_at")),
            })
        })
        .collect();
    if scoped.is_empty() {
        windows.extend(
            [
                ("seven_day_fable", "Fable"),
                ("seven_day_opus", "Opus"),
                ("seven_day_sonnet", "Sonnet"),
            ]
            .into_iter()
            .filter_map(|(key, label)| bucket(key, label)),
        );
    } else {
        windows.extend(scoped);
    }
    Some(windows)
}

pub fn codex(body: &serde_json::Value) -> Option<(Vec<AgentUsageWindow>, Option<String>)> {
    let rl = body.get("rate_limit")?;
    let mut windows = Vec::new();
    for key in ["primary_window", "secondary_window"] {
        if let Some(w) = rl.get(key)
            && let Some(used) = w.get("used_percent").and_then(|v| v.as_f64())
        {
            let span = w
                .get("limit_window_seconds")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            windows.push(AgentUsageWindow {
                label: codex_window_label(span).to_string(),
                used_fraction: (used / 100.0) as f32,
                resets_at: parse_when(w.get("reset_at")),
            });
        }
    }
    if windows.is_empty() {
        return None;
    }
    let plan = body
        .get("plan_type")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    Some((windows, codex_plan(plan)))
}

/// Codex refuses requests now, whatever the windows read: a workspace out of credits still shows them half empty.
pub fn codex_refused(body: &serde_json::Value) -> bool {
    let limit = &body["rate_limit"];
    limit["allowed"] == false
        || limit["limit_reached"] == true
        || body["rate_limit_reached_type"]["type"].is_string()
}

pub fn codex_plan(plan: Option<&str>) -> Option<String> {
    let plan = plan?;
    let mut chars = plan.chars();
    let first = chars.next()?;
    Some(format!(
        "ChatGPT {}{}",
        first.to_uppercase(),
        chars.as_str()
    ))
}

pub fn codex_window_label(span_seconds: i64) -> &'static str {
    const DAY: i64 = 86_400;
    if span_seconds >= 28 * DAY {
        "Month"
    } else if span_seconds >= 5 * DAY {
        "Week"
    } else {
        "Session"
    }
}

pub fn parse_when(value: Option<&serde_json::Value>) -> Option<DateTime<Utc>> {
    match value? {
        serde_json::Value::Number(n) => DateTime::<Utc>::from_timestamp(n.as_i64()?, 0),
        serde_json::Value::String(s) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.with_timezone(&Utc)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_limits_by_group_and_span() {
        let body = serde_json::json!({
            "groups": [{
                "displayName": "Claude and GPT models",
                "description": "Models within this group: Claude Opus, Claude Sonnet, GPT-OSS",
                "buckets": [
                    { "bucketId": "3p-weekly", "displayName": "Weekly Limit Remaining", "window": "weekly",
                      "resetTime": "2026-11-26T21:17:50Z", "remainingFraction": 0.75 },
                    { "bucketId": "3p-5h", "displayName": "Five Hour Limit Remaining", "window": "5h",
                      "resetTime": "2026-11-20T02:17:50Z", "remainingFraction": 1 }
                ]
            }],
            "currentTier": { "id": "free-tier", "name": "Antigravity" },
            "paidTier": { "id": "g1-ultra-tier", "name": "Google AI Ultra" }
        });
        let (windows, plan) = antigravity(&body).unwrap();
        let labels: Vec<&str> = windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["Claude & GPT Session", "Claude & GPT Week"]);
        assert_eq!(windows[0].used_fraction, 0.0);
        assert!((windows[1].used_fraction - 0.25).abs() < 1e-6);
        assert_eq!(windows[1].resets_at.unwrap().to_rfc3339(), "2026-11-26T21:17:50+00:00");
        assert_eq!(plan.as_deref(), Some("Google AI Ultra"));
        assert_eq!(from_reply(HarnessId::Antigravity, &body).unwrap().0.len(), 2);
    }

    #[test]
    fn antigravity_orders_gemini_first_and_skips_what_isnt_a_meter() {
        let body = serde_json::json!({
            "groups": [
                { "displayName": "Claude and GPT models", "buckets": [{ "window": "weekly", "remainingFraction": 0.5 }] },
                { "displayName": "Gemini Models", "buckets": [
                    { "window": "weekly", "remainingFraction": 0.9 },
                    { "window": "5h", "remainingFraction": 0.2 },
                    { "window": "daily", "disabled": true, "remainingFraction": 0.0 },
                    { "displayName": "Requests", "remainingAmount": "100" }
                ] },
                { "displayName": "Imagen models", "buckets": [{ "displayName": "Daily Limit Remaining", "remainingFraction": 1.4 }] }
            ],
            "currentTier": { "id": "free-tier", "name": "Antigravity" }
        });
        let (windows, plan) = antigravity(&body).unwrap();
        let labels: Vec<&str> = windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["Gemini Session", "Gemini Week", "Claude & GPT Week", "Imagen Daily"]);
        assert!((windows[0].used_fraction - 0.8).abs() < 1e-6);
        assert_eq!(windows[3].used_fraction, 0.0, "clamped");
        assert_eq!(plan, None);
        assert_eq!(antigravity(&serde_json::json!({ "error": "x" })), None);
        assert_eq!(antigravity(&serde_json::json!({ "groups": [] })), Some((Vec::new(), None)));
    }
}
