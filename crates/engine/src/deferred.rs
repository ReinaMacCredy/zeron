use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{Mutex, OnceCell, watch};
use tokio::task::JoinHandle;
use zeron_proto::{EngineInfo, WorkspaceScope};
use zeron_rpc::{RpcError, RpcReply, RpcService, methods};

use crate::rpc::AuthRpc;
use crate::{Auth, Engine, EngineConfig, EngineProfile, EngineRuntime, InstanceLock};

#[derive(Clone, Debug)]
pub enum DeferredState {
    Onboarding,
    Waiting,
    Ready,
    Failed(String),
}

struct DeferredEngineRpc {
    auth: AuthRpc,
    engine_info: EngineInfo,
    state: watch::Receiver<DeferredState>,
    service: Arc<OnceCell<Arc<dyn RpcService>>>,
    /// One connection's view of the service, once it's assembled. `None` on the
    /// shared instance the relay calls, which has no connection to bind.
    connection: Option<OnceCell<Arc<dyn RpcService>>>,
}

#[async_trait]
impl RpcService for DeferredEngineRpc {
    fn connection(&self) -> Option<Arc<dyn RpcService>> {
        Some(Arc::new(DeferredEngineRpc {
            auth: self.auth.clone(),
            engine_info: self.engine_info.clone(),
            state: self.state.clone(),
            service: self.service.clone(),
            connection: Some(OnceCell::new()),
        }))
    }

    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        if method == methods::ENGINE_INFO {
            return RpcReply::value(&self.engine_info);
        }
        if method == methods::ENGINE_READY {
            let mut state = self.state.clone();
            return match wait(&mut state).await {
                Ok(()) => RpcReply::value(&serde_json::json!({ "ready": true })),
                Err(message) => Err(RpcError::Failed(message)),
            };
        }
        if AuthRpc::handles(method) {
            return self.auth.handle(method, params).await;
        }

        let mut state = self.state.clone();
        loop {
            let current = { state.borrow().clone() };
            match current {
                DeferredState::Onboarding if crate::plugins::handles(method) => {
                    return Err(RpcError::Capability(SETUP_INCOMPLETE.into()));
                }
                DeferredState::Onboarding | DeferredState::Waiting => {}
                DeferredState::Ready => {
                    let service = self.service.get().ok_or_else(|| {
                        RpcError::Failed("engine became ready without an RPC service".into())
                    })?;
                    let Some(connection) = &self.connection else {
                        return service.handle(method, params).await;
                    };
                    let service = connection
                        .get_or_init(|| async { service.connection().unwrap_or_else(|| service.clone()) })
                        .await;
                    return service.handle(method, params).await;
                }
                DeferredState::Failed(message) => return Err(RpcError::Failed(message)),
            }
            state.changed().await.map_err(|_| RpcError::Closed)?;
        }
    }
}

pub const SETUP_INCOMPLETE: &str = "setup_incomplete";

pub async fn wait(state: &mut watch::Receiver<DeferredState>) -> Result<(), String> {
    loop {
        let current = { state.borrow().clone() };
        match current {
            DeferredState::Onboarding | DeferredState::Waiting => {}
            DeferredState::Ready => return Ok(()),
            DeferredState::Failed(message) => return Err(message),
        }
        state
            .changed()
            .await
            .map_err(|_| "engine assembly ended without a result".to_string())?;
    }
}

pub struct DeferredEngine {
    pub service: Arc<dyn RpcService>,
    pub engine_info: EngineInfo,
    pub auth: Auth,
    pub workspace_scope: WorkspaceScope,
    pub profile_is_resolved: bool,
    pub runtime: Arc<Mutex<Option<EngineRuntime>>>,
    pub refresh_task: JoinHandle<()>,
    state_tx: Option<watch::Sender<DeferredState>>,
    state: watch::Receiver<DeferredState>,
    assembled: Arc<OnceCell<Arc<dyn RpcService>>>,
    initial_profile: Option<Option<EngineProfile>>,
}

