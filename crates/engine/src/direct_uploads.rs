//! Files between the owner's devices: their pieces come over the relay, or over the direct connection the two
//! devices hold when they can reach each other, and either way the same service answers.

use std::sync::{Arc, Weak};

use base64::Engine as _;
use futures::StreamExt;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use zeron_rpc::{Caller, RpcError, RpcReply, RpcService, methods};

use crate::auth::AuthState;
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
    // Whoever knows the id of a move that is under way was given it for this.
    methods::READ_MOVE_BUNDLE,
];

#[derive(Clone)]
pub struct DirectFiles {
    /// The relay's own, held weakly: the engine holds the connections this answers on.
    pub service: Weak<dyn RpcService>,
    /// The relay ends with the sign-out, and so does this.
    pub account: watch::Receiver<AuthState>,
}

#[async_trait::async_trait]
impl RpcService for DirectFiles {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        zeron_rpc::refuse_peer(method, &params)?;
        // The other side takes an unknown method to the relay.
        let answers = CARRIED.contains(&method) && self.account.borrow().is_signed_in();
        let service = answers
            .then(|| self.service.upgrade())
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
        let (files, mut account) = (Arc::new(self.clone()), self.account.clone());
        tokio::spawn(async move {
            tokio::select! {
                _ = zeron_rpc::serve_stream(files, ours) => {}
                _ = account.wait_for(|account| !account.is_signed_in()) => {}
            }
        });
        Ok(Box::new(theirs))
    }
}

