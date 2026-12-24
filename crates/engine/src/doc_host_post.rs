use super::*;

/// Something Zeron tells a chat that the person did not write. Who hears it, when and in which words
/// is its sender's; how it gets into the chat is decided here, for every sender.
#[derive(Default)]
pub(crate) struct Post {
    pub text: String,
    /// The thread it speaks of, shown as its sender.
    pub from: Option<String>,
    /// The question it carries: once that is answered, the post is dropped.
    pub request: Option<String>,
    /// The delegated tasks whose results it brings.
    pub tasks: Vec<String>,
    /// The threads whose ends led to it, kept with its row in the synced transcript.
    pub causes: Vec<String>,
}

impl DocHost {
    fn post_row(&self, handle: &ChatDocHandle, id: &str, post: Post) -> QueuedMessage {
        QueuedMessage {
            issued_at: now_ms(),
            computer_generation: Some(handle.doc.computer_generation()),
            engine_sent: post.from.is_none(),
            from_chat_id: post.from,
            input_request: post.request,
            delegated_tasks: post.tasks,
            ..QueuedMessage::new(id, post.text, self.inner.config.device_id.clone())
        }
    }

    /// Reaches a running turn at its next step where the agent takes that, else goes next.
    pub(crate) async fn post(&self, chat_id: &str, mut post: Post) -> Result<(), EngineError> {
        let handle = self.open(chat_id)?;
        let causes = std::mem::take(&mut post.causes);
        let row_id = {
            let _drain = handle.drain_lock.lock().await;
            let row = self.post_row(&handle, &new_id(), post);
            handle.doc.insert_queued(handle.steer_slot(&row.id)?, &row)?;
            if !causes.is_empty() {
                let by = serde_json::json!({ "watch": causes, "at": now_ms() });
                if let Err(err) = handle.doc.mark_sent_by(&row.id, by) {
                    tracing::warn!(chat = %chat_id, error = %err, "finish wake's causes not kept");
                }
            }
            handle.publish_queue();
            self.save_snapshot(&handle);
            row.id
        };
        self.deliver_post(&handle, &row_id).await
    }

    /// [`Self::post`] for news that often lands in a bunch: it waits a moment, and what
    /// lands meanwhile joins the same row. `joins` reads the threads a waiting row already speaks of,
    /// `about` is the one this adds, and `compose` writes the row for all of them.
    pub(super) async fn post_with_others(
        &self,
        handle: Arc<ChatDocHandle>,
        about: &str,
        joins: impl Fn(&QueuedMessage) -> Option<Vec<String>>,
        compose: impl Fn(&[String]) -> Post,
    ) -> Result<(), EngineError> {
        let row_id = {
            let _drain = handle.drain_lock.lock().await;
            let queue = handle.doc.read_queue()?;
            let waiting = queue
                .iter()
                .enumerate()
                .find_map(|(index, row)| Some((index, row, joins(row)?)));
            let joined = waiting.is_some();
            let row = if let Some((index, row, mut threads)) = waiting {
                threads.retain(|id| id != about);
                threads.push(about.to_owned());
                handle.doc.take_queued(&row.id)?;
                let row = QueuedMessage {
                    issued_at: row.issued_at,
                    ..self.post_row(&handle, &row.id, compose(&threads))
                };
                handle.doc.insert_queued(index, &row)?;
                row
            } else {
                let row = self.post_row(&handle, &new_id(), compose(&[about.to_owned()]));
                let slot = handle.steer_slot(&row.id)?;
                handle.hold_handback(&row.id);
                handle.doc.insert_queued(slot, &row)?;
                row
            };
            handle.publish_queue();
            self.save_snapshot(&handle);
            if joined {
                return Ok(());
            }
            row.id
        };
        let host = self.clone();
        self.spawn_worker(async move {
            tokio::time::sleep(delegation::handback_settle()).await;
            if let Err(err) = host.deliver_post(&handle, &row_id).await {
                tracing::warn!(chat = %handle.chat_id, error = %err, "delivering a wake failed");
            }
        });
        Ok(())
    }

