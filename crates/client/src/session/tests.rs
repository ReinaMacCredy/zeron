use std::sync::Arc;
use std::time::{Duration, Instant};

use zeron_doc::{
    MessagePart, MessageRole, SessionCommandEntry, SessionCommandPayload, SessionCommandStatus,
    SessionMessageEntry,
};
use zeron_proto::control::ControlState;
use zeron_proto::{UserInputKind, UserInputQuestion};

use super::{Entry, SessionHandle, open_input};
use crate::config::{ClientConfig, Credentials, DemoOptions, StreamSpeed};
use crate::events::NullListener;
use crate::{Client, NewSession, SendRequest, SessionTarget};

#[path = "long_chat.rs"]
mod long_chat;

fn demo(computer_still: bool) -> (Client, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = ClientConfig::new("https://edge.invalid", dir.path());
    config.device_id = "ios-test".into();
    config.device_name = "Test iPhone".into();
    let options = DemoOptions {
        stream_speed: StreamSpeed::Fast,
        computer_still,
        ..Default::default()
    };
    let client = Client::new(config, Credentials::Demo(options), Arc::new(NullListener)).unwrap();
    (client, dir)
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn question(id: &str, consent: bool) -> UserInputQuestion {
    UserInputQuestion {
        note: None,
        approval: false,
        id: id.into(),
        header: "H".into(),
        question: "Q".into(),
        options: vec!["a".into(), "b".into()],
        multi_select: false,
        kind: consent.then_some(UserInputKind::Consent {
            scope: zeron_proto::computer::ComputerConsentScope::Task,
            app: None,
            tool: None,
            params: None,
        }),
        prefill: None,
        multiline: false,
        action: None,
        details: Vec::new(),
        allow_note: false,
        quick: false,
    }
}

fn input(request_id: &str, consent: bool) -> MessagePart {
    MessagePart::Input {
        id: request_id.into(),
        request_id: request_id.into(),
        questions: vec![question("q", consent)],
        resolved: false,
        answers: None,
        asked_at_ms: None,
        answered_at_ms: None,
    }
}

fn entry(parts: Vec<MessagePart>) -> Arc<Entry> {
    Arc::new(Entry {
        id: "m1".into(),
        rev: 1,
        message: Arc::new(SessionMessageEntry {
            id: "m1".into(),
            role: MessageRole::Assistant,
            parts,
            created_at: 1,
            device_id: "mac".into(),
            status: None,
            continuation_of: None,
            duration_ms: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
        }),
        echo: None,
        append: None,
    })
}

#[test]
fn a_consent_question_never_takes_the_composer() {
    assert_eq!(open_input(&[entry(vec![input("consent", true)])], &[], 0), None);
    let both = open_input(&[entry(vec![input("plain", false), input("consent", true)])], &[], 0);
    assert_eq!(both.map(|i| i.request_id), Some("plain".to_owned()));
}

#[test]
fn a_question_is_answered_until_its_answer_is_lost() {
    let answer = |request_id: &str, status| SessionCommandEntry {
        id: "c1".into(),
        payload: SessionCommandPayload::RespondInput {
            request_id: request_id.into(),
            answers: Vec::new(),
        },
        issued_by: "phone".into(),
        issued_at: 0,
        based_on: None,
        expires_at: Some(100),
        status,
        resolution: None,
        computer_generation: None,
    };
    let answered = |commands: &[SessionCommandEntry], now| {
        open_input(&[entry(vec![input("r", false)])], commands, now).unwrap().answered
    };
    assert!(!answered(&[], 1));
    assert!(answered(&[answer("r", SessionCommandStatus::Pending)], 1));
    assert!(answered(&[answer("r", SessionCommandStatus::Applied)], 200));
    assert!(!answered(&[answer("r", SessionCommandStatus::Pending)], 200));
    assert!(!answered(&[answer("r", SessionCommandStatus::Rejected)], 1));
    assert!(!answered(&[answer("before", SessionCommandStatus::Applied)], 1));
}

#[test]
fn only_an_approval_that_deletes_pushes_or_changes_files_is_destructive() {
    let destructive = |approval: bool, header: &str, text: &str| {
        let mut ask = question("q", false);
        ask.approval = approval;
        ask.header = header.into();
        ask.question = text.into();
        let part = MessagePart::Input {
            id: "r".into(),
            request_id: "r".into(),
            questions: vec![ask],
            resolved: false,
            answers: None,
            asked_at_ms: None,
            answered_at_ms: None,
        };
        open_input(&[entry(vec![part])], &[], 0).unwrap().destructive
    };
    assert!(destructive(
        true,
        "Allow Bash?",
        "Claude wants to use Bash: git push origin release"
    ));
    assert!(destructive(
        true,
        "Approve file change",
        "Codex wants to change 2 files"
    ));
    let command = |run: &str| {
        destructive(true, "Approve command", &format!("Codex wants to run `{run}`. Allow it?"))
    };
    for run in [
        "echo `git push`",
        "git reset --hard HEAD~1",
        "git -C app clean -fd",
        "git checkout -- src/main.rs",
        "git restore .",
        "git stash drop",
        "git branch -D old",
        "mv a.txt b.txt",
        "truncate -s 0 app.log",
        "dd if=/dev/zero of=disk.img",
        "sed -i '' s/a/b/ a.txt",
        "sed -E --in-place=.bak s/a/b/ a.txt",
        "perl -pi -e s/a/b/ a.txt",
        "cargo test 2>&1 | tee out.log",
        "echo hi > a.txt",
        "echo hi >>a.txt",
        "cargo test >& out.log",
        "cargo test 2>/dev/null >out.log",
        "cat <<EOF > a.txt\nhi\nEOF",
        "psql -c 'DROP TABLE users'",
    ] {
        assert!(command(run), "{run}");
    }
    for run in [
        "cargo test -p zeron-mobile",
        "cargo test 2>&1 | tail -20",
        "npm run build > /dev/null 2>&1",
        "make -j8 &>/dev/null; echo done >&2",
        "cargo check 2>/dev/null",
        "dotnet test > $null",
        "sed -n 1,5p a.txt",
        "git status --short",
        "git branch --show-current",
    ] {
        assert!(!command(run), "{run}");
    }
    assert!(!destructive(false, "Cleanup", "Delete the old branch?"));
}

fn generation(session: &SessionHandle, kind: &str) -> Option<Option<u64>> {
    session
        .core
        .doc()
        .read_commands()
        .unwrap()
        .into_iter()
        .find(|command| {
            matches!(
                (&command.payload, kind),
                (SessionCommandPayload::Run { .. }, "run")
                    | (SessionCommandPayload::Steer { .. }, "steer")
                    | (SessionCommandPayload::RespondInput { .. }, "respondInput")
                    | (SessionCommandPayload::Interrupt { .. }, "interrupt")
            )
        })
        .map(|command| command.computer_generation)
}

#[test]
fn run_steer_and_queue_rows_carry_the_chats_computer_generation() {
    // chat-blog's host is offline in the demo, so nothing consumes the ledger.
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-blog").unwrap();
    session.core.doc().set_computer_generation(3).unwrap();
    session
        .send(SendRequest::text("/computer-use open Calculator"))
        .unwrap();
    session
        .core
        .queue_command(
            "ios-test",
            SessionCommandPayload::Steer {
                prompt: "/computer-use and press 2".into(),
                message_id: Some("m-steer".into()),
            },
        )
        .unwrap();
    session.respond_input("req", Vec::new()).unwrap();
    session.interrupt().unwrap();
    session
        .enqueue("/computer-use later", Vec::new(), true)
        .unwrap();

    assert_eq!(generation(&session, "run"), Some(Some(3)));
    assert_eq!(generation(&session, "steer"), Some(Some(3)));
    assert_eq!(
        generation(&session, "respondInput"),
        Some(None),
        "the engine stamps messages only"
    );
    assert_eq!(generation(&session, "interrupt"), Some(None));
    let queue = session.core.doc().read_queue().unwrap();
    assert_eq!(queue[0].computer_generation, Some(3));
}

#[test]
fn a_queued_message_to_an_agent_shows_her_words_only() {
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-blog").unwrap();
    let ask =
        zeron_proto::agent_messages::relay_message("a1", "Label Orion", "Use the Latin names");
    for (id, engine_sent) in [("q-relay", true), ("q-typed", false)] {
        let mut row = zeron_doc::QueuedMessage::new(id, ask.clone(), "mac");
        row.engine_sent = engine_sent;
        row.hold_for_turn_end = true;
        session.core.doc().push_queued(&row).unwrap();
    }
    session.core.refresh();
    wait_for("the queue", || session.composer().queue.len() == 2);
    let shown: Vec<String> = session
        .composer()
        .queue
        .iter()
        .map(|q| q.visible_text.clone())
        .collect();
    assert_eq!(shown, ["Use the Latin names".to_owned(), ask]);
}

#[test]
fn a_run_carries_the_chats_permission_mode() {
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-blog").unwrap();
    let mut config = client.session_config("chat-blog").unwrap();
    config.access = zeron_proto::AccessMode::Supervised;
    client.set_session_config("chat-blog", &config).unwrap();
    wait_for("the config", || {
        client
            .session_config("chat-blog")
            .is_some_and(|c| c.access == zeron_proto::AccessMode::Supervised)
    });
    session.send(SendRequest::text("hello")).unwrap();
    let run = session
        .core
        .doc()
        .read_commands()
        .unwrap()
        .into_iter()
        .find_map(|command| match command.payload {
            SessionCommandPayload::Run { request, .. } => Some(request),
            _ => None,
        })
        .unwrap();
    assert_eq!(run.access, zeron_proto::AccessMode::Supervised);
    assert!(!run.auto_approve);
}

#[test]
fn a_consent_answer_settles_the_card_once() {
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-computer").unwrap();
    wait_for("the fixture", || session.snapshot().transcript_len > 0);
    assert_eq!(
        session.composer().open_input,
        None,
        "a consent card is answered in the transcript"
    );
    let request = "computer-consent-demo-task";
    assert!(session.answer_consent(request, "consent", "Allow").unwrap());
    assert!(!session.answer_consent(request, "consent", "Deny").unwrap());
    let sent = session.snapshot().input_answers.get(request).cloned();
    assert_eq!(
        sent.map(|answers| answers[0].labels.clone()),
        Some(vec!["Allow".to_owned()])
    );
    let answers = session
        .core
        .doc()
        .read_commands()
        .unwrap()
        .into_iter()
        .filter(|c| matches!(&c.payload, SessionCommandPayload::RespondInput { request_id, .. } if request_id == request))
        .count();
    assert_eq!(answers, 1, "a second tap on a settled card sends nothing");
    wait_for("the host folds the answer", || {
        session.snapshot().transcript().iter().any(|entry| {
            entry.message.parts.iter().any(|part| {
                matches!(part, MessagePart::Input { request_id, resolved: true, answers: Some(_), .. } if request_id == request)
            })
        })
    });
}

fn control_state(session: &SessionHandle, turn: &str) -> Option<ControlState> {
    session.snapshot().controls.get(turn).map(|control| control.state)
}

#[test]
fn a_chat_on_screen_has_its_live_run_and_asks_once_for_an_older_one() {
    let runtime = crate::runtime::shared();
    let (client, _dir) = demo(true);
    let session = client.open_session("chat-browser").unwrap();
    wait_for("the host", || session.composer().host.online);
    session.want_control("m1");
    assert!(session.snapshot().controls.is_empty(), "nothing is asked of a host that has not answered the watch");
    session.set_view_attached(true);
    wait_for("the live run", || control_state(&session, "m3") == Some(ControlState::Asking));
    wait_for("the older run", || control_state(&session, "m1") == Some(ControlState::Done));
    let first = runtime.block_on(session.control_picture("m1", 0)).unwrap().unwrap();
    assert_eq!(&first[1..4], b"PNG");
    let again = runtime.block_on(session.control_picture("m1", 0)).unwrap().unwrap();
    assert!(Arc::ptr_eq(&first, &again), "a step's picture is fetched once");

    session.answer_consent("browser-consent-demo", "consent", "Allow").unwrap();
    wait_for("the run", || control_state(&session, "m3") == Some(ControlState::Done));
    let done = session.snapshot().controls["m3"].clone();
    assert_eq!(done.steps.len(), 6);
    assert_eq!(done.steps[2].label, "Clicked “Ceramic mug”");
}

#[test]
fn a_turn_the_host_moved_on_from_is_never_left_running() {
    let (client, _dir) = demo(true);
    let session = client.open_session("chat-computer").unwrap();
    wait_for("the host", || session.composer().host.online);
    session.set_view_attached(true);
    wait_for("the live run", || control_state(&session, "m1") == Some(ControlState::Running));
    let mut next = (*session.snapshot().controls["m1"]).clone();
    next.turn = "m9".into();
    session.core.set_control(Some(next));
    wait_for("both turns", || control_state(&session, "m9") == Some(ControlState::Running));
    assert_eq!(control_state(&session, "m1"), Some(ControlState::Done));
    session.core.set_control(None);
    wait_for("a restarted host", || control_state(&session, "m9") == Some(ControlState::Done));
}

fn park_on_background_agent(session: &SessionHandle, held_by_subagents: bool) {
    let chat_id = session.core.chat_id.clone();
    let host = session.composer().host.device_id.clone();
    session
        .core
        .client()
        .unwrap()
        .registry_write(|doc| {
            doc.upsert_session(&zeron_proto::Session {
                blocked_on_wait: false,
                goal: None,
                last_completed_turn: None,
                running_subagents: 1,
                running_subagent_models: Vec::new(),
                compact_plan: None,
                compact_hold: None,
                chat_id,
                device_id: host,
                status: zeron_proto::SessionStatus::Working,
                started_at: Some(chrono::Utc::now()),
                updated_at: chrono::Utc::now(),
                held_by_subagents,
                compacting: false,
                background_tasks: Vec::new(),
                last_turn_outcome: None,
                terminal_activity: None,
                waiting: None,
            })
        })
        .unwrap();
}

#[test]
fn a_turn_parked_on_a_background_agent_takes_a_send_not_a_queue_row() {
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-deploy").unwrap();
    wait_for("the host", || session.composer().host.online);
    park_on_background_agent(&session, true);
    wait_for("the Working dot", || {
        session.composer().live.indicator == zeron_proto::ChatIndicator::Working
    });
    assert!(
        !session.snapshot().working,
        "no Working… row for a parked turn"
    );
    assert!(!session.composer().live.turn_running);
    assert!(
        !session.composer().live.can_interrupt,
        "a parked turn has no in-flight turn to stop (subagents stop from their pill)"
    );
    assert!(
        session.composer().compact_blocked.is_none(),
        "a parked turn does not block compaction"
    );
    let outcome = session.send(SendRequest::text("next")).unwrap();
    assert!(
        matches!(outcome, crate::SendOutcome::Started { .. }),
        "the desktop sends into a parked turn: {outcome:?}"
    );
    assert!(session.core.doc().read_queue().unwrap().is_empty());

    let (client, _dir) = demo(false);
    let session = client.open_session("chat-deploy").unwrap();
    wait_for("the host", || session.composer().host.online);
    park_on_background_agent(&session, false);
    wait_for("the running turn", || session.composer().live.turn_running);
    assert!(session.composer().live.can_interrupt);
    wait_for("the Working… row", || session.snapshot().working);
    let outcome = session.send(SendRequest::text("next")).unwrap();
    assert!(
        matches!(outcome, crate::SendOutcome::Queued { .. }),
        "a live turn still queues: {outcome:?}"
    );
}

fn revoked_notes(session: &SessionHandle) -> usize {
    session
        .snapshot()
        .transcript()
        .iter()
        .filter(|entry| {
            entry.message.parts.iter().any(|part| {
                matches!(part, MessagePart::Text { text, .. } if text == zeron_proto::computer::cards::COMPUTER_DESKTOP_REVOKED_NOTE)
            })
        })
        .count()
}

#[test]
fn stop_ends_this_chats_run_and_not_its_turn() {
    let runtime = crate::runtime::shared();
    let (client, _dir) = demo(true);
    let session = client.open_session("chat-computer").unwrap();
    wait_for("the host", || session.composer().host.online);
    session.set_view_attached(true);
    wait_for("the live run", || control_state(&session, "m1") == Some(ControlState::Running));
    runtime.block_on(session.stop_control()).unwrap();
    wait_for("the stop", || control_state(&session, "m1") == Some(ControlState::Stopped));
    assert!(session.composer().live.turn_running);
}

#[test]
fn the_mac_page_stop_revokes_every_live_chat_on_that_mac() {
    let runtime = crate::runtime::shared();
    let (client, _dir) = demo(true);
    let session = client.open_session("chat-computer").unwrap();
    wait_for("the host", || session.composer().host.online);
    let host = session.composer().host.device_id.clone();
    let page = runtime.block_on(client.host_page(&host, "mac")).unwrap();
    let stop = page
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .find(|row| row.id == "stop-computer")
        .expect("the Stop row");
    assert_eq!(
        stop.kind,
        crate::host_settings::RowKind::Action { destructive: true }
    );
    let confirm = stop.actions.iter().find(|a| a.id == stop.id).unwrap();
    assert_eq!(
        confirm.confirm,
        Some(format!("Stop computer use on {}?", page.title))
    );
    session.set_view_attached(true);
    wait_for("the live run", || control_state(&session, "m1") == Some(ControlState::Running));
    let before = revoked_notes(&session);
    runtime
        .block_on(client.host_action(&host, "mac", "stop-computer", None))
        .unwrap();
    wait_for("the stop", || control_state(&session, "m1") == Some(ControlState::Stopped));
    wait_for("the revoked note", || revoked_notes(&session) == before + 1);
    let linux = client
        .workspace()
        .devices
        .iter()
        .find(|d| d.platform == "linux")
        .map(|d| d.id.clone())
        .expect("the demo has a Linux host");
    let page = runtime.block_on(client.host_page(&linux, "mac")).unwrap();
    assert!(
        page.sections
            .iter()
            .flat_map(|s| &s.rows)
            .all(|row| row.id != "stop-computer"),
        "a host that cannot run computer use offers no Stop"
    );
}

#[test]
fn terminals_and_project_actions_come_from_the_chats_host() {
    use zeron_proto::TerminalColor;
    let runtime = crate::runtime::shared();
    let (client, _dir) = demo(false);
    let session = client.open_session("chat-computer").unwrap();
    wait_for("the host", || session.composer().host.online);
    let terminals = runtime.block_on(session.list_terminals()).unwrap();
    assert_eq!(terminals.len(), 1);
    let screen = runtime
        .block_on(session.read_terminal(&terminals[0].id))
        .unwrap();
    assert_eq!(screen.lines.len(), screen.styled_lines.len());
    assert!(
        screen
            .styled_lines
            .iter()
            .flatten()
            .any(|run| run.bold && run.fg == Some(TerminalColor::Indexed(1))),
        "the host's colours travel with the text"
    );

    let actions = runtime
        .block_on(session.list_project_actions())
        .unwrap()
        .expect("chat-computer has a project");
    let names: Vec<&str> = actions.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Dev server", "Test", "Lint"]);
    let run = runtime
        .block_on(session.run_project_action("act-lint", 120, 32))
        .unwrap();
    assert_eq!(run.action_name, "Lint");
    let newest = |session: &SessionHandle| {
        runtime
            .block_on(session.list_terminals())
            .unwrap()
            .remove(0)
    };
    let tab = newest(&session);
    assert_eq!(
        (tab.id.as_str(), tab.title.as_deref()),
        (run.terminal.id.as_str(), Some("Lint"))
    );
    assert_eq!(tab.exit_code, None, "a run starts out running");
    wait_for("the run to exit", || newest(&session).exit_code == Some(1));

    let other = client.open_session("chat-veil").unwrap();
    wait_for("the host", || other.composer().host.online);
    assert!(
        runtime
            .block_on(other.read_terminal(&terminals[0].id))
            .is_err(),
        "a terminal belongs to its chat"
    );
}

#[test]
fn what_a_chat_keeps_of_its_messages_is_what_a_whole_reading_finds() {
    use super::transcript::{Dirty, Tracker};
    let (client, _dir) = demo(false);
    let id = client.new_thread("chat-veil").unwrap();
    let session = client.open_session(&id).unwrap();
    let core = &session.core;
    let step = |what: &str| {
        core.refresh();
        let read = || {
            core.recompute_composer(&client.inner);
            let messages: Vec<_> = super::lock(&core.state).tracker.entries().iter().map(|e| e.message.clone()).collect();
            (messages, session.composer().open_input.clone(), session.background_roster())
        };
        let kept = read();
        let mut whole = Tracker::new();
        whole.refresh(core.doc().doc(), &Dirty::all());
        let tracker = std::mem::replace(&mut super::lock(&core.state).tracker, whole);
        let anew = read();
        super::lock(&core.state).tracker = tracker;
        assert!(kept.0 == anew.0, "{what}: the messages");
        assert_eq!(kept.1, anew.1, "{what}: the question");
        assert_eq!(kept.2, anew.2, "{what}: the roster");
        (kept.1.map(|open| open.request_id), kept.2.agents.iter().filter(|a| a.state == zeron_proto::background::RunState::Working).count())
    };
    let write = |entries: &[Arc<SessionMessageEntry>]| entries.iter().for_each(|entry| core.doc().push_message(entry).unwrap());
    write(&long_chat::transcript(20, &[]));
    assert_eq!(step("the first copy"), (None, 0));
    let mut state = zeron_doc::SegmentWriter::begin(core.doc(), "live", "mac", 1).unwrap().into_state();
    let mut sync = |parts: &[MessagePart]| {
        let mut writer = zeron_doc::SegmentWriter::resume(core.doc(), state.0, std::mem::take(&mut state.1));
        writer.sync(parts).unwrap();
        state = writer.into_state();
    };
    for batch in 0..30 {
        sync(&long_chat::running(batch).parts);
        assert_eq!(step("a batch"), (None, 0));
    }
    let agent = |status: &str| -> MessagePart {
        serde_json::from_value(serde_json::json!({
            "kind": "tool", "id": "agent", "resolved": status != "running", "isError": false, "subagentRef": "sub-1", "subagentStatus": status,
            "call": { "kind": "unknown", "name": "Agent: Read the rows", "input": {} },
        }))
        .unwrap()
    };
    let mut parts = long_chat::running(30).parts;
    parts.push(agent("running"));
    sync(&parts);
    assert_eq!(step("a subagent starts"), (None, 1));
    parts.push(input("q0", false));
    sync(&parts);
    assert_eq!(step("a question is asked"), (Some("q0".into()), 1));
    let at = parts.len() - 2;
    parts[at] = agent("done");
    sync(&parts);
    assert_eq!(step("the subagent is done"), (Some("q0".into()), 0));
    let answers = [zeron_proto::UserInputAnswer { question_id: "q".into(), labels: vec!["a".into()], note: None }];
    core.doc().resolve_input("q0", Some(&answers), 2).unwrap();
    assert_eq!(step("the question is answered"), (None, 0));
    let mut asked = (*long_chat::transcript(1, &[])[0]).clone();
    asked.id = "next".into();
    write(&[Arc::new(asked)]);
    step("the person asks on");
    core.doc().doc().get_list("messages").delete(3, 2).unwrap();
    core.doc().doc().commit();
    step("two messages are removed");
}

#[test]
#[ignore]
fn bench_batches_into_a_long_chat() {
    use long_chat::Clock;
    println!("p50/p90 in us per streamed batch");
    for (messages, others, written) in [(20, 0, 0), (68, 0, 0), (272, 0, 0), (272, 600, 0), (20, 0, 430), (272, 0, 430)] {
        let (client, _dir) = demo(false);
        let device_id = client.chat("chat-veil").unwrap().device_id;
        for _ in 0..others {
            client.create_session(NewSession { target: SessionTarget::Projectless { device_id: device_id.clone() }, config: None, branch: None, cwd: None, title: None }).unwrap();
        }
        let id = client.new_thread("chat-veil").unwrap();
        let session = client.open_session(&id).unwrap();
        let core = &session.core;
        let entries = long_chat::transcript(messages, &[]);
        entries.iter().for_each(|entry| core.doc().push_message(entry).unwrap());
        let mut state = zeron_doc::SegmentWriter::begin(core.doc(), "live", "mac", 1).unwrap().into_state();
        let start = long_chat::step_at(written);
        core.refresh();
        session.background_roster();
        core.refresh();
        let [mut refresh, mut composer, mut roster, mut again] = [(); 4].map(|_| Clock::default());
        let decodes = super::lock(&core.state).tracker.decodes;
        let batches = 110;
        for step in start..start + batches {
            let mut writer = zeron_doc::SegmentWriter::resume(core.doc(), state.0, state.1);
            writer.sync(&long_chat::running(step).parts).unwrap();
            state = writer.into_state();
            refresh.time(|| core.refresh());
            composer.time(|| core.recompute_composer(&client.inner));
            roster.time(|| session.background_roster());
            again.time(|| session.background_roster());
        }
        let decodes = super::lock(&core.state).tracker.decodes - decodes;
        println!("{} (+{others} chats), {} parts being written", long_chat::counts(&entries), long_chat::running(start).parts.len());
        println!("  refresh {refresh}  of it composer {composer}  roster {roster}, again {again}  decodes/batch {:.2}", decodes as f64 / batches as f64);
    }
}