/// A bundle's pieces, two on their way at once up to the last. `false` when one is not as long as the first says they are.
pub(crate) async fn read_in_order<F>(
    bytes: u64,
    into: &mut (impl AsyncWrite + Unpin),
    read: impl Fn(u64) -> F,
) -> Result<bool, RpcError>
where
    F: Future<Output = Result<serde_json::Value, RpcError>>,
{
    if bytes == 0 {
        return Ok(true);
    }
    let failed = |err: std::io::Error| RpcError::Failed(err.to_string());
    let piece = |offset: u64| {
        let reply = read(offset);
        async move {
            let reply = reply.await?;
            let data = base64::engine::general_purpose::STANDARD
                .decode(reply["data"].as_str().unwrap_or_default())
                .unwrap_or_default();
            Ok::<_, RpcError>((offset, data))
        }
    };
    let (_, first) = piece(0).await?;
    if first.is_empty() {
        return Ok(false);
    }
    into.write_all(&first).await.map_err(failed)?;
    let step = first.len();
    let last = (bytes - 1) / step as u64 * step as u64;
    // Alone at the end: hosts up to v0.3.34 take the end of the piece they read last for how far it all came.
    let ending = futures::stream::iter((last > 0).then_some(last))
        .map(&piece)
        .buffered(1);
    let mut rest = futures::stream::iter((step as u64..last).step_by(step))
        .map(&piece)
        .buffered(2)
        .chain(ending);
    while let Some(piece) = rest.next().await {
        let (offset, data) = piece?;
        if data.len() as u64 != (step as u64).min(bytes - offset) {
            return Ok(false);
        }
        into.write_all(&data).await.map_err(failed)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::{Value, json};
    use zeron_preview::mux::{BoxIo, Connector};
    use zeron_preview::peer::Peers;
    use zeron_term_link::{files::DirectDevices, remote::Direct};

    fn signed_in() -> watch::Sender<AuthState> {
        let user = crate::auth::AuthUser {
            id: "user".into(),
            email: "user@example.com".into(),
            name: None,
        };
        watch::channel(AuthState::SignedIn { user, org_id: None }).0
    }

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
        let account = signed_in();
        let direct = DirectFiles {
            service: Arc::downgrade(&engine),
            account: account.subscribe(),
        };
        let stream = zeron_rpc::DIRECT_UPLOADS;
        assert!(
            direct.connect(stream).await.is_err(),
            "nobody in particular"
        );
        let cloud = format!("{}x", zeron_proto::CLOUD_DEVICE_PREFIX);
        assert!(direct.connect_from(Some(&cloud), stream).await.is_err());

        let open = async || {
            zeron_rpc::stream_client(direct.connect_from(Some("phone"), stream).await.unwrap())
        };
        let phone = open().await;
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

        account.send_replace(AuthState::SignedOut);
        let late = open().await;
        let answer = late.call(methods::READ_ATTACHMENT_CHUNK, json!({})).await;
        assert!(answer.is_err(), "signed out: nothing is answered");
        account.send_replace(signed_in().borrow().clone());
        let phone = open().await;
        drop(engine);
        assert!(
            matches!(
                phone.call(methods::READ_ATTACHMENT_CHUNK, json!({})).await,
                Err(RpcError::UnknownMethod(_))
            ),
            "the engine is gone"
        );
        account.send_replace(AuthState::SignedOut);
        tokio::time::timeout(Duration::from_secs(5), phone.closed())
            .await
            .expect("what was open closes with the sign-out");
    }

    struct Bundle(Vec<u8>);

    #[async_trait::async_trait]
    impl RpcService for Bundle {
        async fn handle(&self, _: &str, params: Value) -> Result<RpcReply, RpcError> {
            let from = params["offset"].as_u64().unwrap() as usize;
            let to = (from + crate::chat_move::BUNDLE_CHUNK_BYTES).min(self.0.len());
            let data = base64::engine::general_purpose::STANDARD.encode(&self.0[from..to]);
            Ok(RpcReply::Value(json!({ "data": data })))
        }
    }

    /// Until v0.3.34 a host keeps the end of the piece it read last, and calls the work off when that stays short of
    /// the bundle for 3 minutes.
    #[tokio::test(start_paused = true)]
    async fn an_older_host_sees_that_its_whole_bundle_was_read() {
        const PIECE: u64 = crate::chat_move::BUNDLE_CHUNK_BYTES as u64;
        for size in [1, PIECE, PIECE + 1, 2 * PIECE + 1_000, 10 * PIECE + 1_000] {
            let read_to = std::sync::atomic::AtomicU64::new(0);
            let read = |offset: u64| {
                let read_to = &read_to;
                async move {
                    let data = vec![7u8; (size - offset).min(PIECE) as usize];
                    // 256 KB take longer to read than the few bytes at the end.
                    tokio::time::sleep(Duration::from_millis(data.len() as u64 / 1_000)).await;
                    read_to.store(offset + data.len() as u64, Ordering::SeqCst);
                    let data = base64::engine::general_purpose::STANDARD.encode(&data);
                    Ok::<Value, RpcError>(json!({ "data": data }))
                }
            };
            let mut into = Vec::new();
            assert!(read_in_order(size, &mut into, read).await.unwrap());
            assert_eq!(into.len() as u64, size);
            assert_eq!(read_to.into_inner(), size);
        }
    }

    struct Link(Peers);

    #[async_trait::async_trait]
    impl Direct for Link {
        async fn ready(&self, device: &str) -> bool {
            self.0.ready(device).await.is_some()
        }
        async fn open(&self, device: &str, service: &str) -> anyhow::Result<BoxIo> {
            Ok(Box::new(self.0.open(device, service, false).await?))
        }
    }

    fn pair(host: Arc<dyn Connector>, stop: &tokio_util::sync::CancellationToken) -> [Peers; 2] {
        let peers = ["device-a", "device-b"].map(|device| {
            let (mut peers, out) = Peers::new(device.into(), host.clone(), stop.clone());
            peers.set_ice_servers(Vec::new()).unwrap();
            peers.set_udp_addrs(vec!["127.0.0.1:0".into()]).unwrap();
            (peers, out)
        });
        let [(a, a_out), (b, b_out)] = peers;
        for (mut out, to, from) in [
            (a_out, b.clone(), "device-a"),
            (b_out, a.clone(), "device-b"),
        ] {
            tokio::spawn(async move {
                while let Some(message) = out.recv().await {
                    let _ = to.signal(from, message.signal).await;
                }
            });
        }
        [a, b]
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_bundle_goes_straight_and_arrives_whole_when_the_direct_connection_is_cut() {
        let bytes: Vec<u8> = (0..10usize << 20)
            .map(|i| (i.wrapping_mul(7919) >> 7) as u8)
            .collect();
        let host: Arc<dyn RpcService> = Arc::new(Bundle(bytes.clone()));
        let stop = tokio_util::sync::CancellationToken::new();
        let account = signed_in();
        let files = DirectFiles {
            service: Arc::downgrade(&host),
            account: account.subscribe(),
        };
        let [mac, pc] = pair(Arc::new(files), &stop);
        tokio::time::timeout(Duration::from_secs(20), pc.connect("device-a"))
            .await
            .expect("pairing in time")
            .unwrap();

        let ways = DirectDevices::new(Arc::new(Link(pc)));
        for cut_at in [None, Some(5u64 << 20)] {
            let (straight, relayed) = (AtomicUsize::new(0), AtomicUsize::new(0));
            let read = |offset: u64| {
                let (ways, host, mac, straight, relayed) =
                    (&ways, &host, &mac, &straight, &relayed);
                async move {
                    if cut_at.is_some_and(|at| offset >= at) {
                        mac.clear().await;
                    }
                    let params = json!({ "offset": offset });
                    if let Some(piece) = ways
                        .call("device-a", methods::READ_MOVE_BUNDLE, &params)
                        .await
                    {
                        straight.fetch_add(1, Ordering::SeqCst);
                        return piece;
                    }
                    relayed.fetch_add(1, Ordering::SeqCst);
                    match host.handle(methods::READ_MOVE_BUNDLE, params).await? {
                        RpcReply::Value(piece) => Ok(piece),
                        RpcReply::Stream(_) => unreachable!(),
                    }
                }
            };
            let began = std::time::Instant::now();
            let mut into = Vec::new();
            assert!(
                read_in_order(bytes.len() as u64, &mut into, read)
                    .await
                    .unwrap()
            );
            assert!(into == bytes, "whole");
            let (straight, relayed) = (straight.into_inner(), relayed.into_inner());
            println!(
                "10 MB in {:?}: {straight} pieces straight, {relayed} over the relay",
                began.elapsed()
            );
            assert_eq!(straight + relayed, 40);
            assert_eq!(relayed > 0, cut_at.is_some());
            assert!(straight >= 15);
        }
        stop.cancel();
    }
}
