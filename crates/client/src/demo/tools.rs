//! The tool-call demo chat: Code Mode scripts and MCP calls whose results the
//! host is asked for as their rows open.

use serde_json::{Value, json};
use zeron_doc::{MessagePart, MessageStatus, SessionMessageEntry};
use zeron_proto::{ToolCall, ToolScript};

use super::transcripts::{assistant, entry, exec, read, text, tool};
use crate::error::{ClientError, Result};

pub(crate) const CHAT: &str = "chat-tools";
/// Commands on another device, read again and again.
pub(crate) const READS: &str = "chat-reads";
/// Long enough that a phone has no room for it beside a row's count.
const DEVICE: &str = "REINAMACCREDYPC";

fn scripted(mut part: MessagePart, message: &str, label: &str, failed: bool) -> MessagePart {
    if let MessagePart::Tool {
        script, is_error, ..
    } = &mut part
    {
        *is_error |= failed;
        *script = Some(ToolScript {
            message: message.into(),
            run: Some(format!("{message}-run")),
            label: Some(label.into()),
        });
    }
    part
}

fn mcp(id: &str, server: &str, name: &str) -> MessagePart {
    tool(
        id,
        ToolCall::Mcp {
            server: server.into(),
            tool: name.into(),
            input: None,
        },
        false,
        None,
    )
}

fn zeron(id: &str, name: &str, input: Value) -> MessagePart {
    tool(
        id,
        ToolCall::Mcp {
            server: "zeron".into(),
            tool: name.into(),
            input: Some(input),
        },
        false,
        None,
    )
}

fn unknown(id: &str, name: &str) -> MessagePart {
    let name = name.into();
    tool(id, ToolCall::Unknown { name, input: None }, false, None)
}

pub(crate) fn chat(host: &str, now: i64) -> Vec<SessionMessageEntry> {
    let user = |id: &str, ago: i64, words: &str| {
        entry(
            id,
            zeron_doc::MessageRole::User,
            super::transcripts::PHONE,
            now - ago,
            vec![text("t0", words)],
        )
    };
    let mut long_run = tool(
        "x1",
        exec("cd /Users/dev/zeron && cargo test -p zeron-mobile --lib layout"),
        false,
        Some(
            "test layout::tests::tables_scroll ... ok\ntest layout::tests::wrapped_code ... ok\n\ntest result: ok. 212 passed; 0 failed",
        ),
    );
    if let MessagePart::Tool {
        output_truncated,
        output_lines,
        output_bytes,
        ..
    } = &mut long_run
    {
        *output_truncated = true;
        *output_lines = Some(214);
        *output_bytes = Some(11_800);
    }
    let checks = "Check the workspace and find what broke";
    let mut second = vec![
        unknown("q0", "ToolSearch"),
        scripted(
            tool(
                "c1",
                exec("cargo check -p zeron-client"),
                false,
                Some("Finished `dev` profile"),
            ),
            "s1",
            checks,
            false,
        ),
        scripted(
            tool(
                "c2",
                exec("cargo test -p zeron-doc --lib"),
                false,
                Some("test parts::tests::folds_a_script ... FAILED"),
            ),
            "s1",
            checks,
            true,
        ),
        scripted(
            tool("c3", read("crates/doc/src/parts.rs"), false, None),
            "s1",
            checks,
            false,
        ),
        scripted(mcp("c4", "linear", "search_issues"), "s1", checks, false),
        scripted(mcp("c5", "docs", "read_page"), "s1", checks, true),
        long_run,
        zeron("z1", "plan", json!({ "action": "write", "stepCount": 4 })),
        zeron("z2", "read_thread", json!({ "threadId": "chat-release" })),
    ];
    let mut failed = mcp("v1", "zeron", "show_visual");
    if let MessagePart::Tool { is_error, .. } = &mut failed {
        *is_error = true;
    }
    second.push(mcp("v0", "zeron", "show_image"));
    second.push(failed);
    second.push(text(
        "t1",
        "One test fails in `zeron-doc`: the fold drops a script's label. The rest of the workspace is clean.",
    ));
    let mut live = assistant("m8", host, now - 20_000, {
        let label = "Time warm check and first engine test on PC";
        let mut parts: Vec<MessagePart> = (0..51)
            .map(|i| {
                let id = format!("w{i}");
                let part = mcp(&id, "windows", ["run_step", "read_log", "wait_for"][i % 3]);
                scripted(part, "s2", label, false)
            })
            .collect();
        if let Some(MessagePart::Tool { resolved, .. }) = parts.last_mut() {
            *resolved = false;
        }
        parts
    });
    live.status = Some(MessageStatus::Streaming);
    live.duration_ms = None;
    vec![
        user("m1", 900_000, "Which issues are still open for the phone?"),
        assistant(
            "m2",
            host,
            now - 890_000,
            vec![
                mcp("k-json", "linear", "list_issues"),
                mcp("k-prose", "docs", "read_page"),
                mcp("k-text", "postgres", "explain"),
                mcp("k-deep", "sentry", "find_trace"),
                mcp("k-other", "figma", "show_image"),
                mcp("k-offline", "github", "list_checks"),
                mcp("k-old", "sentry", "find_events"),
                text("t0", "Four issues are open; two of them block the release."),
            ],
        ),
        user("m3", 600_000, "Check the workspace before we tag."),
        assistant("m4", host, now - 590_000, second),
        user("m7", 30_000, "How long does a warm check take on the PC?"),
        live,
    ]
}

