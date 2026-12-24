use super::*;

impl EngineRpc {
    /// A copy of a chat up to a finished reply, as a side chat of its own.
    pub(super) fn fork_side_chat(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ForkParams {
            chat_id: String,
            source_chat_id: String,
            /// Where the fork hangs in the tree. Defaults to the
            /// source; a thread's own fork button passes the
            /// thread's parent so the copy lists as a sibling.
            #[serde(default, alias = "parentChatId")]
            created_by_chat_id: Option<String>,
            #[serde(default)]
            entry_id: Option<String>,
        }
        let p: ForkParams = parse_params(params)?;
        let created_by_chat_id = p
            .created_by_chat_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| p.source_chat_id.clone());
        let failed = |e: crate::EngineError| RpcError::Failed(e.to_string());
        let source = self
            .workspace
            .chat(&p.source_chat_id)
            .map_err(failed)?
            .ok_or_else(|| RpcError::Failed("Source chat no longer exists".into()))?;
        if source.device_id != self.doc_host.device_id() {
            return Err(RpcError::Failed(
                "Fork must be created on the source device".into(),
            ));
        }
        if let Some(existing) = self.workspace.chat(&p.chat_id).map_err(failed)? {
            if existing.created_by_chat_id.as_deref() == Some(created_by_chat_id.as_str()) {
                return RpcReply::value(&existing);
            }
            return Err(RpcError::Failed("Chat id already exists".into()));
        }
        let source_doc = self.doc_host.open_to_read(&p.source_chat_id).map_err(failed)?;
        let entries = source_doc
            .doc()
            .read_entries()
            .map_err(|e| RpcError::Failed(e.to_string()))?;
        let complete = |entry: &zeron_doc::SessionMessageEntry| {
            entry.role == zeron_doc::MessageRole::Assistant
                && entry.status == Some(zeron_doc::MessageStatus::Complete)
        };
        let boundary = match p.entry_id.as_deref() {
            Some(entry_id) => {
                let ix = entries
                    .iter()
                    .position(|entry| entry.id == entry_id)
                    .ok_or_else(|| {
                        RpcError::Failed("That reply is no longer in the chat.".into())
                    })?;
                if !complete(&entries[ix]) {
                    return Err(RpcError::Failed("Wait for the reply to finish.".into()));
                }
                ix
            }
            None => entries.iter().rposition(complete).ok_or_else(|| {
                RpcError::Failed("Wait for a completed response before forking this chat".into())
            })?,
        };
        let mut chat = source.clone();
        chat.id = p.chat_id;
        let record = zeron_proto::threads::ThreadRecord {
            started_with: zeron_proto::threads::StartedWith::Copy,
            ..zeron_proto::threads::ThreadRecord::opened_from(&created_by_chat_id)
        };
        record.mirror(&mut chat);
        chat.forked_from_chat_id = Some(source.id.clone());
        chat.thread = Some(record);
        chat.title = None; // Its first turn receives its own generated title.
        chat.archived = false;
        chat.created_at = chrono::Utc::now();
        chat.last_message_at = None;
        chat.last_message_preview = None;
        chat.last_reply_preview = None;
        chat.last_seen_at = None;
        chat.harness_session_id = None;
        chat.harness_session_cwd = None;
        chat.room_gen = Some(2);
        let target = self.doc_host.open(&chat.id).map_err(failed)?;
        let existing = target
            .doc()
            .read_entries()
            .map_err(|e| RpcError::Failed(e.to_string()))?;
        for entry in entries[..=boundary]
            .iter()
            .filter(|entry| !existing.iter().any(|e| e.id == entry.id))
        {
            let mut entry = entry.clone();
            for part in &mut entry.parts {
                match part {
                    zeron_doc::MessagePart::Input {
                        resolved, answers, ..
                    } => {
                        if !*resolved {
                            *answers = Some(Vec::new());
                        }
                        *resolved = true;
                    }
                    zeron_doc::MessagePart::Tool {
                        subagent_status, ..
                    } if *subagent_status == Some(zeron_doc::SubagentStatus::Running) => {
                        *subagent_status = Some(zeron_doc::SubagentStatus::Failed);
                    }
                    _ => {}
                }
            }
            crate::html_render::adopt_pages(&self.uploads, &chat.id, &mut entry);
            target
                .doc()
                .push_message(&entry)
                .map_err(|e| RpcError::Failed(e.to_string()))?;
        }
        let marker_id = format!("fork:{}", chat.id);
        if !existing.iter().any(|e| e.id == marker_id) {
            let source_title = source
                .title
                .clone()
                .or_else(|| source.last_message_preview.clone())
                .unwrap_or_else(|| "New session".into());
            target
                .doc()
                .push_message(&zeron_doc::SessionMessageEntry {
                    duration_ms: None,
                    id: marker_id.clone(),
                    role: zeron_doc::MessageRole::System,
                    parts: vec![zeron_doc::MessagePart::Fork {
                        id: marker_id,
                        source_chat_id: source.id.clone(),
                        source_title,
                    }],
                    created_at: chrono::Utc::now().timestamp_millis(),
                    device_id: self.doc_host.device_id().to_owned(),
                    status: Some(zeron_doc::MessageStatus::Complete),
                    continuation_of: None,
                    from_chat_id: None,
                    fork_import: false,
                    answers_request_id: None,
                })
                .map_err(|e| RpcError::Failed(e.to_string()))?;
        }
        self.doc_host.persist_fork(&target).map_err(failed)?;
        self.workspace.import_chat_row(&chat).map_err(failed)?;
        self.doc_host.share_with_copy(&chat.id);
        RpcReply::value(&chat)
    }
}
