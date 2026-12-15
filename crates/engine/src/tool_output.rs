use zeron_proto::{TOOL_OUTPUT_CHUNK_BYTES, TOOL_OUTPUT_MAX_BYTES, ToolCall, ToolOutputChunk};

use crate::run_journal::{JournalError, RunJournal, ToolOutputDecision};

#[derive(Debug, thiserror::Error)]
pub enum ToolOutputError {
    #[error("Only a command's output can be shown in full.")]
    NotACommand,
    #[error("This command has no output yet.")]
    NotFinished,
    #[error("This command's whole output isn't kept on the device that ran it.")]
    NotAvailable,
    #[error("That offset isn't inside the output.")]
    BadOffset,
    #[error(transparent)]
    Journal(#[from] JournalError),
}

pub fn journal_chat(doc_id: &str) -> &str {
    doc_id
        .split_once("--sub--")
        .map_or(doc_id, |(chat, _)| chat)
}

pub fn read(
    journal: &RunJournal,
    doc_id: &str,
    tool_id: &str,
    execution_key: &str,
    offset: u64,
) -> Result<ToolOutputChunk, ToolOutputError> {
    if execution_key.is_empty() {
        return Err(ToolOutputError::NotAvailable);
    }
    let chat = journal_chat(doc_id);
    let exchange = journal
        .tool_exchange_for_key(chat, tool_id, execution_key)?
        .ok_or(ToolOutputError::NotAvailable)?;
    if zeron_proto::delegation::is_delegating_command(&exchange.call) {
        return Err(ToolOutputError::NotACommand);
    }
    let result = exchange.result.ok_or(ToolOutputError::NotFinished)?;
    // (Only a command records a decision; an MCP call has one only when suppressed.)
    let (text, lines, trimmed, input) = match &exchange.call {
        ToolCall::Exec { command } => {
            match journal.tool_output_decision(chat, execution_key)? {
                Some(ToolOutputDecision::Allowed) => {}
                Some(ToolOutputDecision::Suppressed) => return Err(ToolOutputError::NotACommand),
                None => return Err(ToolOutputError::NotAvailable),
            }
            match result.output.as_deref().and_then(|output| {
                zeron_doc::command_output_end(command, output, usize::MAX, TOOL_OUTPUT_MAX_BYTES)
            }) {
                Some(end) => (end.text, end.lines, end.truncated, None),
                None => (String::new(), 0, false, None),
            }
        }
        ToolCall::Mcp { input, .. } => {
            if journal.tool_output_decision(chat, execution_key)? == Some(ToolOutputDecision::Suppressed) {
                return Err(ToolOutputError::NotACommand);
            }
            let raw = result.output.as_deref().unwrap_or_default();
            let (raw, trimmed) = match raw.strip_suffix(zeron_proto::MCP_OUTPUT_TRIMMED) {
                Some(head) => (head, true),
                None => (raw, false),
            };
            let text = mcp_text(raw, trimmed);
            let lines = text.lines().count() as u64;
            (text, lines, trimmed, input.as_ref().map(redact_json))
        }
        _ => return Err(ToolOutputError::NotACommand),
    };
    let start = usize::try_from(offset).map_err(|_| ToolOutputError::BadOffset)?;
    if start > text.len() || !text.is_char_boundary(start) {
        return Err(ToolOutputError::BadOffset);
    }
    let mut end = (start + TOOL_OUTPUT_CHUNK_BYTES).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(ToolOutputChunk {
        text: text[start..end].to_owned(),
        next_offset: end as u64,
        done: end == text.len(),
        bytes: text.len() as u64,
        lines,
        trimmed,
        exit_code: result.exit_code,
        input,
    })
}

/// An MCP result as it leaves the host: a JSON one redacted string by string
/// (a secret inside an escaped string has no line of its own), anything else
/// as text.
fn mcp_text(raw: &str, trimmed: bool) -> String {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(value) if !trimmed => {
            let redacted = redact_json(&value);
            // (Written again only when it changed: a map's key order isn't kept.)
            if redacted == value { raw.to_owned() } else { serde_json::to_string_pretty(&redacted).unwrap_or_default() }
        }
        _ => zeron_proto::redact::redact_command_output(raw),
    }
}

