//! Codex on several logins: a limit moves the turn to another one, and a switch by hand reaches
//! every later turn. The scripted Codex keeps the login `auth.json` held when it started.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use zeron_doc::{MessagePart, MessageRole};
use zeron_engine::{AgentAccounts, AgentAccountsConfig, EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AgentEvent, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest, SessionStatus,
    SteeringMode,
};
use zeron_rpc::methods;

/// `CODEX_HOME` is read when an engine is assembled, so the tests take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const ALICE: &str = "alice.smith@example.com";
const BOB: &str = "bob.jones@example.com";

fn auth(email: &str) -> Value {
    let claims = json!({
        "email": email,
        "https://api.openai.com/auth": {
            "chatgpt_account_id": format!("ws-{email}"),
            "chatgpt_user_id": format!("user-{email}"),
            "chatgpt_plan_type": "team",
        }
    });
    let part =
        |value: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string());
    json!({ "tokens": {
        "id_token": format!("{}.{}.sig", part(&json!({ "alg": "none" })), part(&claims)),
        "access_token": format!("token-{email}"),
        "refresh_token": "refresh",
        "account_id": format!("ws-{email}"),
    }})
}

struct Codex {
    id: HarnessId,
    home: PathBuf,
    limited: Arc<Mutex<HashSet<String>>>,
    /// Each turn: the login it ran on and what it was asked.
    turns: Arc<Mutex<Vec<(String, String)>>>,
}

fn login_in(home: &Path) -> String {
    let text = std::fs::read_to_string(home.join("auth.json")).unwrap_or_default();
    [ALICE, BOB]
        .into_iter()
        .find(|email| text.contains(&format!("token-{email}")))
        .unwrap_or("nobody")
        .to_owned()
}

fn turn(login: &str, limited: bool) -> Vec<AgentEvent> {
    let done = |status, error: Option<&str>| AgentEvent::Done {
        status,
        result: None,
        error: error.map(str::to_owned),
        session_id: Some("thread-1".into()),
    };
    if limited {
        return vec![
            AgentEvent::UsageLimit {
                resets_at: Some(chrono::Utc::now().timestamp_millis() + 2 * 3_600_000),
                model: None,
            },
            done(DoneStatus::Errored, Some("Codex usage limit reached")),
        ];
    }
    vec![
        AgentEvent::TextDelta {
            text: format!("answered by {login}"),
        },
        done(DoneStatus::Completed, None),
    ]
}

#[async_trait]
impl Harness for Codex {
    fn id(&self) -> HarnessId {
        self.id
    }
    fn display_name(&self) -> &str {
        "Scripted"
    }
    fn supports_steering(&self) -> bool {
        true
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::TurnBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        &[]
    }
    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        Ok(vec![])
    }
    async fn run(
        &self,
        request: RunRequest,
        mut controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let login = match self.id {
            HarnessId::Codex => login_in(&self.home),
            other => other.as_str().to_owned(),
        };
        let (limited, turns) = (self.limited.clone(), self.turns.clone());
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let harness = self.id;
        tokio::spawn(async move {
            let _ = tx
                .send(Ok(AgentEvent::SessionStarted {
                    harness,
                    model: "m".into(),
                    tools: vec![],
                    cwd: "/tmp".into(),
                    session_id: "thread-1".into(),
                    assistant_message_id: "a".into(),
                }))
                .await;
            let mut prompt = request.prompt;
            loop {
                turns.lock().unwrap().push((login.clone(), prompt));
                let refused = limited.lock().unwrap().contains(&login);
                for event in turn(&login, refused) {
                    let _ = tx.send(Ok(event)).await;
                }
                if refused {
                    return;
                }
                tokio::select! {
                    () = controls.interrupt.cancelled() => return,
                    next = controls.steering.recv() => match next {
                        Some(message) => {
                            prompt = message.prompt;
                            let _ = tx.send(Ok(AgentEvent::Steered {
                                assistant_message_id: Some("a".into()),
                                next_assistant_message_id: Some("b".into()),
                            })).await;
                        }
                        None => return,
                    }
                }
            }
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|event| (event, rx))
        })
        .boxed())
    }
}

