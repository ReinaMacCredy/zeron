//! The Workspace card's Activity (`screens/chat/activity_log.luau`) as each
//! row gives it when built: the prompts and handbacks, and the files an agent
//! changed, the tests it ran, the threads and subagents it started and the
//! questions answered. Kept with the row, so Activity reads these and never
//! the transcript, whose every folded row a whole read opens.

use zgx_script::Value;

/// How many of a chat's latest entries Activity reads: a long chat's oldest
/// turns are its history, not its activity.
pub(super) const ENTRIES: usize = 300;

// A command runs tests when a runner is told to test, or is a test tool.
const RUNNERS: [&str; 15] = ["cargo", "go", "npm", "pnpm", "yarn", "bun", "deno", "swift", "dotnet", "mix", "make", "mvn", "gradle", "gradlew", "xcodebuild"];
const TOOLS: [&str; 8] = ["pytest", "jest", "vitest", "mocha", "rspec", "phpunit", "ctest", "nextest"];

fn words(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Str(s)) => Some(s),
        _ => None,
    }
}

fn list(value: Option<&Value>) -> &[Value] {
    value.map_or(&[], Value::list)
}

fn kept(value: Option<&Value>) -> Value {
    value.cloned().unwrap_or(Value::Nil)
}

/// What Activity reads of `row`, or nothing when it reads nothing there.
pub(super) fn of_row(row: &Value) -> Option<Value> {
    let role = words(row.field("role"))?;
    let id = kept(row.field("id"));
    let reports = row.field("reports").filter(|r| r.truthy());
    let wake = row.field("wake").filter(|w| w.truthy());
    // A handback is a user row too, with words of its own.
    if reports.is_some() || wake.is_some() {
        return Some(Value::record([("id", id), ("role", Value::from("wake")), ("created", kept(row.field("created"))), ("reports", kept(reports)), ("wake", kept(wake))]));
    }
    match role {
        "user" => {
            let text = words(row.field("text")).filter(|t| !t.is_empty())?;
            let line = text.trim_start_matches([' ', '\t', '\n', '\u{b}', '\u{c}', '\r']).split('\n').next().unwrap_or_default();
            Some(Value::record([("id", id), ("role", Value::from("user")), ("text", Value::from(line))]))
        }
        "assistant" => {
            let mut tools = Vec::new();
            match row.field("blocks") {
                Some(Value::List(blocks)) => from_blocks(blocks, &mut tools),
                _ => tools.extend(list(row.field("tools")).iter().filter_map(tool)),
            }
            (!tools.is_empty()).then(|| Value::record([("id", id), ("role", Value::from("assistant")), ("tools", Value::List(tools.into()))]))
        }
        _ => None,
    }
}

fn from_blocks(blocks: &[Value], out: &mut Vec<Value>) {
    for b in blocks {
        match words(b.field("kind")) {
            Some("tools") => out.extend(list(b.field("tools")).iter().filter_map(tool)),
            Some("work") => from_blocks(list(b.field("blocks")), out),
            Some("line") if words(b.field("line")) == Some("input") && words(b.field("outcome")) == Some("answered") => out.push(Value::record([
                ("id", kept(b.field("id"))),
                ("kind", Value::from("answered")),
                ("answers", kept(b.field("answers"))),
                ("question", kept(b.field("question_text"))),
                ("called", kept(b.field("asked"))),
            ])),
            Some("delegated") => {
                let block = words(b.field("id")).unwrap_or_default();
                for (i, task) in list(b.field("tasks")).iter().enumerate() {
                    let Some(chat) = words(task.field("chat")) else { continue };
                    let status = if task.field("failed").is_some_and(Value::truthy) {
                        Value::from("failed")
                    } else if task.field("pending").is_some_and(Value::truthy) {
                        Value::from("running")
                    } else {
                        Value::Nil
                    };
                    out.push(Value::record([
                        ("id", Value::from(format!("{block}:{}", i + 1).as_str())),
                        ("kind", Value::from("thread")),
                        ("link", Value::record([("ref", Value::from(chat)), ("title", kept(task.field("title"))), ("status", status)])),
                    ]));
                }
            }
            _ => {}
        }
    }
}

