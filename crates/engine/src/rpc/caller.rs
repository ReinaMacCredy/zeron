use std::sync::{Arc, Mutex, PoisonError};

use super::*;

const UNBOUND_CALLER: &str = "fromChatId needs a connection bound to that chat's run (BindRun): only the chat's own zeron mcp speaks for it";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindRunParams {
    chat_id: String,
    run_secret: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindClientParams {
    name: String,
    cwd: String,
}

/// What a connection proved: a chat's live run, or the chat of a client outside Zeron, which has none.
#[derive(Clone)]
enum Bound {
    Run { chat: String, secret: String },
    Client { chat: String },
}

impl Bound {
    fn chat(&self) -> &str {
        match self {
            Bound::Run { chat, .. } | Bound::Client { chat } => chat,
        }
    }
}

/// One connection to the engine: after `BindRun` or `BindClient` it speaks for that chat and no other.
struct ConnectionRpc {
    rpc: EngineRpc,
    bound: Mutex<Option<Bound>>,
}

impl ConnectionRpc {
    fn bound(&self) -> Option<Bound> {
        self.bound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn check(&self, params: &serde_json::Value) -> Result<(), RpcError> {
        let named = |key: &str| params.get(key).and_then(serde_json::Value::as_str);
        let (from, owner) = (named("fromChatId"), named("ownerChatId"));
        if from.is_none() && owner.is_none() {
            return Ok(());
        }
        let Some(bound) = self.bound() else {
            return match from {
                Some(_) => Err(RpcError::Failed(UNBOUND_CALLER.into())),
                None => Ok(()),
            };
        };
        let chat = bound.chat();
        if [from, owner].into_iter().flatten().any(|id| id != chat) {
            return Err(RpcError::Failed(format!(
                "this connection speaks for thread {chat} only"
            )));
        }
        if let Bound::Run { chat, secret } = &bound
            && self.rpc.sessions.computer_run(chat, secret).is_none()
        {
            return Err(RpcError::Failed(format!(
                "thread {chat}'s run has ended, so its tools no longer act for it"
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl RpcService for ConnectionRpc {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        if method == methods::BIND_RUN {
            let p: BindRunParams = parse_params(params)?;
            if self
                .rpc
                .sessions
                .computer_run(&p.chat_id, &p.run_secret)
                .is_none()
            {
                return Err(RpcError::Failed(format!(
                    "no live run of thread {} holds that secret",
                    p.chat_id
                )));
            }
            let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
            if bound.as_ref().is_some_and(|bound| {
                matches!(bound, Bound::Client { .. }) || bound.chat() != p.chat_id
            }) {
                return Err(RpcError::Failed(
                    "this connection is already bound to another thread".into(),
                ));
            }
            *bound = Some(Bound::Run {
                chat: p.chat_id,
                secret: p.run_secret,
            });
            return RpcReply::value(&serde_json::json!({}));
        }
        if method == methods::BIND_CLIENT {
            // The transport passes this only on a connection that dialed with the full token as a client.
            if !matches!(zeron_rpc::caller(), zeron_rpc::Caller::Agent { .. }) {
                return Err(RpcError::Failed(
                    "BindClient is for a connection dialed as a client (x-zeron-client)".into(),
                ));
            }
            let p: BindClientParams = parse_params(params)?;
            let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
            if bound.is_some() {
                return Err(RpcError::Failed(
                    "this connection is already bound to a thread".into(),
                ));
            }
            let chat = self.rpc.client_chat(&p.name, &p.cwd)?;
            *bound = Some(Bound::Client { chat: chat.clone() });
            return RpcReply::value(&serde_json::json!({ "chatId": chat }));
        }
        self.check(&params)?;
        if matches!(zeron_rpc::caller(), zeron_rpc::Caller::Agent { .. }) {
            // Only a binding proves a chat; the handshake's header is a claim anyone holding the token can write.
            let caller = zeron_rpc::Caller::Agent {
                chat: self.bound().map(|bound| bound.chat().to_owned()),
            };
            return zeron_rpc::with_caller(caller, self.rpc.handle(method, params)).await;
        }
        self.rpc.handle(method, params).await
    }
}

pub(super) fn connection(rpc: &EngineRpc) -> Arc<dyn RpcService> {
    Arc::new(ConnectionRpc {
        rpc: rpc.clone(),
        bound: Mutex::default(),
    })
}

impl EngineRpc {
    /// A mission belongs to its lead: another thread may not take it over, drop it, finish it or delete it.
    pub(super) fn refuse_stranger(
        &self,
        task_id: &str,
        from: Option<&str>,
    ) -> Result<(), RpcError> {
        let (Some(from), Some(task)) = (from, self.workspace.task(task_id)) else {
            return Ok(());
        };
        match task.chat_id.as_deref() {
            Some(lead) if self.leads_plan(&task) && lead != from => {
                Err(RpcError::Failed(
                    "Only this mission's lead thread or the person changes it, reassigns it or deletes it".into(),
                ))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn refuse_step_as_lead(&self, task_id: &str, chat_id: &str) -> Result<(), RpcError> {
        let lead = self.workspace.task(task_id).and_then(|task| task.chat_id);
        if lead.is_some_and(|lead| {
            self.workspace
                .steps_of(&lead)
                .iter()
                .any(|step| step.chat_id.as_deref() == Some(chat_id))
        }) {
            return Err(RpcError::Failed(
                "A step thread of this mission cannot take the mission over".into(),
            ));
        }
        Ok(())
    }
}
