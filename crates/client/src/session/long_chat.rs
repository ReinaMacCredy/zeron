//! A made-up chat with the counts of a long real one (272 messages: about 4500 tool calls, 830 thoughts,
//! 420 texts, 41 pages, 27 child chats), for the benches here and in zeron-mobile, which includes this file.
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zeron_doc::{MessagePart, SessionMessageEntry};

const LARGE: [usize; 10] = [436, 371, 356, 356, 347, 186, 180, 161, 157, 105];
const TURNS: &[u8; 20] = b"uaauaauauaasuaauauaa";
const WORDS: &str = "The worker keeps the row as it was and reads only what the batch changed, so `place_row` runs once. \
See **the second pass** in /repo/crates/mobile/src/layout/rows.rs:310 for the order it is built in.";

/// A shell line of the lengths the real chat has: 190 bytes in the middle, 530 at the ninetieth, 270 on average.
fn command(n: usize, file: &str) -> String {
    let more = [0, 1, 3, 0, 1, 2, 0, 1, 6, 1, 0, 3, 1, 0, 2, 1, 6, 0, 3, 14][n % 20];
    let look = format!("; sed -n '310,420p' {file} | rg -v \"^\\s*//{n}\"");
    format!("cd /repo && rg -n \"needle_{n}\" crates/part_{} --glob '*.rs' | sed -n '1,120p'; git log --oneline -3 -- {file}{}", n % 11, look.repeat(more))
}

#[derive(Default)]
struct Made {
    tools: usize,
    mcp: usize,
    unknown: usize,
    texts: usize,
    kids: usize,
}

impl Made {
    fn kid(&mut self, children: &[String]) -> String {
        self.kids += 1;
        children.get(self.kids % children.len().max(1)).cloned().unwrap_or_else(|| "kid".into())
    }

