//! What the chat's agent does in the browser or in the Mac's apps, as its host tells it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use zeron_proto::control::{ControlPicture, ControlSession, ControlState};

use super::{SessionCore, SessionHandle};
use crate::error::Result;
use crate::lock;

/// Sessions by the message whose turn it was.
pub type ControlSessions = HashMap<String, Arc<ControlSession>>;

#[derive(Default)]
pub(super) struct ControlLog {
    sessions: Arc<ControlSessions>,
    asked: HashSet<String>,
    wanted: Vec<String>,
    /// The host has the watch and answered it, so it can be asked about older turns.
    answers: bool,
}

impl ControlLog {
    pub(super) fn sessions(&self) -> Arc<ControlSessions> {
        self.sessions.clone()
    }

    /// When the step whose picture stands ended: a long scroll is one step with a new picture at each end.
    fn pictured_ms(&self, turn: &str, seq: u32) -> Option<i64> {
        let steps = &self.sessions.get(turn)?.steps;
        let step = steps.iter().find(|step| step.seq == seq && step.picture)?;
        step.ended_ms
    }

    /// Nobody watched for a while: a turn without a record may only have been before its first step.
    fn ask_again(&mut self) {
        for turn in &self.asked {
            if !self.sessions.contains_key(turn) && !self.wanted.contains(turn) {
                self.wanted.push(turn.clone());
            }
        }
    }

    fn put(&mut self, session: ControlSession) {
        Arc::make_mut(&mut self.sessions).insert(session.turn.clone(), Arc::new(session));
    }

    /// A slow phone can miss a turn's last state, so what it saw of that turn is asked for again.
    fn close_others(&mut self, live: Option<&str>) {
        let left: Vec<Arc<ControlSession>> = self
            .sessions
            .values()
            .filter(|session| !session.state.over() && live != Some(session.turn.as_str()))
            .cloned()
            .collect();
        for session in left {
            self.wanted.push(session.turn.clone());
            self.put(ended(ControlSession::clone(&session)));
        }
    }
}

fn ended(mut session: ControlSession) -> ControlSession {
    if !session.state.over() {
        session.state = ControlState::Done;
        session.asks = None;
    }
    session
}

fn picture_key(chat: &str, turn: &str, seq: u32, ended: i64) -> String {
    format!("control:{chat}/{turn}/{seq}/{ended}")
}

impl SessionCore {
    pub(crate) fn set_control(self: &Arc<Self>, session: Option<ControlSession>) {
        {
            let mut st = lock(&self.state);
            let log = &mut st.control;
            log.answers = true;
            log.close_others(session.as_ref().map(|session| session.turn.as_str()));
            if let Some(session) = session {
                log.put(session);
            }
        }
        self.schedule_refresh();
        self.ask_wanted_controls();
    }

    fn want_control(self: &Arc<Self>, turn: &str) {
        {
            let mut st = lock(&self.state);
            let log = &mut st.control;
            if log.sessions.contains_key(turn) || !log.asked.insert(turn.to_owned()) {
                return;
            }
            log.wanted.push(turn.to_owned());
        }
        self.ask_wanted_controls();
    }

    fn ask_wanted_controls(self: &Arc<Self>) {
        let mut turns = {
            let mut st = lock(&self.state);
            if !st.control.answers {
                return;
            }
            std::mem::take(&mut st.control.wanted)
        };
        if turns.is_empty() {
            return;
        }
        let weak = Arc::downgrade(self);
        crate::runtime::shared().spawn(async move {
            // Popped from the end: the newest turn first.
            while let Some(turn) = turns.pop() {
                let Some(core) = weak.upgrade() else { return };
                match core.recorded_control(&turn).await {
                    Ok(Some(session)) => {
                        let mut st = lock(&core.state);
                        let live = st
                            .control
                            .sessions
                            .get(&turn)
                            .is_some_and(|now| !now.state.over());
                        if !live {
                            st.control.put(ended(session));
                        }
                        drop(st);
                        core.schedule_refresh();
                    }
                    Ok(None) => {}
                    Err(_) => {
                        turns.push(turn);
                        let mut st = lock(&core.state);
                        st.control.answers = false;
                        turns.append(&mut st.control.wanted);
                        st.control.wanted = turns;
                        return;
                    }
                }
            }
        });
    }

