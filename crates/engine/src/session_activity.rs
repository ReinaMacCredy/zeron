use super::*;
use zeron_proto::TerminalActivity;

impl SessionsEngine {
    pub(crate) fn track_terminal_activity(
        &self,
        terminal_owner: crate::Terminals,
        workspace: crate::WorkspaceHost,
    ) {
        if self.inner.activity_tx.get().is_some() {
            return;
        }
        let mut chats = workspace.watch_chats();
        terminal_owner.refresh_seen(&chats.borrow());
        let mut terminals = terminal_owner.watch_activity();
        let mut native = self.inner.sessions_tx.subscribe();
        let initial = project(
            &self.inner.device_id,
            &native.borrow(),
            &terminals.borrow(),
            Utc::now(),
        );
        let (tx, _) = watch::channel(initial);
        if self.inner.activity_tx.set(tx.clone()).is_err() {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        let task = tokio::spawn(async move {
            let mut tick = zeron_sync::wake::beat_interval(super::HEARTBEAT_CHECK);
            let mut previous = Vec::<Session>::new();
            loop {
                let Some(inner) = inner.upgrade() else { break };
                terminal_owner.refresh_seen(&chats.borrow_and_update());
                let now = Utc::now();
                let previous_by_id: HashMap<_, _> = previous
                    .iter()
                    .map(|row| (row.chat_id.as_str(), row))
                    .collect();
                let natives = native.borrow_and_update().clone();
                let mut current = project(
                    &inner.device_id,
                    &natives,
                    &terminals.borrow_and_update(),
                    now,
                );
                let restamped = beat_together(&previous_by_id, &mut current);
                let mut beats = Vec::new();
                let mut unpublished = std::collections::HashSet::new();
                let mut stored = None;
                for row in &current {
                    // The hold is host-local and the registry never stores it.
                    if previous_by_id.get(row.chat_id.as_str()).is_none_or(|old| {
                        Session {
                            compact_hold: row.compact_hold,
                            ..(*old).clone()
                        } != *row
                    }) {
                        if workspace.chat(&row.chat_id).ok().flatten().is_none() {
                            unpublished.insert(row.chat_id.clone());
                        } else if restamped.contains(&row.chat_id) {
                            beats.push(row.clone());
                        } else {
                            record(&workspace, row, &natives, &mut stored);
                        }
                    }
                }
                if !beats.is_empty() {
                    workspace.touch_sessions(&beats);
                }
                let current_ids: std::collections::HashSet<_> =
                    current.iter().map(|row| row.chat_id.as_str()).collect();
                for old in &previous {
                    if !current_ids.contains(old.chat_id.as_str())
                        && workspace.chat(&old.chat_id).ok().flatten().is_some()
                    {
                        let mut cleared = old.clone();
                        cleared.terminal_activity = None;
                        cleared.status = SessionStatus::Idle;
                        cleared.updated_at = Utc::now();
                        record(&workspace, &cleared, &natives, &mut stored);
                    }
                }
                tx.send_if_modified(|rows| {
                    if *rows == current {
                        false
                    } else {
                        *rows = current.clone();
                        true
                    }
                });
                let leasing = leases_running(&current);
                previous = current
                    .into_iter()
                    .filter(|row| !unpublished.contains(&row.chat_id))
                    .collect();
                drop(inner);
                tokio::select! {
                    changed = native.changed() => if changed.is_err() { break },
                    changed = terminals.changed() => if changed.is_err() { break },
                    changed = chats.changed() => if changed.is_err() { break },
                    _ = tick.tick(), if leasing => {},
                }
            }
        });
        *lock(&self.inner.activity_task) = Some(task);
    }

    pub(crate) async fn stop_activity_projection(&self) {
        let task = lock(&self.inner.activity_task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        let Some(tx) = self.inner.activity_tx.get() else {
            return;
        };
        let natives = self.inner.sessions_tx.borrow().clone();
        let mut final_rows = natives.clone();
        for old in tx.borrow().iter() {
            if !final_rows.iter().any(|row| row.chat_id == old.chat_id) {
                let mut cleared = old.clone();
                cleared.terminal_activity = None;
                cleared.status = SessionStatus::Idle;
                cleared.updated_at = Utc::now();
                final_rows.push(cleared);
            }
        }
        final_rows.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        if let Some(workspace) = self.inner.workspace() {
            let mut stored = None;
            for row in &final_rows {
                if workspace.chat(&row.chat_id).ok().flatten().is_some() {
                    record(&workspace, row, &natives, &mut stored);
                }
            }
        }
        tx.send_replace(final_rows);
    }
}

/// How much newer a chat's stamp must be to leave with another chat's beat.
/// Runs look every 5 s, so chats that beat together are 20 s newer at the next
/// beat and stay together; at 18 s, groups 8 s apart never became one.
const JOIN_BEAT_MS: i64 = 15_000;

/// The chats of `current` that only have a newer `updated_at`. Each keeps the
/// one readers have until one of them is a heartbeat old; those old enough
/// then show theirs with it. A chat is shown as alive as its own run last
/// said, so one whose run died still goes stale.
fn beat_together(
    previous: &HashMap<&str, &Session>,
    current: &mut [Session],
) -> std::collections::HashSet<String> {
    let mut restamped = Vec::new();
    for row in current {
        let Some(old) = previous.get(row.chat_id.as_str()) else {
            continue;
        };
        let same = Session {
            updated_at: row.updated_at,
            compact_hold: row.compact_hold,
            ..(*old).clone()
        };
        if same == *row && (zeron_proto::view::session_expires(row) || terminal_active(row)) {
            let age = (row.updated_at - old.updated_at).num_milliseconds();
            restamped.push((row, old.updated_at, age));
        }
    }
    let due = restamped
        .iter()
        .any(|(_, _, age)| *age >= zeron_proto::view::SESSION_HEARTBEAT_MS);
    let mut chats = std::collections::HashSet::new();
    for (row, shown, age) in restamped {
        if !due || age < JOIN_BEAT_MS {
            row.updated_at = shown;
        }
        chats.insert(row.chat_id.clone());
    }
    chats
}

fn record(
    workspace: &crate::WorkspaceHost,
    row: &Session,
    natives: &[Session],
    stored: &mut Option<Vec<Session>>,
) {
    if natives.iter().any(|native| native.chat_id == row.chat_id) {
        workspace.record_session(row);
        return;
    }
    let goal = stored
        .get_or_insert_with(|| workspace.read_sessions().unwrap_or_default())
        .iter()
        .find(|stored| stored.chat_id == row.chat_id && stored.device_id == row.device_id)
        .and_then(|stored| stored.goal.clone());
    workspace.record_session(&Session {
        goal,
        ..row.clone()
    });
}

/// Whether a row holds a lease the clock refreshes: a terminal program
/// reporting itself active ([`project`] stamps it now, and once a heartbeat
/// old it is stored again). Without one the projection is a function of the
/// watches alone, and the loop sleeps until they change.
fn leases_running(rows: &[Session]) -> bool {
    rows.iter().any(terminal_active)
}

fn terminal_active(row: &Session) -> bool {
    row.terminal_activity
        .as_ref()
        .is_some_and(|activity| activity.report.state.active())
}

fn project(
    device: &str,
    native: &[Session],
    terminals: &[(String, TerminalActivity)],
    now: chrono::DateTime<Utc>,
) -> Vec<Session> {
    let mut rows: std::collections::BTreeMap<_, _> = native
        .iter()
        .map(|row| (row.chat_id.clone(), row.clone()))
        .collect();
    for (chat, activity) in terminals {
        let row = rows.entry(chat.clone()).or_insert_with(|| Session {
            chat_id: chat.clone(),
            device_id: device.into(),
            status: SessionStatus::Idle,
            started_at: None,
            updated_at: activity.updated_at,
            running_subagents: 0,
            running_subagent_models: Vec::new(),
            background_tasks: Vec::new(),
            last_completed_turn: None,
            last_turn_outcome: None,
            terminal_activity: None,
            held_by_subagents: Default::default(),
            compacting: Default::default(),
            compact_hold: Default::default(),
            compact_plan: Default::default(),
            waiting: None,
            blocked_on_wait: false,
            goal: None,
        });
        row.terminal_activity = Some(activity.clone());
        row.updated_at = row.updated_at.max(if activity.report.state.active() {
            now
        } else {
            activity.updated_at
        });
    }
    rows.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeron_proto::{ProgramInputKind, ProgramState, ProgramStatus};

    #[tokio::test]
    async fn status_for_a_chat_whose_row_arrives_later_is_published_then() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble(
            dir.path(),
            Arc::new(crate::HarnessRegistry::new()),
            zeron_proto::HarnessId::Mock,
            None,
        )
        .unwrap();
        let published = |core: &crate::EngineCore| {
            core.workspace
                .watch_session_rows()
                .borrow()
                .iter()
                .find(|row| row.chat_id == "late")
                .map(|row| row.status)
        };
        core.sessions
            .set_status("late", SessionStatus::Working, true);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(published(&core), None, "no chat row yet");

        core.workspace
            .create_chat(
                "late",
                None,
                Some(&core.device_id),
                None,
                Some(dir.path().display().to_string()),
            )
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while published(&core) != Some(SessionStatus::Working) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the held status is published once the chat row exists");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn working_chats_beat_in_one_batch_and_one_whose_run_died_goes_stale() {
        use chrono::Duration;
        let dir = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble(
            dir.path(),
            Arc::new(crate::HarnessRegistry::new()),
            zeron_proto::HarnessId::Mock,
            None,
        )
        .unwrap();
        let server = zeron_sync::registry::mock_server::MockRegistryServer::start().await;
        core.workspace.connect_registry_url(&server.url());
        let working = |chat: &str| {
            let cwd = dir.path().display().to_string();
            core.workspace
                .create_chat(chat, None, Some(&core.device_id), None, Some(cwd))
                .unwrap();
            core.sessions.set_status(chat, SessionStatus::Working, true);
        };
        let shown = |chat: &str| {
            let row = server.row("sessions", chat)?;
            row.fields["updatedAt"].as_i64()
        };
        let pause = || tokio::time::sleep(std::time::Duration::from_millis(10));
        let runs: Vec<String> = (0..20).map(|i| format!("run-{i:02}")).collect();
        runs.iter().for_each(|run| working(run));
        working("parent");
        // Runs started over the last 25 s, not all at once.
        let start = Utc::now();
        {
            let mut statuses = lock(&core.sessions.inner.statuses);
            for (i, run) in runs.iter().enumerate() {
                let row = statuses.get_mut(run).unwrap();
                row.running_subagents = 1;
                row.updated_at = start - Duration::milliseconds(i as i64 * 1_250);
            }
            let mut rows: Vec<Session> = statuses.values().cloned().collect();
            rows.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            core.sessions.inner.sessions_tx.send_replace(rows);
        }
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let first = (start - Duration::milliseconds(19 * 1_250)).timestamp_millis();
            while shown("run-19") != Some(first) || shown("parent").is_none() {
                pause().await;
            }
        })
        .await
        .expect("every row reaches the room");
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;

