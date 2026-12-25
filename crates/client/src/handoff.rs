use zeron_doc::MessageRole;
use zeron_proto::handoff::handoff_blocked;
use zeron_rpc::methods;

use crate::Client;
use crate::error::{ClientError, Result};
use crate::session::SessionHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffTarget {
    pub harness: String,
    pub name: String,
    pub model: String,
    pub model_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveTarget {
    pub device_id: String,
    pub name: String,
    pub blocked: Option<String>,
}

impl Client {
    pub async fn move_targets(&self, chat_id: &str) -> Vec<MoveTarget> {
        let Some(chat) = self.inner.workspace.chat(chat_id) else {
            return Vec::new();
        };
        let targets: Vec<zeron_proto::handoff::MoveTarget> = self
            .inner
            .host_rpc(
                &chat.device_id,
                methods::MOVE_CHAT_TARGETS,
                serde_json::json!({ "chatId": chat_id }),
            )
            .await
            .ok()
            .and_then(|reply| serde_json::from_value(reply["targets"].clone()).ok())
            .unwrap_or_default();
        let devices = self.workspace();
        targets
            .into_iter()
            .map(|target| {
                let online = devices
                    .devices
                    .iter()
                    .any(|device| device.id == target.device_id && device.online);
                MoveTarget {
                    blocked: target.reason.or_else(|| {
                        (!online).then(|| zeron_proto::handoff::MOVE_OFFLINE.to_string())
                    }),
                    device_id: target.device_id,
                    name: target.name,
                }
            })
            .collect()
    }

    pub async fn move_chat(&self, source_chat_id: &str, to_device_id: &str) -> Result<String> {
        let device_id = self
            .inner
            .workspace
            .chat(source_chat_id)
            .map(|chat| chat.device_id)
            .ok_or_else(|| ClientError::NotFound(source_chat_id.to_owned()))?;
        let reply = self
            .inner
            .host_rpc(
                &device_id,
                methods::MOVE_CHAT,
                serde_json::json!({
                    "sourceChatId": source_chat_id,
                    "chatId": crate::new_id(),
                    "toDeviceId": to_device_id,
                }),
            )
            .await?;
        self.host_created_chat(reply).await
    }

    pub async fn cancel_move(&self, chat_id: &str) -> Result<()> {
        let device_id = self
            .inner
            .workspace
            .chat(chat_id)
            .map(|chat| chat.device_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        self.inner
            .host_rpc(
                &device_id,
                methods::CANCEL_MOVE_CHAT,
                serde_json::json!({ "chatId": chat_id }),
            )
            .await?;
        Ok(())
    }

    /// Every offered harness with the model a handoff lands on: its catalog
    /// default, the first row.
    pub async fn handoff_targets(&self, device_id: &str) -> Vec<HandoffTarget> {
        let mut offered = self.list_harnesses(device_id).await;
        offered.retain(|harness| harness.offered());
        let targets = futures::future::join_all(offered.into_iter().map(|harness| async move {
            let models = self.list_models(device_id, &harness.id).await;
            models.into_iter().next().map(|model| HandoffTarget {
                harness: harness.id,
                name: harness.label,
                model: model.id,
                model_label: model.label,
            })
        }))
        .await;
        targets.into_iter().flatten().collect()
    }

    /// Returns the new chat's id. `target` is a `(harness, model)` pick;
    /// `None` keeps the source's agent (a project handoff).
    pub async fn continue_in_new_thread(
        &self,
        source_chat_id: &str,
        target: Option<(&str, &str)>,
        target_space_id: Option<&str>,
    ) -> Result<String> {
        let device_id = self
            .inner
            .workspace
            .chat(source_chat_id)
            .map(|chat| chat.device_id)
            .ok_or_else(|| ClientError::NotFound(source_chat_id.to_owned()))?;
        let mut params = serde_json::json!({
            "sourceChatId": source_chat_id,
            "chatId": crate::new_id(),
            "targetSpaceId": target_space_id,
        });
        if let Some((harness, model)) = target {
            params["harness"] = harness.into();
            params["model"] = model.into();
        }
        let reply = self
            .inner
            .host_rpc(&device_id, methods::CONTINUE_IN_NEW_THREAD, params)
            .await?;
        self.host_created_chat(reply).await
    }
}

impl SessionHandle {
    pub fn handoff_blocked(&self) -> bool {
        let snapshot = self.snapshot();
        let finished = snapshot.hydrated
            && snapshot.transcript().iter().any(|entry| {
                matches!(entry.role(), MessageRole::User | MessageRole::Assistant)
                    && !entry.is_streaming()
            });
        handoff_blocked(self.composer().live.indicator, finished)
    }
}