    fn tool(&mut self, id: String, children: &[String]) -> Value {
        let n = self.tools;
        self.tools += 1;
        let file = format!("/repo/crates/part_{}/src/file_{}.rs", n % 11, n % 97);
        let mut part = json!({
            "kind": "tool", "id": id, "resolved": true, "isError": n % 61 == 0, "calledAtMs": 1_000 + n,
            "executionKey": format!("run-{n}"), "script": { "message": format!("m{}", n / 9), "run": format!("r{}", n / 9) },
        });
        let mut set = |more: Value| part.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        match (n * 37) % 100 {
            0..58 => set(json!({
                "call": { "kind": "exec", "command": command(n, &file) },
                "output": format!("{file}:{n}: let needle = haystack.find(\"{n}\");\n").repeat(9),
                "outputBytes": 4000 + n, "outputLines": 9, "outputTruncated": n % 5 < 2, "exitCode": 0,
            })),
            58..74 => set(json!({ "call": { "kind": "readFile", "path": file } })),
            74..86 => set(json!({
                "call": { "kind": "editFile", "path": file, "old_string": WORDS, "new_string": WORDS.replace("once", "twice") },
                "diffStats": [{ "path": file, "additions": 4, "deletions": 2 }],
            })),
            86..93 => set(json!({
                "call": { "kind": "writeFile", "path": file, "content": WORDS.repeat(4) },
                "diffStats": [{ "path": file, "additions": 40, "deletions": 0 }],
            })),
            93..99 => {
                let m = self.mcp;
                self.mcp += 1;
                set(match m % 10 {
                    0 | 7 if m % 4 != 3 => json!({
                        "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": { "title": format!("Page {}", m % 90) } },
                        "htmlRender": { "path": format!("html/{m}/page.html"), "title": format!("Page {}", m % 90), "height": 600, "groups": ["A", "B"], "closed": m % 3 == 0 },
                    }),
                    1 => json!({
                        "call": { "kind": "mcp", "server": "zeron", "tool": "create_chat", "input": { "title": format!("Lane {m} of the sync work"), "prompt": WORDS } },
                        "chats": [self.kid(children)],
                    }),
                    3 => json!({
                        "call": { "kind": "mcp", "server": "zeron", "tool": "send_message_to_thread", "input": { "threadId": self.kid(children), "message": WORDS } },
                    }),
                    5 => json!({
                        "call": { "kind": "mcp", "server": "zeron", "tool": "read_thread", "input": { "threadId": self.kid(children) } },
                        "output": "{\"messages\": 12}",
                    }),
                    8 if m % 30 == 8 => json!({
                        "call": { "kind": "mcp", "server": "zeron", "tool": "create_thread", "input": { "title": format!("Lane {m} of the sync work"), "prompt": WORDS } },
                        "subagentRef": self.kid(children),
                    }),
                    _ => json!({
                        "call": { "kind": "mcp", "server": "docs", "tool": "search", "input": { "query": format!("needle {m}") } },
                        "output": WORDS,
                    }),
                });
            }
            _ => {
                self.unknown += 1;
                set(if self.unknown % 4 == 1 {
                    json!({
                        "call": { "kind": "unknown", "name": format!("Agent: Read the layout code, part {n}"), "input": { "model": "haiku" } },
                        "subagentRef": format!("chat--sub--{n}"), "subagentStatus": "done", "output": WORDS,
                    })
                } else {
                    json!({ "call": { "kind": "unknown", "name": "TaskUpdate", "input": { "taskId": "3" } } })
                });
            }
        }
        part
    }

    fn text(&mut self, id: String, children: &[String]) -> Value {
        self.texts += 1;
        let n = self.texts;
        let link = match n % 11 {
            3 => format!("\n\nThe rest is in [Lane {n}](zeron-chat:{}).", self.kid(children)),
            _ => String::new(),
        };
        json!({ "kind": "text", "id": id, "text": format!("Part {n} is done. {WORDS}\n\n- the first row stays\n- the second is laid out again\n\n{WORDS}{link}") })
    }

    fn assistant(&mut self, parts: usize, children: &[String]) -> Vec<Value> {
        (0..parts)
            .map(|j| match j {
                _ if j + 1 == parts || j % 40 == 17 => self.text(format!("t{j}"), children),
                _ if j % 7 == 0 => json!({ "kind": "reasoning", "id": format!("r{j}"), "text": format!("Checking part {j}. {WORDS}") }),
                _ => self.tool(format!("k{j}"), children),
            })
            .collect()
    }
}

fn entry(id: String, role: &str, parts: Vec<Value>, status: &str, from: Option<&str>) -> SessionMessageEntry {
    let at: i64 = id[1..].parse::<i64>().unwrap_or(9_999) * 60_000 + 1_000;
    serde_json::from_value(json!({
        "id": id, "role": role, "createdAt": at, "deviceId": "mac", "status": status, "parts": parts, "fromChatId": from,
    }))
    .unwrap()
}

/// `messages` settled messages; `children` are the chats its calls and links name.
pub fn transcript(messages: usize, children: &[String]) -> Vec<Arc<SessionMessageEntry>> {
    let mut made = Made::default();
    let mut answers = 0;
    (0..messages)
        .map(|i| {
            let entry = match TURNS[i % TURNS.len()] {
                b'u' if i % TURNS.len() == 15 && !children.is_empty() => {
                    let kid = made.kid(children);
                    let text = zeron_proto::agent_messages::agent_message("Lane 3", &kid, "The lane is done, its branch is ready.");
                    entry(format!("m{i}"), "user", vec![json!({ "kind": "text", "id": "t0", "text": text })], "complete", Some(&kid))
                }
                b'u' => entry(format!("m{i}"), "user", vec![json!({ "kind": "text", "id": "t0", "text": format!("Question {i}: {WORDS}") })], "complete", None),
                b's' => {
                    let record = json!({ "preTokens": 200_000, "postTokens": 20_000 });
                    let parts = vec![json!({ "kind": "text", "id": "t0", "text": "Compacted" }), json!({ "kind": "compaction", "id": "c0", "record": record })];
                    entry(format!("m{i}"), "system", parts, "complete", None)
                }
                _ => {
                    let parts = if answers % 16 == 12 { LARGE[answers / 16 % LARGE.len()] } else { 20 };
                    answers += 1;
                    entry(format!("m{i}"), "assistant", made.assistant(parts, children), "complete", None)
                }
            };
            Arc::new(entry)
        })
        .collect()
}