/// A tool row Activity lists: a file written or edited, a test run, a thread
/// or subagent started.
fn tool(t: &Value) -> Option<Value> {
    let kind = words(t.field("kind"))?;
    let field = |key: &str| kept(t.field(key));
    match kind {
        "edit" | "write" if t.field("target").is_some() => Some(Value::record([
            ("id", field("id")),
            ("kind", Value::from(kind)),
            ("target", field("target")),
            ("path", field("path")),
            ("added", field("added")),
            ("removed", field("removed")),
            ("live", field("live")),
            ("failed", field("failed")),
            ("called", field("called")),
        ])),
        "exec" if runs_tests(words(t.field("target")).unwrap_or_default(), words(t.field("call")).unwrap_or_default()) => {
            let exit = t.field("exit_code").and_then(Value::as_f64);
            let failed = t.field("failed").is_some_and(|f| matches!(f, Value::Bool(true))) || exit.is_some_and(|code| code != 0.);
            Some(Value::record([("id", field("id")), ("kind", Value::from("test")), ("live", field("live")), ("failed", Value::Bool(failed)), ("called", field("called"))]))
        }
        "thread" | "delegate" | "agent" => {
            let link = ["thread", "delegate", "subagent"].iter().find_map(|key| t.field(key).filter(|l| l.truthy()))?;
            words(link.field("ref"))?;
            Some(Value::record([("id", field("id")), ("kind", Value::from(kind)), ("target", field("target")), ("link", link.clone()), ("called", field("called"))]))
        }
        _ => None,
    }
}

fn runs_tests(target: &str, call: &str) -> bool {
    let words = if call == target { target.to_ascii_lowercase() } else { format!("{target} {call}").to_ascii_lowercase() };
    let s = words.as_bytes();
    if words.contains("test") && RUNNERS.iter().any(|runner| words.contains(runner) && told_to_test(s, runner)) {
        return true;
    }
    TOOLS.iter().any(|tool| words.contains(tool) && starts(s, tool).any(|at| ends_word(s, at + tool.len())))
}

/// Where `word` starts a word in `s` (Luau's `%f[%w]word`).
fn starts<'a>(s: &'a [u8], word: &'a str) -> impl Iterator<Item = usize> + 'a {
    (0..s.len()).filter(move |&at| s[at..].starts_with(word.as_bytes()) && (at == 0 || !s[at - 1].is_ascii_alphanumeric()))
}

fn ends_word(s: &[u8], at: usize) -> bool {
    s.get(at).is_none_or(|b| !b.is_ascii_alphanumeric())
}

/// Past the whitespace at `at`, if there is any (Luau's `%s+`).
fn past_space(s: &[u8], at: usize) -> Option<usize> {
    let n = s[at..].iter().take_while(|b| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).count();
    (n > 0).then_some(at + n)
}

fn past<'a>(s: &[u8], at: usize, word: &str) -> Option<usize> {
    s[at..].starts_with(word.as_bytes()).then_some(at + word.len())
}

/// `runner test` or `runner run test`, `test` a whole word.
fn told_to_test(s: &[u8], runner: &str) -> bool {
    starts(s, runner).any(|at| {
        let Some(at) = past_space(s, at + runner.len()) else { return false };
        let test = |at: usize| past(s, at, "test").is_some_and(|end| ends_word(s, end));
        test(at) || past(s, at, "run").and_then(|end| past_space(s, end)).is_some_and(test)
    })
}

#[cfg(test)]
mod tests {
    use super::runs_tests;

    #[test]
    fn a_command_runs_tests_when_a_runner_is_told_to_test_or_is_a_test_tool() {
        for yes in ["cargo test -p checkout", "Cargo  Test", "npm run test", "npm run test:unit", "cd app && go test ./...", "pytest -q", "bunx vitest run", "make test"] {
            assert!(runs_tests(yes, yes), "{yes}");
        }
        for no in ["cargo build", "cargo testing", "echo latest", "rg test src", "mycargo test", "pytests"] {
            assert!(!runs_tests(no, no), "{no}");
        }
        assert!(runs_tests("Run the suite", "cargo test"), "the call counts as well as the target");
    }
}