    /// Only starts a turn: `false` while the chat is busy, and its sender keeps it.
    pub(crate) async fn post_between_turns(
        &self,
        chat_id: &str,
        message_id: &str,
        text: &str,
        dividers: &[zeron_proto::tandem::TandemRecord],
    ) -> Result<bool, EngineError> {
        let Some(_dispatch) = self.dispatch_guard() else {
            return Ok(false);
        };
        let Some(sessions) = self.sessions() else {
            return Ok(false);
        };
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!("this device no longer hosts chat {chat_id}")));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        // Between two legs of a Tandem pair the chat is as busy as in a turn.
        if sessions.turn_in_flight(chat_id) || sessions.tandem().holds(chat_id) {
            return Ok(false);
        }
        // A wake that failed to dispatch comes here again under a new id: an
        // executor's chat gets one hand-back divider after each hand-off to it.
        let entries = if dividers.is_empty() {
            Vec::new()
        } else {
            handle.doc.read_entries().unwrap_or_default()
        };
        let handed_back = |chat: Option<&str>| {
            entries
                .iter()
                .rev()
                .find_map(|entry| {
                    entry.parts.iter().find_map(|part| match part {
                        MessagePart::Tandem { record, .. } if record.chat.as_deref() == chat => {
                            Some(record.leg == zeron_proto::tandem::TandemLeg::Planner)
                        }
                        _ => None,
                    })
                })
                .unwrap_or(false)
        };
        for (at, record) in dividers.iter().enumerate() {
            let id = format!("{message_id}-from-{at}");
            if handed_back(record.chat.as_deref()) {
                continue;
            }
            if let Err(err) = handle.write_tandem(&id, record, now_ms()) {
                tracing::warn!(chat = %chat_id, error = %err, "tandem divider write failed");
            }
        }
        let item = self.post_row(&handle, message_id, Post { text: text.to_owned(), ..Post::default() });
        if zeron_proto::is_client_chat(chat_id) {
            handle.doc.push_queued(&item)?;
            handle.publish_queue();
            return Ok(true);
        }
        self.dispatch_queued(&handle, &item, QueueSend::NextTurn).await?;
        Ok(true)
    }

    async fn deliver_post(
        &self,
        handle: &Arc<ChatDocHandle>,
        row_id: &str,
    ) -> Result<(), EngineError> {
        if handle.queue_paused.load(Ordering::Acquire) {
            return self.wake_paused_owner(handle, row_id).await;
        }
        match self.steer_queued_now(&handle.chat_id, row_id).await {
            Ok(true) => {}
            Ok(false) | Err(_) => self.drain_queue(handle).await,
        }
        Ok(())
    }

    /// A Stop paused the owner's queue for the person's own rows; a wake from
    /// a turn that was not stopped still reaches an idle owner.
    async fn wake_paused_owner(
        &self,
        handle: &Arc<ChatDocHandle>,
        row_id: &str,
    ) -> Result<(), EngineError> {
        let Some(sessions) = self.sessions() else {
            return Ok(());
        };
        let _drain = handle.drain_lock.lock().await;
        if sessions.turn_in_flight(&handle.chat_id) {
            return Ok(());
        }
        let Some(row) = handle.doc.take_queued(row_id)? else {
            return Ok(());
        };
        handle.publish_queue();
        if let Err(err) = self
            .dispatch_queued(handle, &row, QueueSend::NextTurn)
            .await
        {
            handle.doc.insert_queued(0, &row)?;
            handle.publish_queue();
            return Err(err);
        }
        Ok(())
    }

    /// Takes tasks back out of the results still waiting for `owner`.
    pub(super) async fn drop_from_wakes(&self, owner: &str, task_ids: &[String]) -> Result<(), EngineError> {
        let handle = self.open(owner)?;
        let _drain = handle.drain_lock.lock().await;
        let mut changed = false;
        for (index, row) in handle.doc.read_queue()?.into_iter().enumerate().rev() {
            if !row.delegated_tasks.iter().any(|id| task_ids.contains(id)) {
                continue;
            }
            handle.doc.take_queued(&row.id)?;
            changed = true;
            let rest: Vec<String> = row
                .delegated_tasks
                .iter()
                .filter(|id| !task_ids.contains(id))
                .cloned()
                .collect();
            if !rest.is_empty() {
                let text = self.task_wake_text(&rest);
                handle.doc.insert_queued(
                    index,
                    &QueuedMessage {
                        text,
                        delegated_tasks: rest,
                        ..row
                    },
                )?;
            }
        }
        if changed {
            handle.publish_queue();
            self.save_snapshot(&handle);
        }
        Ok(())
    }
}
