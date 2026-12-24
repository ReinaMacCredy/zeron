use super::*;
use zeron_proto::{AccessMode, CLIENT_CHAT_PREFIX};

impl EngineRpc {
    /// The hidden chat a client outside Zeron acts as: one for each client
    /// name and folder on this device, in full access, made on first use.
    pub(super) fn client_chat(&self, name: &str, cwd: &str) -> Result<String, RpcError> {
        let failed = |e: crate::EngineError| RpcError::Failed(e.to_string());
        let name: String = name.trim().chars().take(80).collect();
        if name.is_empty() {
            return Err(RpcError::BadParams("name is required".into()));
        }
        let folder = std::fs::canonicalize(cwd)
            .ok()
            .filter(|folder| folder.is_dir())
            .ok_or_else(|| RpcError::BadParams(format!("cwd {cwd} is not a directory")))?;
        let device = &self.engine_info.device_id;
        // Matched on resolved paths and kept as the project spells it: a client's shell often reports a symlinked folder resolved.
        let space = self
            .workspace
            .read_spaces()
            .map_err(failed)?
            .into_iter()
            .filter(|space| space.device_id == *device)
            .filter_map(|space| {
                let root = std::fs::canonicalize(&space.path).ok()?;
                let rest = folder.strip_prefix(&root).ok()?.to_path_buf();
                Some((root.as_os_str().len(), space, rest))
            })
            .max_by_key(|(depth, ..)| *depth);
        let cwd = match &space {
            Some((_, space, rest)) if rest.as_os_str().is_empty() => space.path.clone(),
            Some((_, space, rest)) => std::path::Path::new(&space.path)
                .join(rest)
                .to_string_lossy()
                .into_owned(),
            None => folder.to_string_lossy().into_owned(),
        };
        let mut config = self.doc_host.default_chat_config();
        config.access = AccessMode::FullAccess;
        let found = self
            .workspace
            .read_chats()
            .map_err(failed)?
            .into_iter()
            .filter(|chat| {
                zeron_proto::is_client_chat(&chat.id)
                    && chat.device_id == *device
                    && !chat.archived
                    && chat.title.as_deref() == Some(name.as_str())
                    && chat.cwd.as_deref() == Some(cwd.as_str())
            })
            .max_by_key(|chat| chat.created_at);
        if let Some(chat) = found {
            if chat.config.as_ref() != Some(&config) {
                self.workspace
                    .set_chat_config(&chat.id, &config)
                    .map_err(failed)?;
            }
            return Ok(chat.id);
        }
        let chat = format!("{CLIENT_CHAT_PREFIX}{}", uuid::Uuid::new_v4());
        self.workspace
            .create_chat(
                &chat,
                space.as_ref().map(|(_, space, _)| space.id.as_str()),
                Some(device),
                Some(config),
                Some(cwd),
            )
            .map_err(failed)?;
        self.workspace.rename_chat(&chat, &name).map_err(failed)?;
        Ok(chat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use zeron_proto::SandboxLevel;
    use zeron_rpc::{Caller, with_caller};

    #[tokio::test]
    async fn a_client_has_one_hidden_full_access_chat_for_its_name_and_folder_and_it_never_runs() {
        let temp = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble_with_profile(
            crate::EngineProfile::local(temp.path()).unwrap(),
            std::sync::Arc::new(HarnessRegistry::new()),
            HarnessId::Codex,
            None,
        )
        .unwrap();
        let rpc = core.rpc_service();
        let here = temp.path().to_str().unwrap();

        let chat = rpc.client_chat(" Claude Code ", here).unwrap();
        assert!(zeron_proto::is_client_chat(&chat));
        assert_eq!(rpc.client_chat("Claude Code", here).unwrap(), chat);
        assert_ne!(rpc.client_chat("Codex", here).unwrap(), chat);
        assert_ne!(
            rpc.client_chat("Claude Code", elsewhere.path().to_str().unwrap())
                .unwrap(),
            chat
        );
        assert!(rpc.client_chat(" ", here).is_err());
        assert!(rpc.client_chat("Claude Code", "/no/such/folder").is_err());

        // A folder inside a project lands in it, however the client's shell spells the path.
        let project = elsewhere.path().join("project");
        std::fs::create_dir_all(project.join("src")).unwrap();
        core.workspace
            .create_space(
                "space",
                &core.device_id,
                project.to_str().unwrap(),
                None,
                false,
            )
            .unwrap();
        let resolved = std::fs::canonicalize(&project).unwrap().join("src");
        let inside = rpc
            .client_chat("Claude Code", resolved.to_str().unwrap())
            .unwrap();
        let row = core.workspace.chat(&inside).unwrap().unwrap();
        assert_eq!(row.space_id.as_deref(), Some("space"));
        assert_eq!(row.cwd.as_deref(), project.join("src").to_str());

        let row = core.workspace.chat(&chat).unwrap().unwrap();
        assert!(row.is_system() && !row.is_top_level());
        assert_eq!(row.title.as_deref(), Some("Claude Code"));
        assert_eq!(row.device_id, core.device_id);
        let config = row.config.clone().unwrap();
        assert_eq!(
            (config.sandbox, config.access),
            (SandboxLevel::WorkspaceWrite, AccessMode::FullAccess)
        );

        let mut lowered = config.clone();
        lowered.access = AccessMode::Supervised;
        core.workspace.set_chat_config(&chat, &lowered).unwrap();
        assert_eq!(rpc.client_chat("Claude Code", here).unwrap(), chat);
        assert_eq!(
            core.workspace.chat(&chat).unwrap().unwrap().config,
            Some(config)
        );

        // Its ceiling is its own config, a full-access chat's: the person's would let danger-full-access through.
        let gated = with_caller(Caller::Agent { chat: Some(chat.clone()) }, async {
            rpc.agent_gate(
                methods::MUTATE,
                json!({"op":"createChat", "chatId":"new", "deviceId":core.device_id,
                    "config":{"harness":"codex","sandbox":"danger-full-access","access":"full-access"}}),
            )
        })
        .await
        .unwrap();
        assert_eq!(gated["config"]["sandbox"], "workspace-write");
        assert_eq!(gated["config"]["access"], "full-access");
        assert!(rpc.chat_in_full_access(Some(&chat)));

        core.doc_host
            .queue_message(&chat, "typed in by hand", Vec::new())
            .unwrap();
        assert!(
            core.doc_host
                .post_between_turns(&chat, "wake-1", "a delegated result", &[])
                .await
                .unwrap()
        );
        core.doc_host
            .drain_queue(&core.doc_host.open(&chat).unwrap())
            .await;
        let request: zeron_proto::RunRequest = serde_json::from_value(json!({
            "prompt": "run", "cwd": here, "sandbox": "workspace-write"
        }))
        .unwrap();
        let refused = core
            .sessions
            .dispatch(&chat, HarnessId::Codex, request, None)
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("runs no agent"), "{refused}");
        assert!(core.sessions.session_status(&chat).is_none());
        let taken: Vec<String> = core
            .doc_host
            .take_thread_messages(&chat)
            .unwrap()
            .into_iter()
            .map(|row| row.text)
            .collect();
        assert_eq!(taken, ["typed in by hand", "a delegated result"]);
        core.sessions.shutdown().await;
    }
}