struct Rig {
    core: EngineCore,
    home: PathBuf,
    limited: Arc<Mutex<HashSet<String>>>,
    turns: Arc<Mutex<Vec<(String, String)>>>,
    _dir: tempfile::TempDir,
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

/// Alice in use and Bob saved beside her, their usage read a moment ago and no network asked.
async fn rig(alice_used: f64, bob_used: f64) -> Rig {
    let turn = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let home = dir.path().join("codex");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(data.join("device-id"), "dev-a").unwrap();
    std::fs::write(data.join("privacy.json"), r#"{"usageChecks":false}"#).unwrap();
    // SAFETY: the lock above keeps every engine of this test binary out until this one is dropped.
    unsafe { std::env::set_var("CODEX_HOME", &home) };
    let saved = AgentAccounts::new(AgentAccountsConfig {
        codex_home: home.clone(),
        ..AgentAccountsConfig {
            data_dir: data.clone(),
            ..AgentAccountsConfig::isolated(&dir.path().join("none"))
        }
    });
    for email in [BOB, ALICE] {
        std::fs::write(home.join("auth.json"), auth(email).to_string()).unwrap();
        saved.list(false).await.unwrap();
    }
    let now = chrono::Utc::now();
    let entry = |email: &str, used: f64| {
        let key = format!("codex:user-{email}::ws-{email}");
        let window = json!({ "label": "Session", "usedFraction": used, "resetsAt": now + chrono::Duration::hours(2) });
        (
            key,
            json!({ "usage": { "windows": [window] }, "fetchedAt": now.timestamp_millis(), "checkedAt": now.timestamp_millis() }),
        )
    };
    let entries: serde_json::Map<String, Value> = [entry(ALICE, alice_used), entry(BOB, bob_used)]
        .into_iter()
        .collect();
    std::fs::write(
        data.join("agent-accounts/usage-cache.json"),
        json!({ "entries": entries }).to_string(),
    )
    .unwrap();

    let limited = Arc::new(Mutex::new(HashSet::new()));
    let turns = Arc::new(Mutex::new(Vec::new()));
    let registry = HarnessRegistry::new();
    for id in [HarnessId::Codex, HarnessId::ClaudeCode] {
        registry.register(Arc::new(Codex {
            id,
            home: home.clone(),
            limited: limited.clone(),
            turns: turns.clone(),
        }));
    }
    let core = EngineCore::assemble(&data, Arc::new(registry), HarnessId::Codex, None).unwrap();
    core.agent_accounts.list(false).await.unwrap();
    core.workspace
        .create_space("space", "dev-a", "/tmp", None, false)
        .unwrap();
    let config = |harness: &str, model: &str| {
        serde_json::from_value(json!({
            "harness": harness, "model": model, "modelOptions": {}, "sandbox": "workspace-write",
        }))
        .unwrap()
    };
    core.workspace
        .create_chat(
            "chat",
            Some("space"),
            None,
            Some(config("codex", "gpt-6-luna")),
            None,
        )
        .unwrap();
    core.workspace
        .create_chat(
            "lead",
            Some("space"),
            None,
            Some(config("claude-code", "claude-haiku-5-5")),
            None,
        )
        .unwrap();
    Rig {
        core,
        home,
        limited,
        turns,
        _dir: dir,
        _turn: turn,
    }
}

impl Rig {
    fn limit(&self, logins: &[&str]) {
        *self.limited.lock().unwrap() = logins.iter().map(|login| login.to_string()).collect();
    }

    fn turns(&self) -> Vec<(String, String)> {
        self.turns.lock().unwrap().clone()
    }

    fn logins(&self) -> Vec<String> {
        self.turns().into_iter().map(|(login, _)| login).collect()
    }

    async fn call(&self, method: &'static str, params: Value) -> Value {
        zeron_rpc::memory_client(self.core.rpc_service())
            .call(method, params)
            .await
            .unwrap_or_else(|error| panic!("{method}: {error}"))
    }

    async fn say(&self, text: &str) {
        self.core
            .doc_host
            .queue_thread_message("chat", None, text)
            .await
            .unwrap();
    }

    fn transcript(&self, chat: &str) -> Vec<(MessageRole, String)> {
        self.core
            .doc_host
            .open(chat)
            .unwrap()
            .doc()
            .read_entries()
            .unwrap()
            .into_iter()
            .map(|entry| {
                let text = entry.parts.iter().filter_map(|part| match part {
                    MessagePart::Text { text, .. } => Some(text.clone()),
                    MessagePart::Error { message, .. } => Some(format!("error: {message}")),
                    _ => None,
                });
                (entry.role, text.collect::<Vec<_>>().join(" | "))
            })
            .collect()
    }

    fn status(&self, chat: &str) -> Option<SessionStatus> {
        self.core
            .sessions
            .session_status(chat)
            .map(|session| session.status)
    }

    async fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out: {what}; turns {:?}, chat {:?}",
                self.turns(),
                self.transcript("chat")
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn quota(&self) -> Value {
        self.call(methods::PREVIEW_ROUTES, json!({ "ownerChatId": "lead" }))
            .await["quotas"]["codex"]
            .clone()
    }

    async fn delegate(&self, task: &str) -> String {
        self.call(
            methods::DELEGATE_TASK,
            json!({ "ownerChatId": "lead", "task": task, "harness": "codex", "model": "gpt-6-luna",
                    "role": "worker", "chosen": ["harness", "model"] }),
        )
        .await["taskId"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn task(&self, id: &str) -> Value {
        self.call(
            methods::TASK_STATUS,
            json!({ "chatId": "lead", "taskId": id, "acknowledge": false }),
        )
        .await
    }

    fn offered(&self, chat: &str) -> bool {
        self.core
            .resume_schedule
            .snapshot()
            .chats
            .iter()
            .any(|held| held.chat_id == chat && held.offer.is_some())
    }
}

#[tokio::test]
async fn a_limited_turn_carries_on_with_the_login_that_has_quota() {
    let rig = rig(0.5, 0.2).await;
    rig.limit(&[ALICE]);
    let statuses = rig.core.sessions.watch_sessions();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (mut watched, record) = (statuses.clone(), seen.clone());
    tokio::spawn(async move {
        while watched.changed().await.is_ok() {
            record.lock().unwrap().extend(
                watched
                    .borrow_and_update()
                    .iter()
                    .map(|session| session.status),
            );
        }
    });
    rig.say("write the parser").await;
    rig.until("the answer on the other login", || {
        rig.status("chat") == Some(SessionStatus::Idle) && rig.logins() == [ALICE, BOB]
    })
    .await;

    assert_eq!(
        rig.turns()[1].1,
        "write the parser",
        "the message goes again as it was sent"
    );
    let transcript = rig.transcript("chat");
    let texts: Vec<&str> = transcript.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts.len(), 3, "{transcript:?}");
    assert_eq!(texts[0], "write the parser");
    assert_eq!(transcript[1].0, MessageRole::System);
    assert!(
        texts[1].starts_with(
            "Moved to Codex account bo…es@example.com: al…th@example.com hit its usage limit"
        ),
        "{}",
        texts[1]
    );
    assert!(
        texts[1].contains("al…th@example.com's limit resets at "),
        "{}",
        texts[1]
    );
    assert_eq!(texts[2], format!("answered by {BOB}"));
    assert_eq!(login_in(&rig.home), BOB);
    assert!(
        !seen.lock().unwrap().contains(&SessionStatus::Errored),
        "the turn never read as failed"
    );

    let quota = rig.quota().await;
    assert!(
        (quota["usedFraction"].as_f64().unwrap() - 0.2).abs() < 1e-6,
        "{quota}"
    );
    assert_eq!(quota["exhausted"], false);
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_switch_by_hand_reaches_the_parked_session_and_the_quota_reading() {
    let rig = rig(0.5, 0.2).await;
    rig.call(
        methods::SET_ACCOUNT_SWITCH,
        json!({ "harness": "codex", "enabled": false }),
    )
    .await;
    rig.say("one").await;
    rig.until("the first answer", || {
        rig.logins() == [ALICE] && rig.status("chat") == Some(SessionStatus::Idle)
    })
    .await;
    let now = chrono::Utc::now().timestamp_millis();
    rig.core
        .sessions
        .quota()
        .note_limit(HarnessId::Codex, None, Some(now + 3_600_000), now);
    assert_eq!(rig.quota().await["exhausted"], true, "alice's own limit");

    let accounts = rig.call(methods::LIST_AGENT_ACCOUNTS, json!({})).await;
    let bob = accounts["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["email"] == BOB)
        .unwrap();
    rig.call(
        methods::ACTIVATE_AGENT_ACCOUNT,
        json!({ "harness": "codex", "accountId": bob["id"] }),
    )
    .await;
    let quota = rig.quota().await;
    assert_eq!(
        quota["exhausted"], false,
        "bob never met alice's limit: {quota}"
    );
    assert!(
        (quota["usedFraction"].as_f64().unwrap() - 0.2).abs() < 1e-6,
        "{quota}"
    );

    rig.say("two").await;
    rig.until("the second turn", || rig.logins().len() == 2)
        .await;
    assert_eq!(
        rig.logins(),
        [ALICE, BOB],
        "a session parked on the old login must not take the next turn"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn a_routed_child_stays_on_codex_while_another_login_has_quota() {
    use zeron_engine::routing::{Role, RoleRoute};
    let rig = rig(0.5, 0.2).await;
    let mut routing = rig.core.registry.routing_settings();
    routing.roles.insert(
        Role::Worker,
        RoleRoute::Target(zeron_proto::RouteTarget {
            harness: HarnessId::Codex,
            model: Some("gpt-6-luna".into()),
            reasoning: None,
        }),
    );
    rig.core.registry.set_routing_settings(routing).unwrap();
    rig.limit(&[ALICE]);
    let now = chrono::Utc::now().timestamp_millis();
    rig.core
        .sessions
        .quota()
        .note_limit(HarnessId::Codex, None, Some(now + 3_600_000), now);
    assert_eq!(
        rig.quota().await["exhausted"],
        true,
        "the reading stays the login's in use"
    );
    let job = json!({ "ownerChatId": "lead", "task": "routed", "role": "worker" });
    let routed = rig.call(methods::DELEGATE_TASK, job.clone()).await;
    let child = routed["taskId"]
        .as_str()
        .expect("a Codex child, not a native sub-agent")
        .to_owned();
    rig.until("the routed child's answer", || {
        rig.transcript(&child)
            .last()
            .is_some_and(|(_, text)| text.contains(BOB))
    })
    .await;

    rig.call(
        methods::SET_ACCOUNT_SWITCH,
        json!({ "harness": "codex", "enabled": false }),
    )
    .await;
    rig.core
        .sessions
        .quota()
        .note_limit(HarnessId::Codex, None, Some(now + 3_600_000), now);
    assert_eq!(
        rig.call(methods::DELEGATE_TASK, job).await["status"],
        "use_native"
    );
    rig.core.shutdown().await;
}

#[tokio::test]
async fn with_the_switch_off_or_no_login_left_the_limit_stands_as_before() {
    let rig = rig(0.5, 0.2).await;
    rig.call(
        methods::SET_ACCOUNT_SWITCH,
        json!({ "harness": "codex", "enabled": false }),
    )
    .await;
    rig.limit(&[ALICE]);
    rig.say("off").await;
    rig.until("the failed turn", || {
        rig.status("chat") == Some(SessionStatus::Errored)
    })
    .await;
    assert_eq!(rig.logins(), [ALICE]);
    assert_eq!(login_in(&rig.home), ALICE);
    assert_eq!(
        rig.transcript("chat")[1].1,
        "error: Codex usage limit reached"
    );

    rig.call(
        methods::SET_ACCOUNT_SWITCH,
        json!({ "harness": "codex", "enabled": true }),
    )
    .await;
    rig.limit(&[ALICE, BOB]);
    // The role's own route is where the limit sends it: what the lead picked is still what it asked for.
    let mut routing = rig.core.registry.routing_settings();
    routing.roles.insert(
        zeron_engine::routing::Role::Worker,
        zeron_engine::routing::RoleRoute::Target(zeron_proto::RouteTarget {
            harness: HarnessId::ClaudeCode,
            model: Some("claude-haiku-5-5".into()),
            reasoning: None,
        }),
    );
    rig.core.registry.set_routing_settings(routing).unwrap();
    let child = rig.delegate("both are out").await;
    rig.until("the offer of another harness", || rig.offered(&child))
        .await;
    assert_eq!(rig.logins(), [ALICE, ALICE, BOB], "each login once");
    let held = rig.task(&child).await;
    let limit = held["limit"].as_str().unwrap();
    assert!(
        limit.starts_with(
            "Codex hit its usage limit: it moves to Claude Code (claude-haiku-5-5) in "
        ),
        "{limit}"
    );

    rig.call(
        methods::RESOLVE_LIMIT_OFFER,
        json!({ "chatId": child, "choice": "switch" }),
    )
    .await;
    let mut done = Value::Null;
    for _ in 0..200 {
        done = rig.task(&child).await;
        if done["workState"] == "result_available" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(done["harness"], "claude-code", "{done}");
    assert_eq!(done["substitution"]["askedHarness"], "codex");
    assert_eq!(done["substitution"]["askedModel"], "gpt-6-luna");
    assert_eq!(done["substitution"]["quotaSwitch"], true);
    let summary = done["summary"].as_str().unwrap();
    assert!(summary.starts_with("NOT RUN ON CODEX: this task was for Codex (gpt-6-luna) and Zeron moved it to Claude Code (claude-haiku-5-5)."), "{summary}");
    let woken = || {
        rig.transcript("lead").into_iter().any(|(_, text)| {
            text.find("NOT RUN ON CODEX")
                .is_some_and(|at| text.find("<agent-response>").is_none_or(|reply| at < reply))
        })
    };
    rig.until("the lead's wake, the substitution above the reply", woken)
        .await;
    rig.core.shutdown().await;
}
