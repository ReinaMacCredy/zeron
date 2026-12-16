use std::path::Path;

use chrono::Utc;
use zeron_proto::compare::{
    CompareKept, CompareRef, KeepCompareParams, KeepOutcome, StartCompareParams, UndoKeepOutcome,
    compare_of_entry, prompt_entry_id,
};
use zeron_proto::{Chat, DelegationStatus, DelegationWake, SidebarSectionChange};

use super::delegation::{TITLE_CHARS, clip, failure};
use super::*;
use crate::registry::DelegationSettings;

const KEY_PREFIX: &str = "compare:";

fn agent_name(chat: &Chat) -> &str {
    chat.config
        .as_ref()
        .map_or("Agent", |config| config.harness.display_name())
}

fn agent_label(chat: &Chat) -> String {
    match chat
        .config
        .as_ref()
        .and_then(|config| config.model.as_deref())
    {
        Some(model) => format!("{} · {model}", agent_name(chat)),
        None => agent_name(chat).to_string(),
    }
}

fn compare_ref(chat: &Chat) -> Option<&CompareRef> {
    chat.delegation.as_ref()?.compare.as_ref()
}

impl DocHost {
    fn compare_workspace(&self) -> Result<&WorkspaceHost, EngineError> {
        self.workspace()
            .ok_or_else(|| failure("orchestration_error", "workspace not wired"))
    }

    /// The checkout a chat works in: its folder, else its project's.
    fn checkout_of(&self, chat: &Chat) -> Option<String> {
        chat.cwd.clone().or_else(|| {
            let space = chat.space_id.as_deref()?;
            Some(self.workspace()?.space(space).ok()??.path)
        })
    }

    /// A Compare child and its source chat, both hosted here.
    fn compare_child(&self, chat_id: &str) -> Result<(Chat, Chat, CompareRef), EngineError> {
        let workspace = self.compare_workspace()?;
        let child = workspace
            .chat(chat_id)?
            .ok_or_else(|| failure("thread_not_found", chat_id))?;
        let compare = compare_ref(&child)
            .cloned()
            .ok_or_else(|| failure("invalid_request", "this chat is not part of a Compare"))?;
        let owner = child
            .delegated_by()
            .and_then(|owner| workspace.chat(owner).ok().flatten())
            .ok_or_else(|| failure("thread_not_found", "the Compare's source chat"))?;
        if !self.is_host(&owner.id) {
            return Err(failure(
                "invalid_request",
                "act on a Compare from the device that hosts its chat",
            ));
        }
        Ok((child, owner, compare))
    }

