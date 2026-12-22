use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use zeron_rpc::{DIRECT_UPLOADS, RpcClient, RpcError};
use zeron_term_link::remote::Direct;

use crate::error::{ClientError, Result};

const OPEN_BUDGET: Duration = Duration::from_secs(3);
const CALL_BUDGET: Duration = Duration::from_secs(10);

/// One picture's way past the edge: slices go straight to the host once the two devices reach each other,
/// which on one Wi-Fi is most of the time, and over the relay before that and whenever it fails.
pub(crate) struct DirectUpload {
    direct: Option<Arc<dyn Direct>>,
    device_id: String,
    link: tokio::sync::Mutex<Option<Arc<RpcClient>>>,
    gone: AtomicBool,
}

impl DirectUpload {
    pub(crate) fn new(direct: Option<Arc<dyn Direct>>, device_id: &str) -> Self {
        Self {
            gone: AtomicBool::new(direct.is_none()),
            direct,
            device_id: device_id.to_owned(),
            link: tokio::sync::Mutex::new(None),
        }
    }

    async fn link(&self) -> Option<Arc<RpcClient>> {
        let direct = self
            .direct
            .as_ref()
            .filter(|_| !self.gone.load(Ordering::Acquire))?;
        let mut link = self.link.lock().await;
        if let Some(link) = &*link {
            return Some(link.clone());
        }
        if self.gone.load(Ordering::Acquire) || !direct.ready(&self.device_id).await {
            return None;
        }
        let opened =
            tokio::time::timeout(OPEN_BUDGET, direct.open(&self.device_id, DIRECT_UPLOADS));
        match opened.await {
            Ok(Ok(io)) => {
                tracing::info!(device = %self.device_id, "upload goes over the direct connection");
                *link = Some(Arc::new(zeron_rpc::stream_client(io)));
                link.clone()
            }
            // A host from before it took files this way refuses.
            Ok(Err(_)) | Err(_) => {
                self.gone.store(true, Ordering::Release);
                None
            }
        }
    }

    /// `None`: ask the relay.
    pub(crate) async fn call(&self, method: &str, params: &Value) -> Option<Result<Value>> {
        let link = self.link().await?;
        match tokio::time::timeout(CALL_BUDGET, link.call(method, params.clone())).await {
            Ok(Ok(reply)) => Some(Ok(reply)),
            Ok(Err(RpcError::Failed(why) | RpcError::BadParams(why))) => {
                Some(Err(ClientError::HostError(format!("{method}: {why}"))))
            }
            Ok(Err(_)) | Err(_) => {
                tracing::info!(device = %self.device_id, "the direct connection failed; the relay takes over");
                self.gone.store(true, Ordering::Release);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicUsize;

    use serde_json::json;
    use zeron_preview::mux::{BoxIo, Connector};
    use zeron_preview::peer::Peers;
    use zeron_rpc::{RpcReply, RpcService, methods};

    #[derive(Clone, Default)]
    struct Host(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl RpcService for Host {
        async fn handle(&self, _: &str, params: Value) -> std::result::Result<RpcReply, RpcError> {
            let bytes = params["data"].as_str().unwrap_or_default().len();
            self.0.fetch_add(bytes, Ordering::SeqCst);
            Ok(RpcReply::Value(json!({ "ok": true })))
        }
    }

    #[async_trait::async_trait]
    impl Connector for Host {
        async fn connect(&self, service: &str) -> anyhow::Result<BoxIo> {
            anyhow::ensure!(
                service == DIRECT_UPLOADS,
                "an older host knows no such stream"
            );
            let (ours, theirs) = tokio::io::duplex(256 * 1024);
            tokio::spawn(zeron_rpc::serve_stream(Arc::new(self.clone()), ours));
            Ok(Box::new(theirs))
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

    struct OldHost;

    #[async_trait::async_trait]
    impl Direct for OldHost {
        async fn ready(&self, _: &str) -> bool {
            true
        }
        async fn open(&self, _: &str, _: &str) -> anyhow::Result<BoxIo> {
            anyhow::bail!("preview service unavailable")
        }
    }

    fn pair(host: &Host) -> (Peers, Peers, tokio_util::sync::CancellationToken) {
        let stop = tokio_util::sync::CancellationToken::new();
        let peers = ["device-a", "device-b"].map(|device| {
            let (mut peers, out) = Peers::new(device.into(), Arc::new(host.clone()), stop.clone());
            peers.set_ice_servers(Vec::new()).unwrap();
            peers.set_udp_addrs(vec!["127.0.0.1:0".into()]).unwrap();
            (peers, out)
        });
        let [(mac, mut mac_out), (phone, mut phone_out)] = peers;
        let (to_phone, to_mac) = (phone.clone(), mac.clone());
        tokio::spawn(async move {
            while let Some(message) = mac_out.recv().await {
                let _ = to_phone.signal("device-a", message.signal).await;
            }
        });
        tokio::spawn(async move {
            while let Some(message) = phone_out.recv().await {
                let _ = to_mac.signal("device-b", message.signal).await;
            }
        });
        (mac, phone, stop)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn slices_go_straight_to_the_host_once_the_devices_reach_each_other_and_back_to_the_relay_after()
     {
        let host = Host::default();
        let (mac, phone, stop) = pair(&host);
        let upload = DirectUpload::new(Some(Arc::new(Link(phone.clone()))), "device-a");
        let slice = json!({ "uploadId": "u", "seq": 0, "data": "x".repeat(40_000) });
        assert!(
            upload.call(methods::UPLOAD_CHUNK, &slice).await.is_none(),
            "not paired: the relay's"
        );

        tokio::time::timeout(Duration::from_secs(20), phone.connect("device-a"))
            .await
            .expect("pairing in time")
            .unwrap();
        let began = std::time::Instant::now();
        for _ in 0..100 {
            assert!(
                upload
                    .call(methods::UPLOAD_CHUNK, &slice)
                    .await
                    .expect("direct")
                    .is_ok()
            );
        }
        println!("4 MB over the direct connection in {:?}", began.elapsed());
        assert_eq!(host.0.load(Ordering::SeqCst), 4_000_000);

        mac.clear().await;
        phone.clear().await;
        assert!(
            upload.call(methods::UPLOAD_CHUNK, &slice).await.is_none(),
            "gone: the relay's again"
        );
        stop.cancel();
    }

    #[tokio::test]
    async fn a_host_that_takes_no_files_this_way_gets_them_over_the_relay() {
        let upload = DirectUpload::new(Some(Arc::new(OldHost)), "device-a");
        assert!(
            upload
                .call(methods::UPLOAD_CHUNK, &json!({}))
                .await
                .is_none()
        );
        assert!(
            upload.gone.load(Ordering::SeqCst),
            "and it isn't asked for every slice"
        );
    }
}