        let mut parent_due = 0;
        // Each run looks every 5 s; the Supervisor when it was told to.
        let mut check = |second: i64, alive: &[String]| {
            let now = start + Duration::seconds(second);
            for (i, run) in alive.iter().enumerate() {
                if (second + i as i64) % 5 == 0 {
                    core.sessions.inner.touch_sessions_at([run.as_str()], now);
                }
            }
            if second * 1_000 >= parent_due {
                let next = core.sessions.inner.touch_sessions_at(["parent"], now);
                parent_due = second * 1_000 + next.unwrap().as_millis() as i64;
            }
            now
        };
        let oldest = |chats: &[String], now: chrono::DateTime<Utc>| {
            let ages = chats.iter().map(String::as_str).chain(["parent"]);
            ages.map(|chat| now.timestamp_millis() - shown(chat).unwrap())
                .max()
                .unwrap()
        };
        let (pushes, bytes) = (server.pushes(&core.device_id), server.push_bytes());
        let saves = core.workspace.snapshot_saves_for_tests();
        let mut longest = 0;
        for second in 1..=300 {
            let now = check(second, &runs);
            pause().await;
            longest = longest.max(oldest(&runs, now));
        }
        let pushes = server.pushes(&core.device_id) - pushes;
        let bytes = server.push_bytes() - bytes;
        let saves = core.workspace.snapshot_saves_for_tests() - saves;
        println!(
            "21 working chats, 5 minutes: {pushes} pushes, {bytes} bytes, {saves} saves, oldest stamp {longest} ms"
        );
        assert!(pushes <= 45, "{pushes} pushes");
        assert!(
            longest < zeron_proto::view::SESSION_STALE_MS,
            "a live chat went stale"
        );
        assert!(saves <= 1, "{saves} saves of beats alone within seconds");