    pub async fn start_compare(
        &self,
        params: StartCompareParams,
        limits: DelegationSettings,
    ) -> Result<serde_json::Value, EngineError> {
        let text = params.text.trim();
        if text.is_empty() {
            return Err(failure("invalid_request", "text is empty"));
        }
        if params.agents.len() < 2 {
            return Err(failure(
                "invalid_request",
                "Compare needs at least two agents",
            ));
        }
        let workspace = self.compare_workspace()?;
        let owner = workspace
            .chat(&params.owner_chat_id)?
            .ok_or_else(|| failure("thread_not_found", &params.owner_chat_id))?;
        if !self.is_host(&owner.id) {
            return Err(failure(
                "invalid_request",
                "compare from the device that hosts this chat",
            ));
        }
        let request = params
            .client_request_id
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map_or_else(new_id, str::to_string);
        let prefix = format!("{KEY_PREFIX}{request}:");
        let key = |order: usize| format!("{prefix}{order}");
        let mine = |chat: &Chat, key: &str| {
            chat.delegation.as_ref().is_some_and(|d| {
                d.delegated_by_chat_id == owner.id && d.client_request_id.as_deref() == Some(key)
            })
        };
        let earlier = workspace
            .read_chats()?
            .iter()
            .filter(|chat| {
                chat.delegation.as_ref().is_some_and(|d| {
                    d.delegated_by_chat_id == owner.id
                        && d.client_request_id
                            .as_deref()
                            .is_some_and(|key| key.starts_with(&prefix))
                })
            })
            .find_map(|chat| Some(compare_ref(chat)?.id.clone()));
        if earlier.is_none() && self.sessions().is_some_and(|s| s.turn_in_flight(&owner.id)) {
            return Err(failure(
                "invalid_request",
                "this chat is answering; compare once its turn ends",
            ));
        }
        let compare_id = earlier.unwrap_or_else(new_id);
        let folder = self.checkout_of(&owner);
        let base = match (self.inner.repos.get(), folder.as_deref()) {
            (Some(repos), Some(folder)) => repos.head_sha(Path::new(folder)).await.ok().flatten(),
            _ => None,
        };
        let entry = prompt_entry_id(&compare_id);
        let handle = self.open(&owner.id)?;
        handle.write_user_message(&entry, text, now_ms())?;
        handle.publish_messages();
        let mut children = Vec::new();
        let mut started = Vec::new();
        let mut first_error = None;
        for (order, agent) in params.agents.iter().enumerate() {
            let task = DelegateTaskParams {
                owner_chat_id: owner.id.clone(),
                task: text.to_string(),
                title: Some(match agent.model.as_deref() {
                    Some(model) => format!("{} · {model}", agent.harness.display_name()),
                    None => agent.harness.display_name().to_string(),
                }),
                harness: Some(agent.harness),
                model: agent.model.clone(),
                reasoning: agent.reasoning,
                wake: Some(DelegationWake::Never),
                client_request_id: Some(key(order)),
                cwd: folder.clone(),
                worktree: base.is_some(),
                compare: Some(CompareRef {
                    id: compare_id.clone(),
                    order: order as u32,
                    base: base.clone(),
                    files: None,
                    kept: None,
                }),
                ..Default::default()
            };
            let made = match self.delegate_task(task, limits).await {
                Ok(view) => Ok(view.task_id),
                Err(err) => workspace
                    .read_chats()?
                    .into_iter()
                    .find(|chat| mine(chat, &key(order)))
                    .map(|chat| chat.id)
                    .ok_or(err),
            };
            match made {
                Ok(chat_id) => {
                    children.push(serde_json::json!({ "chatId": chat_id, "taskId": chat_id }));
                    started.push(chat_id);
                }
                Err(err) => {
                    children.push(serde_json::json!({ "error": err.to_string() }));
                    first_error.get_or_insert(err);
                }
            }
        }
        if started.is_empty() {
            if handle
                .doc
                .read_entries()?
                .last()
                .is_some_and(|last| last.id == entry)
            {
                handle.doc.truncate_from(&entry)?;
                handle.publish_messages();
            }
            return Err(
                first_error.unwrap_or_else(|| failure("orchestration_error", "no agent started"))
            );
        }
        let first_line = text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(text);
        let section = format!("compare-{compare_id}");
        let name: String = format!("Compare: {}", clip(first_line, TITLE_CHARS))
            .chars()
            .take(120)
            .collect();
        let group = |change| {
            workspace.change_sidebar_pin(&zeron_proto::SidebarPinChange::Section { change })
        };
        let grouped = group(SidebarSectionChange::Create {
            id: section.clone(),
            name,
        })
        .and_then(|()| {
            started.iter().try_for_each(|chat_id| {
                group(SidebarSectionChange::Assign {
                    session_id: chat_id.clone(),
                    section_id: Some(section.clone()),
                    after: None,
                    before: None,
                })
            })
        });
        if let Err(err) = grouped {
            tracing::debug!(compare = %compare_id, error = %err, "grouping a Compare's chats failed");
        }
        Ok(serde_json::json!({ "compareId": compare_id, "children": children }))
    }

    /// The files a settled Compare child changed in its own worktree.
    pub(super) async fn count_compare_files(&self, chat_id: &str) {
        let Some(workspace) = self.workspace() else {
            return;
        };
        let Some(child) = workspace.chat(chat_id).ok().flatten() else {
            return;
        };
        let (Some(base), Some(cwd)) = (
            compare_ref(&child).and_then(|compare| compare.base.clone()),
            child.cwd.clone(),
        ) else {
            return;
        };
        let source = child
            .delegated_by()
            .and_then(|owner| workspace.chat(owner).ok().flatten())
            .and_then(|owner| self.checkout_of(&owner));
        if source.as_deref() == Some(cwd.as_str()) {
            return;
        }
        let files = match crate::compare::changed_files(Path::new(&cwd), &base).await {
            Ok(files) => files.len() as u32,
            Err(err) => {
                tracing::debug!(chat = %chat_id, error = %err, "counting a Compare child's files failed");
                return;
            }
        };
        let counted = workspace.update_chat_delegation(chat_id, |d| match d.compare.as_mut() {
            Some(compare) if compare.files != Some(files) => {
                compare.files = Some(files);
                true
            }
            _ => false,
        });
        if let Err(err) = counted {
            tracing::warn!(chat = %chat_id, error = %err, "recording a Compare child's files failed");
        }
    }

