use chrono::Utc;
use zeron_proto::threads::ThreadChange;

use crate::Client;
use crate::error::{ClientError, Result};
use crate::session::SendRequest;

impl Client {
    /// `/btw`: a question goes into a new thread, a bare one back to the last thread asked in today.
    pub fn open_thread(&self, from: &str, prompt: Option<String>) -> Result<String> {
        let Some(prompt) = prompt else {
            let now = Utc::now();
            let (state, _) = self.inner.workspace.state();
            let last = state
                .chats
                .iter()
                .filter(|chat| chat.is_fresh_aside(from, now))
                .max_by_key(|chat| chat.last_message_at.unwrap_or(chat.created_at));
            return match last {
                Some(chat) => Ok(chat.id.clone()),
                None => self.new_thread(from),
            };
        };
        let id = self.new_thread(from)?;
        self.open_session(&id)?.send(SendRequest::text(prompt))?;
        Ok(id)
    }

    /// A thread of the person's that reads `from` and goes with it. The row alone says so, so it
    /// opens with its device out of reach too.
    pub fn new_thread(&self, from: &str) -> Result<String> {
        let source = self
            .inner
            .workspace
            .chat(from)
            .ok_or_else(|| ClientError::NotFound(from.to_owned()))?;
        let chat = source.thread_from(crate::new_id(), Utc::now());
        self.inner.registry_write(|doc| doc.upsert_chat(&chat))?;
        Ok(chat.id)
    }

    pub fn change_thread(&self, chat_id: &str, change: ThreadChange) -> Result<()> {
        let changed = self.inner.registry_write(|doc| {
            if !doc.change_thread(chat_id, change)? {
                return Ok(false);
            }
            if change == ThreadChange::Keep
                && doc.sidebar_preferences().is_some()
                && let Some(from) = doc
                    .chat(chat_id)?
                    .and_then(|c| c.relation().map(|r| r.from.to_owned()))
                && let Some(from) = doc.chat(&from)?.filter(|from| from.stands_alone())
            {
                doc.group_opened(&from.id, chat_id, from.title.as_deref().unwrap_or_default())?;
            }
            Ok(true)
        })?;
        if !changed {
            return Err(ClientError::InvalidArgument(
                "That thread changed meanwhile".into(),
            ));
        }
        Ok(())
    }
}