    async fn recorded_control(&self, turn: &str) -> Result<Option<ControlSession>> {
        let reply = self
            .ask_host(
                zeron_rpc::methods::GET_CONTROL_SESSION,
                serde_json::json!({ "chatId": self.chat_id, "turn": turn }),
            )
            .await?;
        Ok(serde_json::from_value(reply["session"].clone())
            .ok()
            .flatten())
    }

    async fn ask_host(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value> {
        let client = self.client()?;
        let device_id = client
            .workspace
            .chat(&self.chat_id)
            .map(|chat| chat.device_id)
            .unwrap_or_default();
        client.host_rpc(&device_id, method, params).await
    }

    pub(super) fn follow_control(self: &Arc<Self>, on: bool) {
        let mut slot = lock(&self.control_watch);
        if let Some(cancel) = slot.take() {
            cancel.cancel();
        }
        lock(&self.state).control.answers = false;
        if !on {
            return;
        }
        lock(&self.state).control.ask_again();
        let Ok(client) = self.client() else { return };
        let cancel = self.tasks.child_token();
        *slot = Some(cancel.clone());
        drop(slot);
        if let Some(demo) = client.demo() {
            demo.watch_control(self);
            return;
        }
        let (Some(live), Some(chat)) = (client.live(), client.workspace.chat(&self.chat_id)) else {
            return;
        };
        let weak = Arc::downgrade(self);
        live.relay.follow(
            &client,
            chat.device_id.clone(),
            zeron_rpc::methods::WATCH_CONTROL,
            serde_json::json!({ "chatId": self.chat_id }),
            cancel,
            move |mut item| {
                let Some(core) = weak.upgrade() else {
                    return false;
                };
                core.set_control(
                    serde_json::from_value(item["session"].take())
                        .ok()
                        .flatten(),
                );
                true
            },
            |err| matches!(err, zeron_rpc::RpcError::UnknownMethod(_)),
        );
    }
}

impl SessionHandle {
    /// Asks the host once what it recorded of an older turn; it reaches the snapshot's `controls`.
    pub fn want_control(&self, turn: &str) {
        self.core.want_control(turn);
    }

    /// Ends the agent's use of the browser and the apps for this turn; the turn itself goes on.
    pub async fn stop_control(&self) -> Result<()> {
        self.core
            .ask_host(
                zeron_rpc::methods::STOP_CONTROL,
                serde_json::json!({ "chatId": self.core.chat_id }),
            )
            .await?;
        Ok(())
    }

    /// A step's picture. One that was fetched is kept until the step goes on and ends again.
    pub async fn control_picture(&self, turn: &str, seq: u32) -> Result<Option<Arc<Vec<u8>>>> {
        let client = self.core.client()?;
        let device_id = self.composer().host.device_id.clone();
        let ended = lock(&self.core.state).control.pictured_ms(turn, seq);
        let key = ended.map(|ended| picture_key(&self.core.chat_id, turn, seq, ended));
        if let Some(key) = &key
            && let Some(kept) = client.attachment_cache.get(&device_id, key)
        {
            return Ok(Some(kept));
        }
        let reply = self
            .core
            .ask_host(
                zeron_rpc::methods::GET_CONTROL_PICTURE,
                serde_json::json!({ "chatId": self.core.chat_id, "turn": turn, "seq": seq }),
            )
            .await?;
        let picture: Option<ControlPicture> = serde_json::from_value(reply["picture"].clone())
            .ok()
            .flatten();
        let Some(bytes) = picture.and_then(|picture| crate::live::b64::decode(&picture.data))
        else {
            return Ok(None);
        };
        let bytes = Arc::new(bytes);
        if let Some(key) = &key {
            client.attachment_cache.put(&device_id, key, bytes.clone());
        }
        Ok(Some(bytes))
    }
}