    pub async fn keep_compare(
        &self,
        params: KeepCompareParams,
    ) -> Result<KeepOutcome, EngineError> {
        let _keeping = self.inner.delegation_lock.lock().await;
        let (child, owner, compare) = self.compare_child(&params.chat_id)?;
        let workspace = self.compare_workspace()?;
        if let Some(kept) = &compare.kept {
            return Ok(KeepOutcome::Kept {
                merged: kept.merge.is_some(),
                merge: kept.merge.clone(),
            });
        }
        if child.delegation.as_ref().map(|d| d.status) != Some(DelegationStatus::Completed) {
            return Err(failure(
                "invalid_request",
                "only a finished answer can be kept",
            ));
        }
        if workspace.read_chats()?.iter().any(|chat| {
            compare_ref(chat).is_some_and(|other| other.id == compare.id && other.kept.is_some())
        }) {
            return Err(failure(
                "invalid_request",
                "another answer of this Compare is kept; undo it first",
            ));
        }
        let source = self.checkout_of(&owner);
        let outcome = match (
            params.without_merge,
            compare.base.as_deref(),
            child.branch.as_deref(),
            child.cwd.as_deref(),
            source.as_deref(),
        ) {
            (false, Some(base), Some(branch), Some(worktree), Some(source))
                if source != worktree =>
            {
                crate::compare::merge_kept(
                    Path::new(source),
                    Path::new(worktree),
                    branch,
                    base,
                    &format!("Compare: {}'s answer", agent_name(&child)),
                )
                .await
            }
            _ => KeepOutcome::Kept {
                merged: false,
                merge: None,
            },
        };
        if let KeepOutcome::Kept { merge, .. } = &outcome {
            workspace.update_chat_delegation(&child.id, |d| {
                let Some(compare) = d.compare.as_mut() else {
                    return false;
                };
                compare.kept = Some(CompareKept {
                    at: Utc::now(),
                    carried: false,
                    merge: merge.clone(),
                });
                true
            })?;
        }
        Ok(outcome)
    }