impl DeferredEngine {
    pub async fn prepare(config: &EngineConfig) -> anyhow::Result<Self> {
        let auth = Engine::build_auth(config).await;
        let workspace_scope = Engine::initial_workspace_scope(&auth);
        let initial_profile = Engine::resolve_profile(config, &auth, workspace_scope)?;
        let profile_is_resolved = initial_profile.is_some();
        let engine_info = Engine::engine_info(config, workspace_scope)?;
        let refresh_task = auth.spawn_refresh_loop();
        let (state_tx, state) = watch::channel(if profile_is_resolved {
            DeferredState::Waiting
        } else {
            DeferredState::Onboarding
        });
        let assembled = Arc::new(OnceCell::new());
        let service: Arc<dyn RpcService> = Arc::new(DeferredEngineRpc {
            auth: AuthRpc::new(auth.clone()),
            engine_info: engine_info.clone(),
            state: state.clone(),
            service: assembled.clone(),
            connection: None,
        });
        Ok(Self {
            service,
            engine_info,
            auth,
            workspace_scope,
            profile_is_resolved,
            runtime: Arc::new(Mutex::new(None)),
            refresh_task,
            state_tx: Some(state_tx),
            state,
            assembled,
            initial_profile: Some(initial_profile),
        })
    }

    pub fn state(&self) -> watch::Receiver<DeferredState> {
        self.state.clone()
    }

