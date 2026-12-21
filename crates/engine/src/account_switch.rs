use super::*;

/// A turn its login's limit cut off, to run again on another one.
pub(super) struct AccountMove {
    from: String,
    to: String,
    resets_at: Option<i64>,
}

impl AccountMove {
    pub(super) fn write_note(&self, engine: &SessionsEngine, chat_id: &str) {
        let until = self.resets_at.map_or_else(
            || " named no reset time".to_string(),
            |at| format!(" resets at {}", crate::routing::quota::clock(at)),
        );
        engine.write_system_note(
            chat_id,
            &format!(
                "Moved to Codex account {}: {} hit its usage limit",
                self.to, self.from
            ),
            Some(&format!(
                "{}'s limit{until}. Zeron made a signed-in account that still has quota the one in use and carried on. Settings > Providers > Codex turns this off.",
                self.from
            )),
        );
    }
}

impl Inner {
    pub(super) fn route_quota(&self, harness: HarnessId, now: i64) -> crate::routing::QuotaState {
        self.quota
            .route_state(harness, self.registry.account_switch(harness), now)
    }

    /// The login `run_id` started on, where a harness keeps several.
    pub(super) fn run_account(
        &self,
        chat_id: &str,
        run_id: &str,
        harness: HarnessId,
    ) -> Option<String> {
        lock(&self.runs)
            .get(chat_id)
            .filter(|h| h.run_id == run_id && harness == HarnessId::Codex)
            .and_then(|h| h.credential.clone())
    }

    /// Makes another login with quota the one in use after `ran_on` hit its limit, each at most once a turn.
    pub(super) fn move_account<'a>(
        &'a self,
        chat_id: &'a str,
        harness: HarnessId,
        ran_on: String,
        resets_at: Option<i64>,
    ) -> futures::future::BoxFuture<'a, Option<AccountMove>> {
        Box::pin(self.pick_account(chat_id, harness, ran_on, resets_at))
    }

    async fn pick_account(
        &self,
        chat_id: &str,
        harness: HarnessId,
        ran_on: String,
        resets_at: Option<i64>,
    ) -> Option<AccountMove> {
        if !self.registry.account_switch(harness) {
            return None;
        }
        let accounts = self.quota.accounts()?.clone();
        if accounts.others(harness).is_empty() {
            return None;
        }
        // Chats limited together must land on one account, not each on its own.
        let _one_at_a_time = self.account_moves.lock().await;
        accounts.refresh_quota().await;
        let mut tried = lock(&self.accounts_tried)
            .get(chat_id)
            .cloned()
            .unwrap_or_default();
        tried.insert(ran_on.clone());
        let now = now_ms();
        let moved_already = accounts
            .live_codex()
            .filter(|id| !tried.contains(id) && !self.quota.state(harness, now).exhausted);
        let to = match moved_already {
            Some(id) => Some(id),
            None => loop {
                let Some(id) = self.quota.next_account(harness, &tried, now) else {
                    break None;
                };
                self.voice.retire();
                let switched = accounts.activate(harness, &id).await;
                if switched.is_ok() && accounts.live_codex().as_ref() == Some(&id) {
                    tracing::info!(chat = %chat_id, from = %ran_on, to = %id, "account limit: moved to another login");
                    break Some(id);
                }
                tracing::warn!(chat = %chat_id, to = %id, error = ?switched.err(), "account limit: couldn't move to a login");
                tried.insert(id);
            },
        };
        let mut all = lock(&self.accounts_tried);
        match to {
            Some(to) => {
                all.insert(chat_id.to_owned(), tried);
                Some(AccountMove {
                    from: accounts.account_name(harness, &ran_on),
                    to: accounts.account_name(harness, &to),
                    resets_at,
                })
            }
            None => {
                all.remove(chat_id);
                None
            }
        }
    }
}

impl SessionsEngine {
    pub(crate) fn route_quota(&self, harness: HarnessId, now: i64) -> crate::routing::QuotaState {
        self.inner.route_quota(harness, now)
    }

    /// Runs the cut-off turn again under its own message: the text as sent, or a nudge once it was partly answered.
    pub(super) async fn carry_on(
        &self,
        chat_id: &str,
        harness: HarnessId,
        user_id: &str,
        stops_seen: u64,
    ) {
        let carried = match self.cut_off_turn(chat_id, user_id) {
            Ok((request, revival)) => {
                lock(&self.inner.revivals).insert(chat_id.to_owned(), revival);
                self.dispatch_with(
                    chat_id,
                    harness,
                    request,
                    Some(user_id.to_owned()),
                    false,
                    0,
                    Some(stops_seen),
                )
                .await
                .map(drop)
            }
            Err(error) => Err(error),
        };
        if let Err(error) = carried {
            self.inner.drop_revival(chat_id, user_id);
            tracing::warn!(chat = %chat_id, %error, "account limit: the turn didn't start again");
            if !self.has_run(chat_id) {
                self.inner
                    .set_status(chat_id, SessionStatus::Errored, false);
            }
        }
    }

    fn cut_off_turn(
        &self,
        chat_id: &str,
        user_id: &str,
    ) -> Result<(RunRequest, Revival), EngineError> {
        let entries = self.doc_handle(chat_id)?.doc().read_entries()?;
        let (text, from) = entries
            .iter()
            .find(|entry| entry.id == user_id)
            .and_then(|entry| {
                let text = entry.parts.iter().find_map(|part| match part {
                    MessagePart::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })?;
                Some((text, entry.from_chat_id.clone()))
            })
            .ok_or_else(|| EngineError::Other("the message is gone".into()))?;
        let mut request = self
            .last_request(chat_id)
            .ok_or_else(|| EngineError::Other("no run config".into()))?;
        let answered = answered_in(&entries, user_id);
        // The entry keeps another chat's words raw; what was sent named the sender.
        if !request.prompt.ends_with(&text) {
            request.attachments = Vec::new();
            request.prompt = match (from, self.inner.doc_host()) {
                (Some(from), Some(host)) if !user_id.starts_with(crate::delegation::WAKE_ROW) => {
                    host.from_chat_prompt(chat_id, &from, text)
                }
                _ => text,
            };
        }
        if answered {
            request.attachments = Vec::new();
        }
        request.resume = None;
        let revival = Revival {
            message_id: user_id.to_owned(),
            continuation: answered.then(|| revival_prompt(&request.prompt, CUT_BY_LIMIT)),
        };
        Ok((request, revival))
    }
}