fn redact_json(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::String(s) => Value::String(zeron_proto::redact::redact_command_output(s)),
        Value::Array(items) => Value::Array(items.iter().map(redact_json).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), redact_json(v))).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeron_proto::{AgentEvent, DoneStatus};

    fn call(id: &str, call: ToolCall) -> AgentEvent {
        AgentEvent::ToolCall {
            id: id.into(),
            call,
        }
    }

    fn exec(id: &str, command: &str) -> AgentEvent {
        call(
            id,
            ToolCall::Exec {
                command: command.into(),
            },
        )
    }

    fn result(id: &str, output: &str, exit_code: Option<i32>) -> AgentEvent {
        AgentEvent::ToolResult {
            id: id.into(),
            is_error: exit_code.is_some_and(|c| c != 0),
            output: Some(output.into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code,
        }
    }

    fn key_for(tool_id: &str) -> String {
        format!("exec-key-{tool_id}")
    }

    fn journal_raw(events: &[AgentEvent]) -> (tempfile::TempDir, RunJournal) {
        let dir = tempfile::tempdir().unwrap();
        let journal = RunJournal::open(dir.path()).unwrap();
        for event in events {
            let mut inner = event;
            while let AgentEvent::Subagent { event, .. } = inner {
                inner = event;
            }
            let key = match inner {
                AgentEvent::ToolCall { id, .. } | AgentEvent::ToolResult { id, .. } => {
                    Some(key_for(id))
                }
                _ => None,
            };
            journal
                .append_with_execution_key("chat-1", event, key.as_deref())
                .unwrap();
        }
        (dir, journal)
    }

    fn journal(events: &[AgentEvent]) -> (tempfile::TempDir, RunJournal) {
        let (dir, journal) = journal_raw(events);
        for event in events {
            let mut inner = event;
            while let AgentEvent::Subagent { event, .. } = inner {
                inner = event;
            }
            if let AgentEvent::ToolResult { id, .. } = inner {
                journal
                    .record_tool_output_decision("chat-1", &key_for(id), ToolOutputDecision::Allowed)
                    .unwrap();
            }
        }
        (dir, journal)
    }

    fn read_all(journal: &RunJournal, doc: &str, tool: &str) -> (String, ToolOutputChunk, usize) {
        let mut text = String::new();
        let mut offset = 0;
        let mut chunks = 0;
        let key = key_for(tool);
        loop {
            let chunk = read(journal, doc, tool, &key, offset).unwrap();
            chunks += 1;
            text.push_str(&chunk.text);
            offset = chunk.next_offset;
            if chunk.done {
                return (text, chunk, chunks);
            }
            assert!(chunks < 1000, "no end");
        }
    }

    #[test]
    fn an_mcp_result_and_its_input_leave_redacted_with_no_decision_needed() {
        let secret_input = serde_json::json!({ "store": "north", "token": "ghp_abcdefghijklmnopqrstuvwxyz0123456789" });
        let output = r#"{"open":true,"auth":"Bearer sk-ant-api03-abcdefghijklmnop","key":"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----"}"#;
        let big = format!(r#"{{"a":"{}"}}"#, "x".repeat(zeron_proto::MCP_OUTPUT_CAP));
        let mcp = |id: &str| {
            call(
                id,
                ToolCall::Mcp {
                    server: "demo".into(),
                    tool: "shop_status".into(),
                    input: Some(secret_input.clone()),
                },
            )
        };
        let (_dir, journal) = journal_raw(&[
            mcp("m1"),
            result("m1", output, None),
            mcp("m2"),
            result("m2", &zeron_proto::mcp_output_cap(&big).unwrap(), None),
        ]);
        let chunk = read(&journal, "chat-1", "m1", &key_for("m1"), 0).unwrap();
        let input = serde_json::to_string(&chunk.input).unwrap();
        for secret in ["ghp_abcdef", "sk-ant-api03", "b3BlbnNzaC1rZXkt"] {
            assert!(!chunk.text.contains(secret) && !input.contains(secret), "{secret} survived: {} {input}", chunk.text);
        }
        let parsed: serde_json::Value = serde_json::from_str(&chunk.text).unwrap_or_else(|e| panic!("still JSON: {e}: {}", chunk.text));
        assert_eq!((parsed["open"].as_bool(), chunk.input.as_ref().map(|i| i["store"].clone())), (Some(true), Some("north".into())));
        assert!(!chunk.trimmed);
        let (text, last, _) = read_all(&journal, "chat-1", "m2");
        assert!(last.trimmed && !text.ends_with(zeron_proto::MCP_OUTPUT_TRIMMED) && text.starts_with(r#"{"a":"xxx"#));
    }

    #[test]
    fn a_commands_whole_output_round_trips_from_the_journal() {
        let output: String = (1..=300)
            .map(|i| format!("test case_{i} ... ok\n"))
            .collect();
        let (_dir, journal) = journal(&[
            exec("t1", "cargo test"),
            AgentEvent::TextDelta {
                text: "t1 is mentioned here".into(),
            },
            result("t1", &output, Some(0)),
            AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: None,
            },
        ]);
        let (text, last, chunks) = read_all(&journal, "chat-1", "t1");
        assert_eq!(chunks, 1);
        assert_eq!(text, output.trim_end());
        assert_eq!(last.lines, 300);
        assert_eq!(last.bytes, text.len() as u64);
        assert_eq!(last.exit_code, Some(0));
        assert!(!last.trimmed);
        let tail = zeron_doc::command_output_tail("cargo test", &output).unwrap();
        assert_eq!(tail.text.lines().count(), zeron_doc::COMMAND_TAIL_MAX_LINES);
        assert_eq!(tail.lines, last.lines);
    }

    #[test]
    fn the_newest_call_and_result_win_and_subagent_tools_are_found() {
        let (_dir, journal) = journal(&[
            exec("t1", "make"),
            result("t1", "first", Some(2)),
            exec("t1", "make all"),
            result("t1", "second", Some(0)),
            AgentEvent::Subagent {
                parent_tool_use_id: "spawn".into(),
                event: Box::new(exec("s1", "ls")),
            },
            AgentEvent::Subagent {
                parent_tool_use_id: "spawn".into(),
                event: Box::new(result("s1", "a.rs\nb.rs\n", Some(0))),
            },
        ]);
        let chunk = read(&journal, "chat-1", "t1", &key_for("t1"), 0).unwrap();
        assert_eq!((chunk.text.as_str(), chunk.exit_code), ("second", Some(0)));
        let chunk = read(&journal, "chat-1--sub--spawn", "s1", &key_for("s1"), 0).unwrap();
        assert_eq!(chunk.text, "a.rs\nb.rs");
        assert_eq!(journal_chat("chat-1--sub--spawn--sub--x"), "chat-1");
    }

    #[test]
    fn the_output_is_redacted_before_it_leaves_the_host() {
        let output = "cloning https://bob:hunter2@example.com/repo.git\n\
                      GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789\n\
                      curl -H 'Authorization: Bearer sk-ant-api03-abcdefghijklmnop'\n\
                      -----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n\
                      done\n";
        let (_dir, journal) = journal(&[exec("t1", "./deploy.sh"), result("t1", output, Some(0))]);
        let (text, _, _) = read_all(&journal, "chat-1", "t1");
        for secret in ["hunter2", "ghp_abcdef", "sk-ant-api03", "b3BlbnNzaC1rZXkt"] {
            assert!(!text.contains(secret), "{secret} survived: {text}");
        }
        assert!(text.contains("[private key redacted]"), "{text}");
        assert!(text.ends_with("done"));
        assert_eq!(
            text,
            zeron_proto::redact::redact_command_output(output).trim_end()
        );
    }

    #[test]
    fn a_command_that_prints_secrets_answers_only_the_withheld_note() {
        let (_dir, journal) = journal(&[
            exec("t1", "/usr/bin/zsh -lc 'cat .env.local'"),
            result(
                "t1",
                "STRIPE_KEY=sk_live_abc\nDB=postgres://u:p@h/db\n",
                Some(0),
            ),
        ]);
        let chunk = read(&journal, "chat-1", "t1", &key_for("t1"), 0).unwrap();
        assert_eq!(chunk.text, zeron_proto::redact::SECRET_OUTPUT_WITHHELD);
        assert!(chunk.done && !chunk.trimmed);
        assert_eq!(chunk.exit_code, Some(0));
    }

    #[test]
    fn another_tools_output_is_refused() {
        let (_dir, journal) = journal(&[
            call(
                "r1",
                ToolCall::ReadFile {
                    path: "/w/.env".into(),
                },
            ),
            result("r1", "SECRET=1", None),
        ]);
        assert!(matches!(
            read(&journal, "chat-1", "r1", &key_for("r1"), 0),
            Err(ToolOutputError::NotACommand)
        ));
    }

    #[test]
    fn a_big_output_comes_in_chunks_ending_on_characters_and_keeps_its_last_megabyte() {
        let line = format!("{}\n", "é ".repeat(60));
        let output = line.repeat(TOOL_OUTPUT_MAX_BYTES / line.len() + 500);
        let (_dir, journal) = journal(&[exec("t1", "yes é"), result("t1", &output, Some(0))]);
        let first = read(&journal, "chat-1", "t1", &key_for("t1"), 0).unwrap();
        assert!(!first.done && first.text.len() <= TOOL_OUTPUT_CHUNK_BYTES);
        let (text, last, chunks) = read_all(&journal, "chat-1", "t1");
        assert!(last.trimmed);
        assert!(text.len() <= TOOL_OUTPUT_MAX_BYTES);
        assert_eq!(last.bytes, text.len() as u64);
        assert!(text.starts_with("é "), "starts on a whole line");
        assert!(output.trim_end().ends_with(&text));
        assert!(chunks >= text.len().div_ceil(TOOL_OUTPUT_CHUNK_BYTES));
        assert!(matches!(
            read(&journal, "chat-1", "t1", &key_for("t1"), 1),
            Err(ToolOutputError::BadOffset)
        ));
        assert!(matches!(
            read(&journal, "chat-1", "t1", &key_for("t1"), last.bytes + 1),
            Err(ToolOutputError::BadOffset)
        ));
    }

    #[test]
    fn a_missing_journal_or_call_or_result_says_so() {
        let (_dir, journal) = journal(&[exec("t1", "sleep 100")]);
        assert!(matches!(
            read(&journal, "old-chat", "t1", &key_for("t1"), 0),
            Err(ToolOutputError::NotAvailable)
        ));
        assert!(matches!(
            read(&journal, "chat-1", "t9", &key_for("t9"), 0),
            Err(ToolOutputError::NotAvailable)
        ));
        assert!(matches!(
            read(&journal, "chat-1", "t1", &key_for("t1"), 0),
            Err(ToolOutputError::NotFinished)
        ));
        assert_eq!(
            ToolOutputError::NotAvailable.to_string(),
            "This command's whole output isn't kept on the device that ran it."
        );
    }

    #[test]
    fn a_command_that_printed_nothing_answers_empty_and_done() {
        let (_dir, journal) = journal(&[exec("t1", "true"), result("t1", "  \n", Some(0))]);
        let chunk = read(&journal, "chat-1", "t1", &key_for("t1"), 0).unwrap();
        assert!(chunk.text.is_empty() && chunk.done);
        assert_eq!((chunk.bytes, chunk.lines), (0, 0));
    }

    #[test]
    fn zeron_cli_commands_allow_redacted_full_output_reads() {
        let (_dir, journal) = journal(&[
            exec("t1", r#"zeron tool call list_devices"#),
            result(
                "t1",
                "ubuntu-xeon online\nAuthorization: Bearer sk-secret-123456\n",
                Some(0),
            ),
        ]);
        let chunk = read(&journal, "chat-1", "t1", &key_for("t1"), 0).unwrap();
        assert!(chunk.text.contains("ubuntu-xeon online"), "{}", chunk.text);
        assert!(!chunk.text.contains("sk-secret-123456"), "{}", chunk.text);
        assert_eq!(chunk.exit_code, Some(0));
    }

    #[test]
    fn zeron_delegation_exec_stays_suppressed_even_when_journal_allowed() {
        let (_dir, journal) = journal(&[
            exec(
                "t1",
                r#"zeron tool call send_message '{"chat":"c1","message":"private body"}'"#,
            ),
            result("t1", "PRIVATE_DELEGATION_RESULT", Some(0)),
            exec(
                "t2",
                r#"bash -c 'zeron tool call create_chat "{\"prompt\":\"secret task\"}"'"#,
            ),
            result("t2", "PRIVATE_WRAPPED_RESULT", Some(0)),
        ]);
        assert!(matches!(
            read(&journal, "chat-1", "t1", &key_for("t1"), 0),
            Err(ToolOutputError::NotACommand)
        ));
        assert!(matches!(
            read(&journal, "chat-1", "t2", &key_for("t2"), 0),
            Err(ToolOutputError::NotACommand)
        ));
    }

    #[test]
    fn pending_suppressed_and_corrupt_decisions_fail_closed() {
        let (dir, journal) = journal_raw(&[
            exec("t-pending", "./opaque-wrapper.sh"),
            result("t-pending", "PRIVATE_WRAPPER_OUTPUT", Some(0)),
        ]);
        let k_pending = key_for("t-pending");
        assert!(matches!(
            read(&journal, "chat-1", "t-pending", &k_pending, 0),
            Err(ToolOutputError::NotAvailable)
        ));

        journal
            .record_tool_output_decision("chat-1", &k_pending, ToolOutputDecision::Suppressed)
            .unwrap();
        assert!(matches!(
            read(&journal, "chat-1", "t-pending", &k_pending, 0),
            Err(ToolOutputError::NotACommand)
        ));

        let k_mono = key_for("t-mono");
        journal
            .append_with_execution_key("chat-1", &exec("t-mono", "./earlier.sh"), Some(&k_mono))
            .unwrap();
        journal
            .append_with_execution_key(
                "chat-1",
                &result("t-mono", "EARLIER_SECRET", Some(0)),
                Some(&k_mono),
            )
            .unwrap();
        journal
            .record_tool_output_decision("chat-1", &k_mono, ToolOutputDecision::Allowed)
            .unwrap();
        assert!(read(&journal, "chat-1", "t-mono", &k_mono, 0).is_ok());
        journal
            .record_tool_output_decision("chat-1", &k_mono, ToolOutputDecision::Suppressed)
            .unwrap();
        assert!(matches!(
            read(&journal, "chat-1", "t-mono", &k_mono, 0),
            Err(ToolOutputError::NotACommand)
        ));

        std::fs::write(dir.path().join("chat-1.tool-policy"), "{corrupt\n").unwrap();
        assert!(matches!(
            read(&journal, "chat-1", "t-mono", &k_mono, 0),
            Err(ToolOutputError::Journal(_))
        ));
    }

    #[test]
    fn reused_tool_id_across_subagents_and_runs_requires_matching_execution_key() {
        let dir = tempfile::tempdir().unwrap();
        let journal = RunJournal::open(dir.path()).unwrap();

        journal
            .append_with_execution_key(
                "chat-1",
                &AgentEvent::Subagent {
                    parent_tool_use_id: "sub-a".into(),
                    event: Box::new(exec("call_1", "echo from-sub-a")),
                },
                Some("key-sub-a"),
            )
            .unwrap();
        journal
            .append_with_execution_key(
                "chat-1",
                &AgentEvent::Subagent {
                    parent_tool_use_id: "sub-a".into(),
                    event: Box::new(result("call_1", "PUBLIC_SUB_A", Some(0))),
                },
                Some("key-sub-a"),
            )
            .unwrap();
        journal
            .record_tool_output_decision("chat-1", "key-sub-a", ToolOutputDecision::Allowed)
            .unwrap();

        journal
            .append_with_execution_key(
                "chat-1",
                &AgentEvent::Subagent {
                    parent_tool_use_id: "sub-b".into(),
                    event: Box::new(exec("call_1", "./opaque-sub-b.sh")),
                },
                Some("key-sub-b"),
            )
            .unwrap();
        journal
            .append_with_execution_key(
                "chat-1",
                &AgentEvent::Subagent {
                    parent_tool_use_id: "sub-b".into(),
                    event: Box::new(result("call_1", "PRIVATE_SUB_B_SECRET", Some(0))),
                },
                Some("key-sub-b"),
            )
            .unwrap();

        let chunk_a = read(&journal, "chat-1--sub--sub-a", "call_1", "key-sub-a", 0).unwrap();
        assert_eq!(chunk_a.text, "PUBLIC_SUB_A");

        assert!(matches!(
            read(&journal, "chat-1--sub--sub-b", "call_1", "key-sub-b", 0),
            Err(ToolOutputError::NotAvailable)
        ));

        assert!(matches!(
            read(&journal, "chat-1--sub--sub-b", "call_1", "", 0),
            Err(ToolOutputError::NotAvailable)
        ));
    }
}