    pub fn spawn_boot(
        &mut self,
        config: EngineConfig,
        lock: InstanceLock,
        served_ipc_port: Option<u16>,
        on_ready: impl FnOnce(&EngineRuntime) + Send + 'static,
    ) -> JoinHandle<()> {
        let state_tx = self.state_tx.take().expect("spawn_boot called twice");
        let initial_profile = self
            .initial_profile
            .take()
            .expect("spawn_boot called twice");
        let auth = self.auth.clone();
        let workspace_scope = self.workspace_scope;
        let runtime_slot = self.runtime.clone();
        let assembled = self.assembled.clone();
        let ipc_token_file = zeron_rpc::ipc_auth::agent_token_path(&config.data_dir);
        tokio::spawn(async move {
            let profile = match initial_profile {
                Some(profile) => profile,
                None => {
                    let mut auth_state = auth.watch_state();
                    while !auth_state.borrow().is_signed_in() {
                        if auth_state.changed().await.is_err() {
                            state_tx.send_replace(DeferredState::Failed(
                                "authentication state closed before workspace onboarding".into(),
                            ));
                            return;
                        }
                    }
                    match Engine::resolve_profile(&config, &auth, workspace_scope) {
                        Ok(Some(profile)) => {
                            state_tx.send_replace(DeferredState::Waiting);
                            profile
                        }
                        Ok(None) => {
                            state_tx.send_replace(DeferredState::Failed(
                                "workspace onboarding completed without an organization".into(),
                            ));
                            return;
                        }
                        Err(err) => {
                            state_tx.send_replace(DeferredState::Failed(err.to_string()));
                            return;
                        }
                    }
                }
            };

            match Engine::assemble_runtime_with_lock(&config, auth, profile, lock, served_ipc_port)
                .await
            {
                Ok(runtime) => {
                    let service: Arc<dyn RpcService> = runtime.core().rpc_service();
                    if served_ipc_port.is_some() {
                        runtime.core().sessions.set_ipc_token_file(ipc_token_file);
                    }
                    if let Err(err) = runtime.core().sessions.serve_mcp_endpoint(service.clone()).await {
                        tracing::warn!(error = %err, "agent MCP endpoint not served; agents get `zeron mcp`");
                    }
                    on_ready(&runtime);
                    *runtime_slot.lock().await = Some(runtime);
                    if assembled.set(service).is_err() {
                        state_tx.send_replace(DeferredState::Failed(
                            "engine RPC service was assembled more than once".into(),
                        ));
                        return;
                    }
                    state_tx.send_replace(DeferredState::Ready);
                }
                Err(err) => {
                    tracing::error!(error = %err, "engine assembly failed");
                    state_tx.send_replace(DeferredState::Failed(format!("{err:#}")));
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn engine(state: watch::Receiver<DeferredState>) -> (tempfile::TempDir, DeferredEngineRpc) {
        let dir = tempfile::tempdir().unwrap();
        let auth = crate::Auth::new(crate::AuthConfig::new("https://edge.invalid", dir.path()));
        let rpc = DeferredEngineRpc {
            auth: AuthRpc::new(auth),
            engine_info: EngineInfo {
                device_id: "device-1".into(),
                workspace_scope: WorkspaceScope::Local,
                cursor_sdk_version: None,
                capabilities: Vec::new(),
                build: None,
            },
            state,
            service: Arc::new(OnceCell::new()),
            connection: None,
        };
        (dir, rpc)
    }

    /// `BindRun` only means something on a connection's own view of the
    /// engine, so each layer in front of it must hand that view through.
    #[tokio::test]
    async fn a_connection_reaches_the_assembled_engines_own_view() {
        struct Engine;
        struct View;
        #[async_trait]
        impl RpcService for View {
            async fn handle(&self, _: &str, _: serde_json::Value) -> Result<RpcReply, RpcError> {
                RpcReply::value(&"view")
            }
        }
        #[async_trait]
        impl RpcService for Engine {
            fn connection(&self) -> Option<Arc<dyn RpcService>> {
                Some(Arc::new(View))
            }
            async fn handle(&self, _: &str, _: serde_json::Value) -> Result<RpcReply, RpcError> {
                RpcReply::value(&"shared")
            }
        }
        let (_tx, state) = watch::channel(DeferredState::Ready);
        let (_dir, rpc) = engine(state);
        rpc.service.set(Arc::new(Engine)).ok().unwrap();
        let answer = |reply: RpcReply| match reply {
            RpcReply::Value(value) => value,
            RpcReply::Stream(_) => panic!("a stream"),
        };
        let shared = rpc.handle(methods::MUTATE, serde_json::json!({})).await.ok().unwrap();
        assert_eq!(answer(shared), "shared");
        let view = rpc.connection().unwrap();
        let viewed = view.handle(methods::MUTATE, serde_json::json!({})).await.ok().unwrap();
        assert_eq!(answer(viewed), "view");
    }

    /// The staging pass: signed in with no organization chosen, plugin and
    /// template calls answer at once with `setup_incomplete` instead of
    /// hanging until setup finishes; every other call waits as it always did.
    #[tokio::test]
    async fn calls_answer_setup_incomplete_while_the_account_is_being_set_up() {
        let (state_tx, state) = watch::channel(DeferredState::Onboarding);
        let (_dir, rpc) = engine(state);
        for method in [
            methods::LIST_PLUGINS,
            methods::WATCH_PLUGINS,
            methods::INSTALL_PLUGIN,
            methods::LIST_TEMPLATES,
            methods::USE_TEMPLATE,
            methods::DESCRIBE_APP,
            methods::CHECK_PLUGIN_UPDATES,
        ] {
            let answered = tokio::time::timeout(
                Duration::from_secs(1),
                rpc.handle(method, serde_json::json!({})),
            )
            .await
            .unwrap_or_else(|_| panic!("{method} hung during setup"));
            assert!(
                matches!(&answered, Err(RpcError::Capability(code)) if code == SETUP_INCOMPLETE),
                "{method}: {:?}",
                answered.err()
            );
        }
        // Identity still answers; everything else waits, unanswered, as before.
        assert!(
            rpc.handle(methods::ENGINE_INFO, serde_json::json!({}))
                .await
                .is_ok()
        );
        for method in [
            methods::WATCH_CHATS,
            methods::LIST_HARNESSES,
            methods::MUTATE,
            methods::QUEUE_MESSAGE,
        ] {
            let waiting = tokio::time::timeout(
                Duration::from_millis(100),
                rpc.handle(method, serde_json::json!({})),
            )
            .await;
            assert!(waiting.is_err(), "{method} waits for the workspace");
        }

        state_tx.send_replace(DeferredState::Waiting);
        let waiting = tokio::time::timeout(
            Duration::from_millis(100),
            rpc.handle(methods::LIST_PLUGINS, serde_json::json!({})),
        )
        .await;
        assert!(waiting.is_err(), "assembling: waits rather than refusing");
        state_tx.send_replace(DeferredState::Failed("boom".into()));
        let failed = rpc
            .handle(methods::LIST_PLUGINS, serde_json::json!({}))
            .await;
        assert!(matches!(failed, Err(RpcError::Failed(m)) if m == "boom"));
    }
}