/// How many batches the running message takes for five of its parts: a thought and a text in eight each, a call in two.
const BATCHES: usize = 22;

/// The running message after `step` batches: ten settled parts, and what the batches since wrote.
pub fn running(step: usize) -> SessionMessageEntry {
    let mut made = Made { tools: 1, ..Default::default() };
    let (offset, share) = match step % BATCHES {
        r @ 0..8 => (0, r + 1),
        r @ 8..12 => ((r - 6) / 2, r % 2),
        r @ 12..20 => (3, r - 11),
        r => (4, r % 2),
    };
    let last = 10 + step / BATCHES * 5 + offset;
    let grown = |text: String, j: usize| {
        let words: Vec<&str> = text.split(' ').collect();
        words[..if j == last { words.len() * share / 8 } else { words.len() }].join(" ")
    };
    let parts = (0..=last)
        .map(|j| match j % 5 {
            0 => json!({ "kind": "reasoning", "id": format!("r{j}"), "text": grown(format!("Checking part {j}. {WORDS}"), j) }),
            3 => json!({ "kind": "text", "id": format!("t{j}"), "text": grown(format!("Part {j} is done. {WORDS}\n\n{WORDS}"), j) }),
            _ => {
                let mut tool = made.tool(format!("k{j}"), &[]);
                while !matches!(tool["call"]["kind"].as_str(), Some("exec" | "readFile" | "editFile")) {
                    tool = made.tool(format!("k{j}"), &[]);
                }
                if j == last && share == 0 {
                    let call = tool.as_object_mut().unwrap();
                    ["output", "outputBytes", "outputLines", "outputTruncated", "exitCode", "diffStats"].iter().for_each(|k| drop(call.remove(*k)));
                    call.insert("resolved".into(), json!(false));
                }
                tool
            }
        })
        .collect();
    entry("live".into(), "assistant", parts, "streaming", None)
}

/// The first batch of the running message once it has `parts` parts.
pub fn step_at(parts: usize) -> usize {
    parts.saturating_sub(10) / 5 * BATCHES
}

pub fn counts(entries: &[Arc<SessionMessageEntry>]) -> String {
    let parts: Vec<&MessagePart> = entries.iter().flat_map(|e| &e.parts).collect();
    let count = |f: &dyn Fn(&MessagePart) -> bool| parts.iter().filter(|p| f(p)).count();
    format!(
        "{} messages, {} parts: {} tools, {} thoughts, {} texts, {} pages, {} KB",
        entries.len(),
        parts.len(),
        count(&|p| matches!(p, MessagePart::Tool { .. })),
        count(&|p| matches!(p, MessagePart::Reasoning { .. })),
        count(&|p| matches!(p, MessagePart::Text { .. })),
        count(&|p| matches!(p, MessagePart::Tool { html_render: Some(_), .. })),
        entries.iter().map(|e| serde_json::to_vec(e).unwrap().len()).sum::<usize>() / 1000,
    )
}

#[derive(Default)]
pub struct Clock(Vec<Duration>);

impl Clock {
    pub fn time<R>(&mut self, f: impl FnOnce() -> R) -> R {
        let started = Instant::now();
        let out = std::hint::black_box(f());
        self.0.push(started.elapsed());
        out
    }
}

impl std::fmt::Display for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut sorted = self.0.clone();
        sorted.sort();
        let at = |share: usize| sorted.get(sorted.len() * share / 100).map_or(0.0, |d| d.as_secs_f64() * 1e6);
        write!(f, "{:.0}/{:.0}", at(50), at(90))
    }
}
