//! Pictures sent here from the owner's phone: their slices come over the relay, or over the direct
//! connection the two devices hold when they can reach each other, and either way end up here.

use std::sync::Arc;

use zeron_rpc::{RpcError, RpcReply, RpcService, methods};

use crate::doc_host::DocHost;
use crate::uploads::{UploadCommit, Uploads};

#[derive(Clone)]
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

#[async_trait::async_trait]
impl zeron_preview::mux::Connector for UploadReceiver {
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
            "files are only taken from the owner's devices"
        );
        let (ours, theirs) = tokio::io::duplex(256 * 1024);
        tokio::spawn(zeron_rpc::serve_stream(Arc::new(self.clone()), ours));
        Ok(Box::new(theirs))
    }
}
