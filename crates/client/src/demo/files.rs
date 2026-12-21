use serde_json::{Value, json};

pub(crate) const REPLY_TAIL: &str = "\n\nThe audit, the wake numbers behind it and the trace:\n\nreports/hibernation-audit.md\nreports/wake-latency.csv\nreports/wake-days.json\nreports/wake-chart.png\nreports/wake-trace.zip";

const DIR: &str = "reports";
const AUDIT: &str = "# Hibernation audit\n\nThe flush timer armed on every message, so the object never slept.\n\n- It now arms only while dirty.\n- Ping and pong use the auto-response path.\n- Wakes fell from 1 440 a day to 38.\n";
const LATENCY: &str = "day,wakes,p50_ms,p95_ms\n2026-12-01,1440,12,48\n2026-12-02,1431,12,51\n2026-12-03,41,11,44\n2026-12-04,38,11,43\n";
const DAYS: &str = "[\n  {\n    \"day\": \"2026-12-02\",\n    \"wakes\": 1431,\n    \"armed\": true,\n    \"note\": \"The flush timer armed on every message, so the object woke for each ping from the phone.\"\n  },\n  {\n    \"day\": \"2026-12-03\",\n    \"wakes\": 41,\n    \"armed\": false,\n    \"note\": \"Armed only while dirty.\"\n  }\n]\n";
const CHART: &str = "reports/wake-chart.png";
const TRACE_BYTES: u64 = 2_411_724;
pub(crate) const PROJECT: &[&str] = &[
    "crates/mobile/src/layout/mod.rs",
    "crates/mobile/src/layout/markdown.rs",
    "crates/mobile/src/layout/rows.rs",
    "crates/text/src/layout.rs",
    "crates/text/src/prepare.rs",
    "crates/markdown/src/parser.rs",
    "apps/ios/Zeron/Transcript/TranscriptListView.swift",
    "apps/ios/Zeron/Composer/ComposerBar.swift",
    "docs/mobile-rewrite.md",
    "README.md",
];
const SOURCES: [&str; 3] = [".rs", ".swift", ".ts"];

fn text(path: &str) -> Option<&str> {
    match path {
        "reports/hibernation-audit.md" => Some(AUDIT),
        "reports/wake-latency.csv" => Some(LATENCY),
        "reports/wake-days.json" => Some(DAYS),
        "docs/mobile-rewrite.md" | "README.md" => Some(AUDIT),
        _ => None,
    }
}

pub(crate) fn chart(path: &str) -> Option<Vec<u8>> {
    path.ends_with(&format!("/{CHART}"))
        .then(|| super::png::gradient(960, 540, 7))
}

pub(crate) fn list(dir: &str) -> Value {
    let entry = |name: &str, size: u64| {
        json!({
            "path": format!("{DIR}/{name}"),
            "name": name,
            "kind": "file",
            "size": size,
            "ignored": false,
            "readOnly": false,
        })
    };
    let entries = if dir == DIR {
        vec![
            entry("hibernation-audit.md", AUDIT.len() as u64),
            entry("wake-latency.csv", LATENCY.len() as u64),
            entry("wake-days.json", DAYS.len() as u64),
            entry(
                "wake-chart.png",
                super::png::gradient(960, 540, 7).len() as u64,
            ),
            entry("wake-trace.zip", TRACE_BYTES),
        ]
    } else {
        project(dir)
    };
    json!({ "checkoutId": "demo", "directory": dir, "entries": entries, "truncated": false })
}

fn project(dir: &str) -> Vec<Value> {
    let mut seen = std::collections::BTreeSet::new();
    let root = dir.is_empty().then_some(CHART);
    for path in PROJECT.iter().copied().chain(root) {
        let inside = if dir.is_empty() {
            Some(path)
        } else {
            path.strip_prefix(dir).and_then(|rest| rest.strip_prefix('/'))
        };
        let Some(inside) = inside else { continue };
        let (name, file) = match inside.split_once('/') {
            Some((name, _)) => (name, false),
            None => (inside, true),
        };
        seen.insert((file, name));
    }
    seen.into_iter()
        .map(|(file, name)| {
            json!({
                "path": if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") },
                "name": name,
                "kind": if file { "file" } else { "directory" },
                "size": file.then_some(1_842),
                "ignored": false,
                "readOnly": false,
            })
        })
        .collect()
}

pub(crate) fn read(path: &str) -> Option<Value> {
    let binary = path == "reports/wake-trace.zip";
    let source = SOURCES.iter().any(|ext| path.ends_with(ext)).then(|| format!("// {path}\n\npub fn veil_alpha(elapsed_ms: f32, duration_ms: f32) -> f32 {{\n    (elapsed_ms / duration_ms).clamp(0.0, 1.0)\n}}\n"));
    let text = text(path).or(source.as_deref());
    if text.is_none() && !binary {
        return None;
    }
    Some(json!({
        "checkoutId": "demo",
        "path": path,
        "size": text.map_or(TRACE_BYTES, |t| t.len() as u64),
        "text": text,
        "encoding": if binary { "binary" } else { "utf8" },
        "readOnlyReason": binary.then_some("binary"),
        "truncated": false,
    }))
}
