//! Files between the owner's devices: their pieces come over the relay, or over the direct connection the two
//! devices hold when they can reach each other, and either way the same service answers.

use std::sync::{Arc, Weak};

use zeron_rpc::{Caller, RpcError, RpcReply, RpcService, methods};

use crate::doc_host::DocHost;
use crate::uploads::{UploadCommit, Uploads};

pub struct UploadReceiver {
    pub uploads: Uploads,
    pub doc_host: DocHost,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadChunkParams {
    upload_id: String,
    data: String,
    #[serde(default)]
    seq: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadCommitParams {
    upload_id: String,
    file_name: String,
    #[serde(default)]
    chunks: Option<u64>,
    #[serde(default)]
    bytes: Option<u64>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, crate::EngineError> + Send + 'static,
) -> Result<T, RpcError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| RpcError::Failed(e.to_string()))?
        .map_err(|e| RpcError::Failed(e.to_string()))
}

#[async_trait::async_trait]
impl RpcService for UploadReceiver {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let uploads = self.uploads.clone();
        match method {
            methods::UPLOAD_CHUNK => {
                let p: UploadChunkParams = zeron_rpc::parse_params(params)?;
                blocking(move || uploads.append(&p.upload_id, &p.data, p.seq)).await?;
                RpcReply::value(&serde_json::json!({ "ok": true }))
            }
            methods::UPLOAD_COMMIT => {
                let p: UploadCommitParams = zeron_rpc::parse_params(params)?;
                let committed = blocking(move || match (p.chunks, p.bytes) {
                    (Some(chunks), Some(bytes)) => {
                        uploads.commit_whole(&p.upload_id, &p.file_name, chunks, bytes)
                    }
                    _ => uploads
                        .commit(&p.upload_id, &p.file_name)
                        .map(UploadCommit::Whole),
                })
                .await?;
                match committed {
                    UploadCommit::Whole(path) => {
                        self.doc_host.kick_drains();
                        RpcReply::value(&serde_json::json!({ "path": path }))
                    }
                    UploadCommit::Missing(missing) => {
                        RpcReply::value(&serde_json::json!({ "missing": missing }))
                    }
                }
            }
            other => Err(RpcError::UnknownMethod(other.to_owned())),
        }
    }
}

/// What the direct connection carries: bytes of files, and nothing that depends on which of the owner's devices
/// asks, since only the relay proves that.
const CARRIED: &[&str] = &[
    methods::UPLOAD_CHUNK,
    methods::UPLOAD_COMMIT,
    methods::READ_ATTACHMENT_CHUNK,
    methods::READ_WORKSPACE_IMAGE,
    methods::READ_WORKSPACE_FILE,
];

/// The relay's own service, held weakly: the engine holds the connections this answers on.
#[derive(Clone)]
pub struct DirectFiles(pub Weak<dyn RpcService>);

#[async_trait::async_trait]
impl RpcService for DirectFiles {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        zeron_rpc::refuse_peer(method, &params)?;
        // The other side takes an unknown method to the relay.
        let service = CARRIED
            .contains(&method)
            .then(|| self.0.upgrade())
            .flatten()
            .ok_or_else(|| RpcError::UnknownMethod(method.to_owned()))?;
        zeron_rpc::with_caller(
            Caller::Peer { device: None },
            service.handle(method, params),
        )
        .await
    }
}

#[async_trait::async_trait]
impl zeron_preview::mux::Connector for DirectFiles {
    async fn connect(&self, service: &str) -> anyhow::Result<zeron_preview::mux::BoxIo> {
        self.connect_from(None, service).await
    }

    async fn connect_from(
        &self,
        peer: Option<&str>,
        _service: &str,
    ) -> anyhow::Result<zeron_preview::mux::BoxIo> {
        anyhow::ensure!(
            crate::terminals::link::peer_allowed(peer),
            "files only go between the owner's devices"
        );
        let (ours, theirs) = tokio::io::duplex(256 * 1024);
        tokio::spawn(zeron_rpc::serve_stream(Arc::new(self.clone()), ours));
        Ok(Box::new(theirs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::{Value, json};
    use zeron_preview::mux::Connector;

    /// Answers everything, with who it was asked by.
    struct Engine;

    #[async_trait::async_trait]
    impl RpcService for Engine {
        async fn handle(&self, _: &str, _: Value) -> Result<RpcReply, RpcError> {
            Ok(RpcReply::Value(json!(format!("{:?}", zeron_rpc::caller()))))
        }
    }

    #[tokio::test]
    async fn the_direct_connection_is_the_relays_boundary_and_narrower() {
        let engine: Arc<dyn RpcService> = Arc::new(Engine);
        let direct = DirectFiles(Arc::downgrade(&engine));
        let stream = zeron_rpc::DIRECT_UPLOADS;
        assert!(
            direct.connect(stream).await.is_err(),
            "nobody in particular"
        );
        let cloud = format!("{}x", zeron_proto::CLOUD_DEVICE_PREFIX);
        assert!(direct.connect_from(Some(&cloud), stream).await.is_err());

        let phone =
            zeron_rpc::stream_client(direct.connect_from(Some("phone"), stream).await.unwrap());
        for method in CARRIED {
            assert!(!zeron_rpc::peer_refused(method, &json!({})), "{method}");
            assert_eq!(
                phone.call(method, json!({})).await.unwrap(),
                json!("Peer { device: None }"),
                "{method} never runs as this device's own window"
            );
        }
        // What the relay refuses, with its words; what needs to know the device; what the relay alone carries.
        for (method, params) in [
            (methods::RESOLVE_MCP_REQUEST, json!({})),
            (methods::DELETE_ACCOUNT, json!({})),
            (methods::INSTALL_PLUGIN, json!({ "path": "/x" })),
        ] {
            let refused = zeron_rpc::refuse_peer(method, &params)
                .unwrap_err()
                .to_string();
            assert_eq!(
                phone.call(method, params).await.unwrap_err().to_string(),
                refused
            );
        }
        for method in [
            methods::ADD_AGENT_API_KEY,
            methods::DECIDE_PLUGIN,
            methods::MUTATE,
            methods::OPEN_TERMINAL,
        ] {
            assert!(
                matches!(
                    phone.call(method, json!({})).await,
                    Err(RpcError::UnknownMethod(_))
                ),
                "{method}"
            );
        }

        drop(engine);
        assert!(
            matches!(
                phone.call(methods::READ_ATTACHMENT_CHUNK, json!({})).await,
                Err(RpcError::UnknownMethod(_))
            ),
            "signed out: nothing is answered"
        );
    }
}