    pub async fn undo_compare_keep(&self, chat_id: &str) -> Result<UndoKeepOutcome, EngineError> {
        let _keeping = self.inner.delegation_lock.lock().await;
        let (child, owner, compare) = self.compare_child(chat_id)?;
        let kept = compare
            .kept
            .ok_or_else(|| failure("invalid_request", "this answer is not kept"))?;
        let reset = match (&kept.merge, self.checkout_of(&owner)) {
            (Some(merge), Some(source)) => crate::compare::undo_merge(Path::new(&source), merge)
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(chat = %chat_id, error = %err, "undoing a Compare merge failed");
                    false
                }),
            _ => false,
        };
        self.compare_workspace()?
            .update_chat_delegation(&child.id, |d| {
                d.compare
                    .as_mut()
                    .and_then(|compare| compare.kept.take())
                    .is_some()
            })?;
        Ok(UndoKeepOutcome {
            reset,
            merge_stays: kept.merge.is_some() && !reset,
        })
    }

    pub async fn retry_compare(&self, chat_id: &str) -> Result<(), EngineError> {
        let (child, owner, compare) = self.compare_child(chat_id)?;
        let failed = child.delegation.as_ref().is_some_and(|d| {
            matches!(
                d.status,
                DelegationStatus::Failed
                    | DelegationStatus::Interrupted
                    | DelegationStatus::Cancelled
            )
        });
        if !failed {
            return Err(failure(
                "invalid_request",
                "only a failed answer can be retried",
            ));
        }
        let asked = prompt_entry_id(&compare.id);
        let text = self
            .open(&owner.id)?
            .doc
            .read_entries()?
            .iter()
            .find(|entry| entry.id == asked)
            .map(crate::sessions::entry_text)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                failure(
                    "invalid_request",
                    "the Compare's request is gone from its chat",
                )
            })?;
        // (Never made, or gone since: the retry gets a worktree of its own again.)
        let gone = child
            .cwd
            .as_deref()
            .is_some_and(|cwd| !Path::new(cwd).is_dir());
        if compare.base.is_some() && (gone || self.checkout_of(&child) == self.checkout_of(&owner))
        {
            self.give_worktree(chat_id, compare.base.clone()).await?;
        }
        let anchor = self.queue_message(chat_id, &text, Vec::new())?;
        self.compare_workspace()?
            .update_chat_delegation(chat_id, |d| {
                d.status = DelegationStatus::Running;
                d.anchor = anchor.clone();
                d.cancel_requested = false;
                d.summary = None;
                d.started_at = Utc::now();
                d.completed_at = None;
                d.delivery = None;
                d.progress = None;
                d.pane_facts = None;
                if let Some(compare) = d.compare.as_mut() {
                    compare.files = None;
                }
                true
            })?;
        let handle = self.open(chat_id)?;
        handle.queue_paused.store(false, Ordering::Release);
        self.drain_queue(&handle).await;
        Ok(())
    }

    /// What the source agent's next turn learns of its Compares: each request
    /// it has not seen, and each kept answer it has not been told of.
    pub(crate) fn compare_context(&self, chat_id: &str, user_entry_id: &str) -> Option<String> {
        let workspace = self.workspace()?;
        let chats = workspace.read_chats().ok()?;
        let children: Vec<&Chat> = chats
            .iter()
            .filter(|chat| chat.delegated_by() == Some(chat_id) && compare_ref(chat).is_some())
            .collect();
        if children.is_empty() {
            return None;
        }
        let entries: Vec<SessionMessageEntry> = self
            .open(chat_id)
            .ok()?
            .doc
            .read_entries()
            .ok()?
            .into_iter()
            .filter(|entry| entry.id != user_entry_id)
            .collect();
        let sent = entries
            .iter()
            .rposition(|entry| {
                entry.role == MessageRole::User
                    && compare_of_entry(&entry.id).is_none()
                    && entry.answers_request_id.is_none()
            })
            .map_or(0, |at| at + 1);
        let mut ids: Vec<&str> = entries[sent..]
            .iter()
            .filter(|entry| entry.role == MessageRole::User)
            .filter_map(|entry| compare_of_entry(&entry.id))
            .collect();
        let kept: Vec<&Chat> = children
            .iter()
            .copied()
            .filter(|chat| {
                compare_ref(chat)
                    .and_then(|c| c.kept.as_ref())
                    .is_some_and(|k| !k.carried)
            })
            .collect();
        for chat in &kept {
            let id = compare_ref(chat)?.id.as_str();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let blocks: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                let asked = prompt_entry_id(id);
                let request = entries
                    .iter()
                    .find(|entry| entry.id == asked)
                    .map(crate::sessions::entry_text)?;
                let count = children
                    .iter()
                    .filter(|chat| compare_ref(chat).is_some_and(|c| c.id == *id))
                    .count();
                let mut block = format!(
                    "The person sent this request to {count} agents at once (Compare), each answering in a chat of its own:\n<request>\n{request}\n</request>"
                );
                match kept.iter().find(|chat| compare_ref(chat).is_some_and(|c| c.id == *id)) {
                    Some(chat) => {
                        let delegation = chat.delegation.as_ref()?;
                        let merged = compare_ref(chat)
                            .and_then(|c| c.kept.as_ref()?.merge.as_ref())
                            .filter(|merge| !merge.files.is_empty())
                            .map(|merge| {
                                format!(
                                    " Its changes are merged into this checkout: {}.",
                                    merge.files.join(", ")
                                )
                            })
                            .unwrap_or_default();
                        block.push_str(&format!(
                            "\nThey kept the answer of {}.{merged} It is quoted below:\n<result>\n{}\n</result>",
                            agent_label(chat),
                            zeron_proto::delegation::quoted_result(&self.result_of(chat, delegation))
                        ));
                    }
                    None => block.push_str(
                        "\nNo answer is kept yet; each agent's answer stays in its own chat.",
                    ),
                }
                Some(block)
            })
            .collect();
        for chat in &kept {
            let carried = workspace.update_chat_delegation(&chat.id, |d| {
                let Some(kept) = d.compare.as_mut().and_then(|c| c.kept.as_mut()) else {
                    return false;
                };
                kept.carried = true;
                true
            });
            if let Err(err) = carried {
                tracing::warn!(chat = %chat.id, error = %err, "marking a kept answer told failed");
            }
        }
        (!blocks.is_empty()).then(|| {
            format!(
                "<compare_results>\n{}\n</compare_results>",
                blocks.join("\n\n")
            )
        })
    }
}
