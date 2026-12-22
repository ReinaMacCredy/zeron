//! How a tool call reads in a transcript: the words and grouping the desktop
//! and the phone share.

use serde_json::Value;

/// How many calls from the first ran in its Code Mode script (1 for a call in
/// none), each given as its script's message and run.
/// Scripts sent together share a message: a named script ends where
/// another named one starts.
pub fn script_len<'a>(
    calls: impl IntoIterator<Item = Option<(&'a str, Option<&'a str>)>>,
) -> usize {
    let mut calls = calls.into_iter();
    let Some(Some((message, mut run))) = calls.next() else {
        return 1;
    };
    1 + calls
        .take_while(|call| match call {
            Some((m, r)) if *m == message && (r.is_none() || run.is_none() || *r == run) => {
                run = run.or(*r);
                true
            }
            _ => false,
        })
        .count()
}

/// "3 commands · 2 tools".
pub fn script_counts(commands: usize, tools: usize) -> String {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    [
        (commands, plural(commands, "command", "commands")),
        (tools, plural(tools, "tool", "tools")),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(_, text)| text)
    .collect::<Vec<_>>()
    .join(" · ")
}

/// `show_image` or `show_visual`, whose picture is drawn on its own, by an MCP
/// call's server and tool or another call's name (no server). Only Zeron's
/// own: another server may ship a same-named tool.
pub fn display_tool<'a>(server: Option<&str>, name: &'a str) -> Option<&'a str> {
    let own = ["mcp__zeron__", "zeron__", "zeron.", "zeron/", "zeron_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix));
    let name = match server {
        Some("zeron") => own.unwrap_or(name),
        Some(_) => return None,
        None => own?,
    };
    matches!(name, "show_image" | "show_visual").then_some(name)
}

pub const SAID_TOOLS: &[&str] = &[
    "plan",
    "read_thread",
    "search_threads",
    "send_message_to_thread",
    "task_cancel",
    "cancel_task",
    "resume_task",
    "task_status",
    "report_progress",
    "run_on_device",
];

pub struct ZeronSaid {
    pub verb: &'static str,
    pub target: Option<String>,
    /// The plan step a call marked, and as what.
    pub step: Option<(String, String)>,
}

/// One of [`SAID_TOOLS`] in Zeron's own words; `title` names a chat by its id.
/// (The doc keeps these tools' short ids, crates/doc `zeron_badge`; an older doc's are read from a whole-JSON output.)
pub fn zeron_said(
    tool: &str,
    input: &Value,
    output: &Value,
    title: impl Fn(&str) -> Option<String>,
) -> ZeronSaid {
    let arg = |k: &str| {
        input[k]
            .as_str()
            .or(output[k].as_str())
            .filter(|v| !v.is_empty())
    };
    let title = |k: &str| arg(k).and_then(&title);
    let marked =
        || arg("stepId").map(|step| (step.to_owned(), arg("state").unwrap_or_default().to_owned()));
    let (verb, target, step) = match tool {
        "plan" => match input["action"].as_str() {
            Some("write") => {
                let steps = input["stepCount"]
                    .as_u64()
                    .map(|n| n as usize)
                    .or(input["steps"]
                        .as_array()
                        .or(output["steps"].as_array())
                        .map(Vec::len));
                (
                    "Wrote the plan",
                    steps.map(|n| {
                        if n == 1 {
                            "1 step".to_owned()
                        } else {
                            format!("{n} steps")
                        }
                    }),
                    None,
                )
            }
            Some("step") => (
                match arg("state") {
                    Some("done") => "Marked step done",
                    Some("skipped") => "Marked step skipped",
                    Some("open") => "Reopened step",
                    _ => "Marked step",
                },
                None,
                marked(),
            ),
            _ => ("Read the plan", None, None),
        },
        "read_thread" => ("Read thread", title("threadId"), None),
        "search_threads" => ("Searched threads", arg("terms").map(str::to_owned), None),
        "send_message_to_thread" => ("Messaged thread", title("threadId"), None),
        "task_cancel" | "cancel_task" => (
            "Stopped task",
            title("taskId").or_else(|| title("task")),
            None,
        ),
        "resume_task" => (
            "Resumed task",
            title("taskId").or_else(|| title("task")),
            None,
        ),
        "report_progress" => ("Reported", arg("note").map(str::to_owned), None),
        "run_on_device" => {
            let on = |what: &str| {
                arg("device").map_or_else(
                    || what.to_owned(),
                    |device| format!("{what} on {device}").trim().to_owned(),
                )
            };
            match arg("command") {
                Some(command) => ("Ran", Some(on(&short_command(command))), None),
                None if input["wake"].as_bool() == Some(true) => {
                    ("Asked to be woken", Some(on("by a command")), None)
                }
                None => ("Read a command's output", Some(on("")), None),
            }
        }
        _ => (
            "Checked task",
            title("taskId").or_else(|| title("task")),
            None,
        ),
    };
    ZeronSaid { verb, target, step }
}

/// A command's row label: no leading `cd <dir> &&`, and an absolute path
/// shown by its name. Three segments or more, so a sed `'/re/d'` stays.
pub fn short_command(command: &str) -> String {
    let text = command.trim();
    let rest = strip_cd(text).unwrap_or(text);
    let mut out = String::with_capacity(rest.len());
    let mut last = 0;
    for (start, end) in shell_words(rest) {
        if let Some(name) = path_name(&rest[start..end]) {
            out.push_str(&rest[last..start]);
            out.push_str(name);
            last = end;
        }
    }
    out.push_str(&rest[last..]);
    if out.trim().is_empty() {
        text.to_owned()
    } else {
        out
    }
}

fn strip_cd(text: &str) -> Option<&str> {
    let after = text
        .strip_prefix("cd")
        .filter(|a| a.starts_with(char::is_whitespace))?;
    let (_, end) = *shell_words(after).first()?;
    let rest = after[end..].trim_start().strip_prefix("&&")?.trim_start();
    (!rest.is_empty()).then_some(rest)
}

/// Where a shell line's words are: split at blanks and operators outside quotes.
fn shell_words(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let (mut start, mut quote) = (None, None);
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c.is_whitespace() || ";|&()<>".contains(c) => {
                if let Some(s) = start.take() {
                    spans.push((s, i));
                }
            }
            None => {
                start.get_or_insert(i);
                if c == '\'' || c == '"' {
                    quote = Some(c);
                }
            }
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

fn path_name(word: &str) -> Option<&str> {
    let quoted = ['\'', '"']
        .iter()
        .find_map(|q| word.strip_prefix(*q)?.strip_suffix(*q));
    let path = quoted.unwrap_or(word);
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || "/._-+@~".contains(c) || (quoted.is_some() && c == ' ')
    };
    if !(path.starts_with('/') || path.starts_with("~/")) || !path.chars().all(plain) {
        return None;
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    (segments.len() >= 3).then(|| segments[segments.len() - 1])
}
