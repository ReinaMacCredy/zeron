use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use zeron_doc::SessionCommandPayload;
use zeron_proto::{AgentAccount, AgentAccountsSnapshot, Chat, ChatConfig, HarnessId, Model, Session, SessionStatus, Space, UserInputAnswer};

use crate::agent_accounts::AgentAccounts;
use crate::plugins::agents::{AgentHost, Delivery, NewChat, NewProject, Pin, ProjectCreated};
use crate::registry::HarnessRegistry;
use crate::sessions::SessionsEngine;
use crate::workspace_host::WorkspaceHost;

pub struct EngineAgentHost {
    pub accounts: AgentAccounts,
    pub registry: Arc<HarnessRegistry>,
    pub data_dir: PathBuf,
    pub workspace: WorkspaceHost,
    pub sessions: SessionsEngine,
    pub doc_host: crate::DocHost,
    pub default_harness: HarnessId,
}

impl AgentHost for EngineAgentHost {
    fn accounts(&self, force: bool) -> BoxFuture<'static, Result<AgentAccountsSnapshot, String>> {
        let accounts = self.accounts.clone();
        let quiet = !crate::privacy::load(&self.data_dir).usage_checks;
        Box::pin(async move {
            let listed = if quiet {
                accounts.list_quietly().await
            } else {
                accounts.list(force).await
            };
            listed.map_err(|e| e.to_string())
        })
    }

    fn activate(&self, harness: HarnessId, account: String) -> BoxFuture<'static, Result<AgentAccountsSnapshot, String>> {
        let (accounts, voice) = (self.accounts.clone(), self.sessions.voice_manager());
        Box::pin(async move {
            voice.retire();
            let switched = accounts.activate(harness, &account).await.map_err(|e| e.to_string());
            if switched.is_ok() && harness == HarnessId::Codex {
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            switched
        })
    }

    fn models(&self, harness: HarnessId) -> BoxFuture<'static, Result<Vec<Model>, String>> {
        let (registry, data_dir) = (self.registry.clone(), self.data_dir.clone());
        Box::pin(async move {
            let lease = Arc::new(registry.execution_lease(harness).await);
            let resolved = registry.resolve(harness).map_err(|e| e.to_string())?;
            crate::model_catalogs::list_with_lease(&data_dir, resolved, false, Some(lease))
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn chats(&self) -> Vec<Chat> {
        self.workspace.read_chats().unwrap_or_default()
    }

    fn sessions(&self) -> Vec<Session> {
        self.sessions.watch_sessions().borrow().clone()
    }

    fn set_chat_config(&self, chat: &str, config: ChatConfig) -> Result<(), String> {
        self.sessions.voice_manager().retire_chat(chat);
        self.workspace.set_chat_config(chat, &config).map(drop).map_err(|e| e.to_string())
    }

    fn status(&self, chat: &str) -> Option<SessionStatus> {
        let here = self.sessions.watch_sessions().borrow().iter().find(|s| s.chat_id == chat).map(|s| s.status);
        here.or_else(|| {
            self.workspace
                .read_sessions()
                .ok()?
                .into_iter()
                .find(|s| s.chat_id == chat)
                .map(|s| s.status)
        })
    }

    fn deliver(&self, chat: &str, text: &str, attachments: Vec<String>, how: Delivery) -> Result<String, String> {
        let failed = |e: crate::EngineError| e.to_string();
        match how {
            Delivery::Queue => self.doc_host.queue_message_with_behavior(chat, text, attachments, true).map_err(failed),
            Delivery::Steer => {
                if !attachments.is_empty() {
                    return Err("A steer carries words only: queue a message with files".into());
                }
                let id = crate::new_id();
                let payload = SessionCommandPayload::Steer { prompt: text.to_owned(), message_id: Some(id.clone()) };
                self.doc_host.queue_command_with_transfers(chat, payload, Vec::new()).map_err(failed)?;
                Ok(id)
            }
            Delivery::Run => {
                let mut request = self
                    .doc_host
                    .request_from_chat_row(chat, text)
                    .ok_or_else(|| format!("There's no chat {chat}"))?;
                if request.cwd.is_empty() {
                    request.cwd = "~".into();
                }
                request.attachments = attachments;
                let id = crate::new_id();
                let payload = SessionCommandPayload::Run { request, message_id: id.clone() };
                self.doc_host.queue_command_with_transfers(chat, payload, Vec::new()).map_err(failed)?;
                Ok(id)
            }
        }
    }

    fn pin_mechanism(&self, account: &AgentAccount) -> Option<&'static str> {
        self.accounts.pin_mechanism(account)
    }

    fn pins(&self) -> Vec<Pin> {
        self.accounts
            .pins()
            .into_iter()
            .map(|p| Pin { chat: p.chat, harness: p.harness, account: p.account, since: p.since })
            .collect()
    }

    fn set_pin(&self, harness: HarnessId, chat: &str, account: Option<&str>) -> Result<(), String> {
        self.accounts.set_pin(harness, chat, account);
        Ok(())
    }

    fn create_chat(&self, new: &NewChat) -> Result<(), String> {
        if new.device.as_deref().is_some_and(|d| zeron_proto::is_cloud_device(d, "")) {
            return Err("A Cloud chat is started from the composer".into());
        }
        self.workspace
            .create_chat(
                &new.chat_id,
                new.project.as_deref(),
                new.device.as_deref(),
                Some(new.config.clone()),
                new.cwd.clone(),
            )
            .map_err(|e| e.to_string())
    }

    fn unopen_chat(&self, chat: &str) {
        self.doc_host.unopen_chat(chat);
    }

    fn projects(&self) -> Result<Vec<Space>, String> {
        self.workspace
            .read_spaces()
            .map(|spaces| {
                spaces
                    .into_iter()
                    .filter(|s| s.device_id == self.workspace.device_id())
                    .collect()
            })
            .map_err(|e| e.to_string())
    }

    fn create_project(&self, new: &NewProject) -> Result<ProjectCreated, String> {
        let (space, existed) = self
            .workspace
            .create_space_resolved(
                &crate::new_id(),
                self.workspace.device_id(),
                &new.path,
                new.name.clone(),
                std::path::Path::new(&new.path).join(".git").exists(),
            )
            .map_err(|e| e.to_string())?;
        Ok(ProjectCreated {
            id: space.id,
            path: new.path.clone(),
            existed,
        })
    }

    fn pending_input(&self, chat: &str) -> Result<Option<String>, String> {
        self.doc_host.pending_input(chat).map_err(|e| e.to_string())
    }

    fn answer(&self, chat: &str, request: &str, answers: Vec<UserInputAnswer>) -> Result<String, String> {
        let questions = self.doc_host.pending_questions(chat, request).unwrap_or_default();
        if questions.iter().any(|q| q.kind.is_some()) {
            return Err("That is a computer-use or browser consent card: only the person can answer it, in Zeron".into());
        }
        let payload = SessionCommandPayload::RespondInput { request_id: request.to_owned(), answers };
        self.doc_host.queue_command_with_transfers(chat, payload, Vec::new()).map_err(|e| e.to_string())
    }

    fn mark_sent_by(&self, chat: &str, id: &str, by: serde_json::Value) {
        if let Err(error) = self.doc_host.mark_sent_by(chat, id, by) {
            tracing::warn!(%chat, %error, "plugins: who sent a message wasn't recorded");
        }
    }

    fn default_harness(&self) -> Option<HarnessId> {
        Some(self.default_harness)
    }
}
