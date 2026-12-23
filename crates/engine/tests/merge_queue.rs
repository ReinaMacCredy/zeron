//! The merge queue end to end on a scratch repo: four branches (one good, one
//! that conflicts, one that breaks a check, one the person has to see), an
//! engine restart in the middle and unsaved work in the project's folder.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use zeron_doc::{MessagePart, SessionCommandPayload};
use zeron_engine::{EngineCore, HarnessRegistry};
use zeron_harness::{Harness, HarnessError, RunControls};
use zeron_proto::{
    AccessMode, AgentEvent, ChatConfig, DoneStatus, HarnessId, Model, ReasoningLevel, RunRequest,
    SteeringMode, UserInputAnswer,
};
use zeron_rpc::{Caller, RpcReply, RpcService, methods, with_caller};

type Prompts = Arc<Mutex<Vec<(String, String)>>>;

/// Notes each prompt with the folder it ran in; "hold" keeps its turn open.
struct Notes {
    prompts: Prompts,
    secret: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl Harness for Notes {
    fn id(&self) -> HarnessId {
        HarnessId::Mock
    }
    fn display_name(&self) -> &str {
        "Notes"
    }
    fn supports_steering(&self) -> bool {
        false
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
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.prompts
            .lock()
            .unwrap()
            .push((request.cwd.clone(), request.prompt.clone()));
        let hold = request.prompt.starts_with("hold");
        if hold {
            *self.secret.lock().unwrap() = request
                .mcp
                .as_ref()
                .and_then(|server| server.env.get(zeron_rpc::COMPUTER_RUN_SECRET_ENV).cloned());
        }
        Ok(futures::stream::once(async move {
            if hold {
                controls.interrupt.cancelled().await;
            }
            Ok(AgentEvent::Done {
                status: if hold {
                    DoneStatus::Interrupted
                } else {
                    DoneStatus::Completed
                },
                result: None,
                error: None,
                session_id: Some("notes".into()),
            })
        })
        .boxed())
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

struct Lab {
    dir: tempfile::TempDir,
    repo: PathBuf,
    core: Option<EngineCore>,
    prompts: Prompts,
    secret: Arc<Mutex<Option<String>>>,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("ZERON_WORKTREES_DIR", dir.path().join("worktrees")) };
        let repo = dir.path().join("shop");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        write(&repo, "app.txt", "one\n");
        write(&repo, "notes.txt", "saved\n");
        commit(&repo, "first");
        let mut lab = Self {
            repo: std::fs::canonicalize(repo).unwrap(),
            dir,
            core: None,
            prompts: Arc::default(),
            secret: Arc::default(),
        };
        lab.start();
        let core = lab.core();
        core.workspace
            .create_space(
                "space",
                &core.device_id,
                &lab.repo.to_string_lossy(),
                None,
                true,
            )
            .unwrap();
        lab.chat("manager", &lab.repo, AccessMode::FullAccess);
        lab
    }

    fn start(&mut self) {
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(Notes {
            prompts: self.prompts.clone(),
            secret: self.secret.clone(),
        }));
        let data = self.dir.path().join("data");
        let core = EngineCore::assemble(&data, Arc::new(registry), HarnessId::Mock, None).unwrap();
        // Hands each run the secret its own tool server would hold.
        core.sessions.set_ipc_port(1);
        self.core = Some(core);
    }

    async fn restart(&mut self) {
        self.core.take().unwrap().shutdown().await;
        self.start();
    }

    fn core(&self) -> &EngineCore {
        self.core.as_ref().unwrap()
    }

    fn chat(&self, id: &str, cwd: &Path, access: AccessMode) {
        let config: ChatConfig = serde_json::from_value(json!({
            "harness": "mock", "sandbox": "workspace-write", "access": access,
        }))
        .unwrap();
        self.core()
            .workspace
            .create_chat(
                id,
                Some("space"),
                Some(&self.core().device_id),
                Some(config),
                Some(cwd.to_string_lossy().into_owned()),
            )
            .unwrap();
    }