pub(crate) fn reads(host: &str, now: i64) -> Vec<SessionMessageEntry> {
    let user = |id: &str, ago: i64, words: &str| {
        entry(
            id,
            zeron_doc::MessageRole::User,
            super::transcripts::PHONE,
            now - ago,
            vec![text("t0", words)],
        )
    };
    let start = |id: &str, command: &str| {
        let input = json!({ "device": DEVICE, "command": command });
        zeron(id, "run_on_device", input)
    };
    let read = |id: String, command: &str| {
        let input = json!({ "device": DEVICE, "commandId": command });
        zeron(&id, "run_on_device", input)
    };
    let mut settled = vec![start("p0", "cargo test -p zeron-engine --lib")];
    settled.extend((1..=10).map(|i| read(format!("p{i}"), "cmd-engine")));
    settled.push(zeron(
        "p11",
        "run_on_device",
        json!({ "device": DEVICE, "commandId": "cmd-engine", "wake": true }),
    ));
    settled.push(text(
        "t1",
        "The engine tests pass. The client and phone checks run side by side now.",
    ));
    settled.push(start("q1", "cargo check -p zeron-client"));
    settled.push(start("q2", "cargo check -p zeron-mobile"));
    settled.extend((3..=8).map(|i| {
        let command = ["cmd-client", "cmd-mobile"][i % 2];
        read(format!("q{i}"), command)
    }));
    settled.extend((1..=10).map(|i| {
        let label = "Wait for the release build";
        scripted(read(format!("s{i}"), "cmd-release"), "s3", label, false)
    }));
    settled.push(text("t2", "Both checks are clean."));
    let mut parts = vec![start("r0", "cargo test -p zeron-mobile --lib")];
    parts.extend((1..=10).map(|i| read(format!("r{i}"), "cmd-layout")));
    if let Some(MessagePart::Tool { resolved, .. }) = parts.last_mut() {
        *resolved = false;
    }
    let mut live = assistant("m4", host, now - 20_000, parts);
    live.status = Some(MessageStatus::Streaming);
    live.duration_ms = None;
    vec![
        user("m1", 900_000, "Run the engine tests on the PC, then both checks."),
        assistant("m2", host, now - 890_000, settled),
        user("m3", 30_000, "And the layout tests."),
        live,
    ]
}