        // One run dies, and the room refuses to create another chat's row.
        server.refuse_create(Some("stuck"));
        working("stuck");
        let mut alive = runs[1..].to_vec();
        alive.push("stuck".into());
        let mut end = start;
        for second in 301..=420 {
            end = check(second, &alive);
            pause().await;
            let age = oldest(&runs[1..], end);
            assert!(
                age < zeron_proto::view::SESSION_STALE_MS,
                "{age} ms at {second}"
            );
        }
        let died = (start + Duration::seconds(300)).timestamp_millis();
        assert!(shown("run-00").unwrap() <= died);
        let rows = core.workspace.read_sessions().unwrap();
        let stale: Vec<&str> = rows
            .iter()
            .filter(|row| zeron_proto::view::session_stale(row, end))
            .map(|row| row.chat_id.as_str())
            .collect();
        assert_eq!(stale, ["run-00"]);
    }

    #[test]
    fn terminal_projection_preserves_native_receipts_and_control_state() {
        let now = Utc::now();
        let native = Session {
            chat_id: "chat".into(),
            device_id: "device".into(),
            status: SessionStatus::Working,
            started_at: Some(now),
            updated_at: now,
            running_subagents: 0,
            running_subagent_models: Vec::new(),
            background_tasks: Vec::new(),
            last_completed_turn: Some("previous-turn".into()),
            last_turn_outcome: None,
            terminal_activity: None,
            held_by_subagents: Default::default(),
            compacting: Default::default(),
            compact_hold: Default::default(),
            compact_plan: Default::default(),
            waiting: None,
            blocked_on_wait: false,
            goal: None,
        };
        let activity = TerminalActivity {
            terminal_id: "pty".into(),
            updated_at: now,
            report: ProgramStatus {
                id: "worker".into(),
                state: ProgramState::Blocked,
                kind: Some(ProgramInputKind::Permission),
                app: None,
                progress: None,
                title: None,
                message: Some("Approve?".into()),
            },
        };
        let later = now + chrono::Duration::minutes(2);
        let rows = project(
            "device",
            std::slice::from_ref(&native),
            &[("chat".into(), activity.clone())],
            later,
        );
        assert_eq!(rows[0].status, SessionStatus::Working);
        assert_eq!(rows[0].activity_status(), SessionStatus::AwaitingInput);
        assert_eq!(rows[0].last_completed_turn, native.last_completed_turn);
        assert_eq!(rows[0].updated_at, later);
        assert_eq!(rows[0].terminal_activity.as_ref().unwrap().updated_at, now);
        assert_eq!(
            project("device", &[native.clone()], &[], later),
            vec![native]
        );
        let rows = project("device", &[], &[("chat".into(), activity)], later);
        assert_eq!(rows[0].status, SessionStatus::Idle);
        assert_eq!(rows[0].last_completed_turn, None);
    }
}