    /// A chat with a worktree and branch of its own, as Zeron makes them.
    fn branch(&self, name: &str, change: impl FnOnce(&Path)) -> PathBuf {
        let path = self.dir.path().join("work").join(name);
        git(
            &self.repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                path.to_str().unwrap(),
                "main",
            ],
        );
        let path = std::fs::canonicalize(path).unwrap();
        change(&path);
        commit(&path, name);
        self.chat(name, &path, AccessMode::Supervised);
        path
    }

    async fn call(&self, chat: &str, params: Value) -> Result<Value, String> {
        let caller = Caller::Agent {
            chat: Some(chat.into()),
        };
        let rpc = self.core().rpc_service();
        match with_caller(caller, rpc.handle(methods::MERGE_QUEUE, params)).await {
            Ok(RpcReply::Value(value)) => Ok(value),
            Ok(RpcReply::Stream(_)) => panic!("a stream"),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn manage(&self, params: Value) -> Value {
        self.call("manager", params).await.unwrap()
    }

    async fn submit(&self, branch: &str, visible: bool) -> Value {
        self.call(
            branch,
            json!({"action": "submit", "asked": format!("do {branch}"), "visible": visible}),
        )
        .await
        .unwrap()
    }

    async fn woken(&self, folder: &Path, with: &str) -> String {
        let folder = folder.to_string_lossy();
        until(with, || {
            self.prompts
                .lock()
                .unwrap()
                .iter()
                .find(|(cwd, prompt)| *cwd == folder && prompt.contains(with))
                .map(|(_, prompt)| prompt.clone())
        })
        .await
    }

    /// Raises a card in the manager's chat; the call itself goes on waiting behind it.
    async fn card(&self, mut params: Value) -> String {
        *self.secret.lock().unwrap() = None;
        let request: RunRequest = serde_json::from_value(json!({
            "prompt": "hold", "harness": "mock", "cwd": self.repo,
            "sandbox": "workspace-write", "access": "full-access",
        }))
        .unwrap();
        self.core()
            .doc_host
            .queue_command(
                "manager",
                SessionCommandPayload::Run {
                    request,
                    message_id: uuid::Uuid::new_v4().to_string(),
                },
            )
            .unwrap();
        let secret = until("the run", || self.secret.lock().unwrap().clone()).await;
        let before = self.cards();
        params["chatId"] = json!("manager");
        params["runSecret"] = json!(secret);
        let rpc = self.core().rpc_service();
        let refused = Arc::new(Mutex::new(None));
        let told = refused.clone();
        tokio::spawn(with_caller(
            Caller::Agent {
                chat: Some("manager".into()),
            },
            async move {
                if let Err(error) = rpc.handle(methods::MERGE_QUEUE, params).await {
                    *told.lock().unwrap() = Some(error.to_string());
                }
            },
        ));
        until("the card", || {
            assert_eq!(*refused.lock().unwrap(), None);
            self.cards().into_iter().find(|id| !before.contains(id))
        })
        .await
    }

    fn cards(&self) -> Vec<String> {
        self.core()
            .doc_host
            .open("manager")
            .unwrap()
            .doc()
            .read_entries()
            .unwrap()
            .iter()
            .flat_map(|entry| &entry.parts)
            .filter_map(|part| match part {
                MessagePart::Input { request_id, .. } => Some(request_id.clone()),
                _ => None,
            })
            .collect()
    }

    fn answer(&self, request_id: &str, question: &str, label: &str) {
        self.core()
            .doc_host
            .queue_command(
                "manager",
                SessionCommandPayload::RespondInput {
                    request_id: request_id.into(),
                    answers: vec![UserInputAnswer {
                        question_id: format!("merge-queue:{question}"),
                        labels: vec![label.into()],
                        note: None,
                    }],
                },
            )
            .unwrap();
    }

    async fn stop_manager(&self) {
        let _ = self.core().sessions.interrupt("manager").await;
    }
}

async fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let give_up = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(tokio::time::Instant::now() < give_up, "waited for {what}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn is(view: &Value, check: &str) -> Value {
    view["batch"]["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["name"] == check)
        .map(|row| row["is"].clone())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn four_branches_go_through_a_restart_and_land_only_as_the_person_allowed() {
    let mut lab = Lab::new();
    let good = lab.branch("good", |dir| {
        write(dir, "app.txt", "one\ngood\n");
        write(dir, "docs/a.md", "ok\n");
    });
    let clash = lab.branch("clash", |dir| write(dir, "app.txt", "one\nclash\n"));
    let red = lab.branch("red", |dir| write(dir, "broken", "\n"));
    let seen = lab.branch("seen", |dir| write(dir, "page.txt", "new page\n"));

    let handed = lab.submit("good", false).await;
    assert!(
        handed["message"].as_str().unwrap().contains("no chat runs"),
        "{handed}"
    );
    let refused = lab
        .call("good", json!({"action": "manage"}))
        .await
        .unwrap_err();
    assert!(refused.contains("full access"), "{refused}");
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(refused.contains("no chat runs"), "{refused}");
    let managed = lab.manage(json!({"action": "manage"})).await;
    assert_eq!(managed["mergesInto"], "main");
    lab.submit("clash", false).await;
    lab.submit("red", false).await;
    lab.submit("seen", true).await;
    lab.woken(&lab.repo, "handed in seen at").await;
    lab.chat("other", &lab.repo, AccessMode::FullAccess);
    let refused = lab
        .call("other", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(
        refused.contains("runs this project's merge queue, not this chat"),
        "{refused}"
    );

    // The person allows the checks; another agent in full access cannot.
    let hold = lab.dir.path().join("hold");
    let checks = json!([
        { "name": "Tests", "heavy": true, "command": format!(
            "echo testing $ZERON_WORKTREE_PATH; while [ -e {} ]; do sleep 0.05; done; test ! -e broken", hold.display()) },
        { "name": "Docs", "command": "grep -q ok docs/a.md", "paths": ["docs/**"] },
    ]);
    let card = lab
        .card(json!({"action": "ask_checks", "checks": checks}))
        .await;
    for who in ["other", "manager"] {
        let forged = with_caller(
            Caller::Agent {
                chat: Some(who.into()),
            },
            lab.core().rpc_service().handle(
                methods::QUEUE_COMMAND,
                json!({"chatId": "manager", "command": {"kind": "respondInput", "requestId": card,
                    "answers": [{"questionId": "merge-queue:checks", "labels": ["Allow"]}]}}),
            ),
        )
        .await;
        let Err(forged) = forged else {
            panic!("{who} answered for the person")
        };
        assert!(forged.to_string().contains("only the person"), "{forged}");
    }
    assert!(lab.manage(json!({"action": "status"})).await["checks"].is_null());
    lab.answer(&card, "checks", "Allow");
    until("the checks", || {
        let kept = std::fs::read_to_string(find(lab.dir.path(), "merge-queue.json")?).ok()?;
        kept.contains("grep -q ok").then_some(())
    })
    .await;
    lab.stop_manager().await;

    let batch = lab.manage(json!({"action": "batch"})).await;
    assert_eq!(batch["conflict"]["branch"], "clash", "{batch}");
    assert_eq!(batch["conflict"]["files"], json!(["app.txt"]));
    let worktree = PathBuf::from(batch["batch"]["worktree"].as_str().unwrap());
    let refused = lab
        .call("manager", json!({"action": "batch"}))
        .await
        .unwrap_err();
    assert!(refused.contains("a merge is still open"), "{refused}");
    let resolve = || {
        write(&worktree, "app.txt", "one\ngood\nclash\n");
        commit(&worktree, "Merge branch 'clash'");
    };
    resolve();
    let batch = lab.manage(json!({"action": "batch"})).await;
    assert!(batch["conflict"].is_null(), "{batch}");
    assert_eq!(batch["batch"]["entries"], json!(["m1", "m2", "m3", "m4"]));

    // The engine goes away while a check runs, and takes it up again.
    std::fs::write(&hold, "").unwrap();
    let running = lab.manage(json!({"action": "check"})).await;
    assert_eq!(running["running"]["check"], "Tests", "{running}");
    let logs = until("the log", || find(lab.dir.path(), ".log")).await;
    until("the check's output", || {
        std::fs::read_to_string(&logs)
            .unwrap()
            .contains("testing")
            .then_some(())
    })
    .await;
    lab.restart().await;
    assert_eq!(
        lab.manage(json!({"action": "status"})).await["running"]["done"],
        0
    );
    std::fs::remove_file(&hold).unwrap();
    let ended = lab.woken(&lab.repo, "the checks on batch").await;
    assert!(ended.contains("Tests: failed twice (exit 1)"), "{ended}");
    assert!(
        ended.contains("It passes on main without this batch"),
        "{ended}"
    );
    assert!(ended.contains("Docs: passed"), "{ended}");
    assert!(ended.contains("not approved seen (m4)"), "{ended}");

    // A check the batch broke is not the person's to wave through.
    let refused = lab
        .call(
            "manager",
            json!({"action": "ask_waive", "name": "Tests", "runSecret": "x"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("the batch's own fault"), "{refused}");

    lab.manage(
        json!({"action": "return", "entryId": "m3", "reason": "it leaves a file named broken"}),
    )
    .await;
    lab.woken(&red, "it leaves a file named broken").await;
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(refused.contains("m3 is no longer waiting"), "{refused}");
    let batch = lab.manage(json!({"action": "batch"})).await;
    assert_eq!(batch["conflict"]["branch"], "clash", "{batch}");
    resolve();
    let batch = lab.manage(json!({"action": "batch"})).await;
    assert_eq!(batch["batch"]["entries"], json!(["m1", "m2", "m4"]));
    assert!(!worktree.join("broken").exists());
    assert_eq!(is(&batch, "Tests"), "not run");
    assert_eq!(
        is(&batch, "Docs"),
        "passed",
        "nothing under docs changed since it passed"
    );
    lab.manage(json!({"action": "check"})).await;
    lab.woken(&lab.repo, "Tests: passed").await;

    // Her card outlives the turn and the engine that showed it.
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(refused.contains("has not approved seen (m4)"), "{refused}");
    let card = lab.card(json!({"action": "ask_merge"})).await;
    lab.restart().await;
    lab.answer(&card, "m4", "Merge");
    until("her yes", || {
        let kept = std::fs::read_to_string(find(lab.dir.path(), "merge-queue.json")?).ok()?;
        kept.contains("approvedAt").then_some(())
    })
    .await;

    // A commit slipped into the batch after its checks passed is code nobody tested.
    write(&worktree, "late.txt", "late\n");
    commit(&worktree, "late");
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(
        refused.contains("Tests has not passed on this code"),
        "{refused}"
    );
    git(&worktree, &["reset", "-q", "--hard", "HEAD~1"]);

    // Unsaved work in the project's folder: refused when it is in the way, untouched when not.
    write(&lab.repo, "notes.txt", "not saved yet\n");
    write(&lab.repo, "page.txt", "mine\n");
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(refused.contains("page.txt"), "{refused}");
    assert_eq!(
        std::fs::read_to_string(lab.repo.join("page.txt")).unwrap(),
        "mine\n"
    );
    std::fs::remove_file(lab.repo.join("page.txt")).unwrap();
    let merged = lab.manage(json!({"action": "merge"})).await;
    assert_eq!(merged["merged"].as_array().unwrap().len(), 3, "{merged}");
    assert_eq!(
        git(&lab.repo, &["rev-parse", "main"]),
        merged["commit"].as_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(lab.repo.join("app.txt")).unwrap(),
        "one\ngood\nclash\n"
    );
    assert_eq!(
        std::fs::read_to_string(lab.repo.join("page.txt")).unwrap(),
        "new page\n"
    );
    assert_eq!(
        std::fs::read_to_string(lab.repo.join("notes.txt")).unwrap(),
        "not saved yet\n"
    );
    assert_eq!(git(&lab.repo, &["status", "--porcelain"]), "M notes.txt");
    for folder in [&good, &clash, &seen] {
        lab.woken(folder, "is merged into main").await;
    }

    // Handed in again after a fix, and approval never carries over to a new commit.
    std::fs::remove_file(red.join("broken")).unwrap();
    write(&red, "fixed.txt", "fixed\n");
    commit(&red, "fix");
    lab.submit("red", true).await;
    lab.manage(json!({"action": "batch"})).await;
    let card = lab.card(json!({"action": "ask_merge"})).await;
    write(&red, "more.txt", "slipped in\n");
    commit(&red, "more");
    lab.submit("red", true).await;
    lab.answer(&card, "m5", "Merge");
    lab.stop_manager().await;
    lab.manage(json!({"action": "batch"})).await;
    let refused = lab
        .call("manager", json!({"action": "merge"}))
        .await
        .unwrap_err();
    assert!(refused.contains("has not approved red (m5)"), "{refused}");
    lab.core.take().unwrap().shutdown().await;
}

fn find(dir: &Path, ending: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find(&path, ending) {
                return Some(found);
            }
        } else if path.to_string_lossy().ends_with(ending) {
            return Some(path);
        }
    }
    None
}
