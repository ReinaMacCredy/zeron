//! Who is asking: the authority a request arrived with.
//!
//! The engine serves three kinds of caller over the same [`crate::RpcService`]:
//!
//! - [`Caller::Local`]: this device's app or CLI, holding the full IPC token
//!   (`{data_dir}/ipc-token`), or an in-process client. The default when
//!   nothing set one.
//! - [`Caller::Agent`]: a `zeron mcp` server the engine injected into an
//!   agent's run, holding the agent-scoped token
//!   (`{data_dir}/ipc-token-agent`). It reaches only what the MCP tools need
//!   ([`crate::agent_allowed`], [`crate::fork_agent_allowed`]); nothing that
//!   grants power.
//! - [`Caller::Peer`]: another device, through the device-room relay
//!   ([`crate::peer_refused`] keeps decisions and credentials local).
//!
//! The gates that matter are enforced by method at the transport guards
//! themselves (the WS server's agent guard, the relay's guard), so they
//! never depend on this value surviving a hop. This task-local exists for
//! finer checks and for the record: read it at dispatch entry, before any
//! `tokio::spawn` (a spawned task starts with no caller, i.e. `Local`).

use std::future::Future;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    Local,
    /// Local IPC with the agent-scoped token. Reaching the engine's dispatch,
    /// `chat` is the chat the connection proved with `BindRun`; at the guard
    /// it's the `x-zeron-chat` claim, for the record only.
    Agent { chat: Option<String> },
    Peer { device: Option<String> },
}

impl Caller {
    pub fn is_local(&self) -> bool {
        matches!(self, Caller::Local)
    }

    pub fn record(&self) -> Option<serde_json::Value> {
        match self {
            Caller::Local => None,
            Caller::Agent { chat } => Some(serde_json::json!({ "agent": true, "chat": chat })),
            Caller::Peer { device } => Some(serde_json::json!({ "peer": true, "device": device })),
        }
    }
}

tokio::task_local! {
    static CALLER: Caller;
}

pub fn caller() -> Caller {
    CALLER.try_with(Clone::clone).unwrap_or(Caller::Local)
}

pub async fn with_caller<F: Future>(caller: Caller, f: F) -> F::Output {
    CALLER.scope(caller, f).await
}

tokio::task_local! {
    static REQUEST: u64;
}

/// The id of the request being handled, for a transport guard that has to follow its stream.
pub(crate) fn request() -> Option<u64> {
    REQUEST.try_with(|id| *id).ok()
}

pub(crate) async fn with_request<F: Future>(id: u64, f: F) -> F::Output {
    REQUEST.scope(id, f).await
}