/// The host's reply to `ReadToolOutput`: one call's host is offline, another's
/// predates the method.
pub(crate) fn output(device_id: &str, params: &Value) -> Result<Value> {
    let (text, input) = match params["toolId"].as_str().unwrap_or_default() {
        "k-offline" => return Err(ClientError::HostUnavailable(device_id.to_owned())),
        "k-old" => {
            return Err(ClientError::Unsupported(format!(
                "ReadToolOutput on {device_id}"
            )));
        }
        "c5" => {
            return Err(ClientError::HostError(
                zeron_proto::capability_errors::TOOL_OUTPUT_UNAVAILABLE.into(),
            ));
        }
        "k-prose" => (PAGE.to_owned(), json!({ "slug": "mobile/release" })),
        "k-text" => (
            PLAN.to_owned(),
            json!({ "analyze": true, "statement": "select id, title from issues where state = 'open' and team = 'mobile' order by updated_at desc limit 200;\nselect count(*) from issues where state = 'open' and labels @> '{ios}';" }),
        ),
        "k-deep" => {
            let root = json!({ "error": "connection reset by peer", "service": "relay" });
            let trace = (0..29).fold(root, |cause, _| json!({ "cause": cause }));
            (trace.to_string(), json!({ "event": "e1f0" }))
        }
        "k-other" => (
            "Rendered the frame Onboarding at 2x and opened it in the team file.".to_owned(),
            json!({ "node": "12:408" }),
        ),
        "x1" => {
            let mut lines: Vec<String> = (1..=210)
                .map(|i| format!("test layout::tests::case_{i:03} ... \u{1b}[32mok\u{1b}[0m"))
                .collect();
            lines.push("test layout::tests::tables_scroll ... ok".into());
            lines.push("test layout::tests::wrapped_code ... ok".into());
            lines.push(String::new());
            lines.push("test result: ok. 212 passed; 0 failed".into());
            (lines.join("\n"), Value::Null)
        }
        id if let Some(at) = id.strip_prefix(['p', 'q', 'r', 's']).and_then(|n| n.parse::<u32>().ok()) => (
            json!({
                "device": DEVICE, "running": at < 10, "output": format!("test case_{at:02}1 ... ok\ntest case_{at:02}2 ... ok"),
            })
            .to_string(),
            json!({ "device": DEVICE, "commandId": "cmd-engine" }),
        ),
        _ => (
            issues().to_string(),
            json!({ "team": "mobile", "state": "open", "includeArchived": false, "limit": 60, "query": "Everything the phone still draws differently from the desktop: tool rows, visuals, the composer's menus and the file viewer, newest first" }),
        ),
    };
    let input = (!input.is_null()).then_some(input);
    Ok(json!({
        "trimmed": params["toolId"] == "k-text",
        "text": text, "nextOffset": text.len(), "done": true, "bytes": text.len(),
        "lines": text.lines().count(), "input": input,
    }))
}

fn issues() -> Value {
    let issue = |id: u32, title: &str, assignee: Value, estimate: Value| {
        json!({
            "id": format!("MOB-{id}"), "title": title, "assignee": assignee, "estimate": estimate,
            "blocked": id.is_multiple_of(2),
            "labels": ["ios", "transcript"],
            "links": { "branch": format!("feat/mob-{id}"), "pr": null },
        })
    };
    json!({
        "total": 4,
        "cursor": null,
        "issues": [
            issue(412, "MCP rows open to their result", json!({ "name": "Wing", "active": true }), json!(3)),
            issue(415, "A Code Mode script reads as one row, with its calls one level in and the failures counted beside it, the way the desktop draws it today", Value::Null, json!(2.5)),
            issue(418, "Quiz visuals", Value::Null, Value::Null),
            issue(420, "Long values wrap", Value::Null, json!(1)),
        ],
        "teams": (1..=64).map(|i| format!("team-{i:02}")).collect::<Vec<_>>(),
    })
}

const PAGE: &str = "## Mobile release\n\nThe phone ships from the same commit as the desktop. Before a tag:\n\n1. Run the **layout suite** at three widths\n2. Open [the demo workspace](https://zeron.sh/demo) and walk every tab\n3. Compare the transcript with the desktop's\n\n> A build that skips step 3 goes back.\n\nThe store review takes about a day, so tag on a weekday morning.";

const PLAN: &str = "query{db=main; rows=4; loops=1; time=0.41ms}\n  -> index{name=issues_updated_idx; cond=(team = 'mobile'::text); width=48}\n       filter{state = 'open'::text; removed=9830}\nplanning{time=0.18ms}\nexecution{time=0.45ms}";
