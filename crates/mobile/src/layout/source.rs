//! The chat a view follows, as layout input. It is put together on the layout thread: reading a long chat must
//! not hold the thread that draws, and one thread keeps the chat's snapshots in their order.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use zeron_client::{ClientError, SessionHandle};
use zeron_doc::workspace::WorkspaceState;
use zeron_proto::HarnessId;

use super::facts::{Facts, FactsMemo, Spawn};
use super::mentions::{Mentions, State, chat_state};
use super::rows::{PendingUser, TranscriptInput};
use super::seams::{ChatRef, Chats};
use super::{Msg, files};
use crate::client_ffi::CoreClient;

pub(super) struct Source {
    pub seat: u64,
    pub client: Arc<CoreClient>,
    pub handle: SessionHandle,
    pub tx: Sender<Msg>,
    pub snap: Option<Arc<zeron_client::SessionSnapshot>>,
    around: Option<Around>,
}

/// The workspace around the chat's messages, read again once it or what they name changed.
struct Around {
    state: Arc<WorkspaceState>,
    workspace: Arc<zeron_client::WorkspaceSnapshot>,
    limits_rev: u64,
    refs: Vec<String>,
    spawns: Vec<Spawn>,
    harness: Option<HarnessId>,
    chats: Arc<Chats>,
    mentions: Arc<Mentions>,
    files: Option<Arc<files::FileScope>>,
}

impl Source {
    pub fn new(seat: u64, client: Arc<CoreClient>, handle: SessionHandle, tx: Sender<Msg>) -> Self {
        Self {
            seat,
            client,
            snap: Some(handle.snapshot()),
            handle,
            tx,
            around: None,
        }
    }

    pub fn input(&mut self, facts: &mut FactsMemo) -> Option<TranscriptInput> {
        let snap = self.snap.clone()?;
        let entries = snap.transcript_messages();
        let facts = facts.follow(&entries, Facts::of);
        let refs = || facts.iter().flat_map(|(_, facts)| &facts.said.refs);
        let spawns = || facts.iter().flat_map(|(_, facts)| &facts.said.spawns);
        let (state, limits_rev) = self.handle.workspace_state()?;
        let workspace = self.client.client().workspace();
        let stands = self.around.as_ref().is_some_and(|around| {
            Arc::ptr_eq(&around.state, &state)
                && Arc::ptr_eq(&around.workspace, &workspace)
                && around.limits_rev == limits_rev
                && around.refs.iter().eq(refs())
                && around.spawns.iter().eq(spawns())
        });
        if !stands {
            let (refs, spawns) = (refs().cloned().collect(), spawns().cloned().collect());
            self.around = Some(self.look_around(state, workspace, limits_rev, refs, spawns));
        }
        let around = self.around.as_ref()?;
        Some(TranscriptInput {
            entries,
            pending: snap
                .pending
                .iter()
                .map(|p| PendingUser {
                    id: p.message_id.clone(),
                    text: p.text.clone(),
                })
                .collect(),
            working: snap.working,
            behind: snap.behind,
            catching_up: snap.catching_up,
            working_since_ms: snap.working_since_ms,
            token_rate: snap.token_rate,
            controls: snap.controls.clone(),
            compaction: snap.compaction.clone(),
            streaming: snap.streaming,
            input_answers: snap.input_answers.clone(),
            harness: around.harness,
            chat_id: Some(self.handle.chat_id().to_owned()),
            chats: around.chats.clone(),
            workspace: Some(around.workspace.clone()),
            mentions: around.mentions.clone(),
            files: around.files.clone(),
            document: None,
        })
    }

    fn look_around(
        &self,
        state: Arc<WorkspaceState>,
        workspace: Arc<zeron_client::WorkspaceSnapshot>,
        limits_rev: u64,
        refs: Vec<String>,
        spawns: Vec<Spawn>,
    ) -> Around {
        let (client, chat_id) = (self.client.client(), self.handle.chat_id());
        let harness = workspace.session(chat_id).and_then(|session| {
            let wire = session.harness.clone()?;
            serde_json::from_value(serde_json::Value::String(wire)).ok()
        });
        let chats = std::iter::once(chat_id)
            .chain(refs.iter().map(String::as_str))
            .filter_map(|id| {
                let chat = ChatRef::of(&client.chat(id)?);
                Some((
                    id.to_owned(),
                    ChatRef {
                        limit: client.limit_resume(id),
                        working: id != chat_id
                            && workspace.session(id).is_some_and(|row| {
                                chat_state(chat.status, row.indicator) == State::Working
                            }),
                        ..chat
                    },
                ))
            })
            .collect();
        Around {
            harness,
            chats: Arc::new(chats),
            mentions: Arc::new(Mentions::of_session(client, chat_id, harness, &spawns)),
            files: self.file_scope(),
            state,
            workspace,
            limits_rev,
            refs,
            spawns,
        }
    }

    fn file_scope(&self) -> Option<Arc<files::FileScope>> {
        let chat = self.handle.chat_id().to_owned();
        let cwd = self.client.client().chat(&chat)?.cwd?;
        let (client, tx) = (self.client.client().clone(), Mutex::new(self.tx.clone()));
        let asked = cwd.clone();
        let ask = move |ask: files::Ask| {
            let (client, chat, tx) = (client.clone(), chat.clone(), tx.lock().unwrap().clone());
            let asked = asked.clone();
            zeron_client::runtime::handle().spawn(async move {
                let _ = tx.send(match ask {
                    files::Ask::Folder(dir) => {
                        let listed = match client.chat_folder(&chat, &dir).await {
                            Ok(folder) => Some((folder.files, folder.whole)),
                            // An answer too: the folder is gone.
                            Err(ClientError::HostError(_)) => Some((Vec::new(), true)),
                            Err(_) => None,
                        };
                        Msg::Folder(asked, dir, listed)
                    }
                    files::Ask::Outside(path) => {
                        let size = client.chat_file_size(&chat, &path).await.ok();
                        Msg::Outside(path, size)
                    }
                });
            });
        };
        Some(Arc::new(files::FileScope {
            cwd,
            ask: Box::new(ask),
        }))
    }
}
