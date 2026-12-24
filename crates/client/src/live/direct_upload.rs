use std::sync::Arc;

use serde_json::Value;
use zeron_rpc::RpcError;
use zeron_term_link::files::DirectCalls;
use zeron_term_link::remote::Direct;

use crate::error::{ClientError, Result};

/// One picture's way past the edge: slices go straight to the host once the two devices reach each other, and
/// over the relay before that and whenever it fails.
pub(crate) struct DirectUpload(DirectCalls);

impl DirectUpload {
    pub(crate) fn new(direct: Option<Arc<dyn Direct>>, device_id: &str) -> Self {
        Self(DirectCalls::new(direct, device_id))
    }

    /// `None`: ask the relay.
    pub(crate) async fn call(&self, method: &str, params: &Value) -> Option<Result<Value>> {
        let answer = self.0.call(method, params).await?;
        Some(answer.map_err(|err| match err {
            RpcError::Failed(why) | RpcError::BadParams(why) => {
                ClientError::HostError(format!("{method}: {why}"))
            }
            other => ClientError::HostError(format!("{method}: {other}")),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::json;
    use zeron_preview::mux::{BoxIo, Connector};
    use zeron_preview::peer::Peers;
    use zeron_rpc::{DIRECT_UPLOADS, RpcReply, RpcService, methods};
    use zeron_term_link::files::DirectDevices;

    use crate::Client;
    use crate::config::{ClientConfig, Credentials, DemoOptions};
    use crate::events::NullListener;
    use crate::live::{Bearer, relay::Relay};

    #[derive(Clone, Default)]
    struct Host(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl RpcService for Host {
        async fn handle(
            &self,
            method: &str,
            params: Value,
        ) -> std::result::Result<RpcReply, RpcError> {
            if method == methods::READ_ATTACHMENT_CHUNK {
                return Ok(RpcReply::Value(
                    json!({ "data": "x".repeat(40_000), "of": params["path"] }),
                ));
            }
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
        let piece = json!({ "path": "page.html", "offset": 0 });
        let began = std::time::Instant::now();
        for _ in 0..10 {
            let read = upload.call(methods::READ_ATTACHMENT_CHUNK, &piece).await;
            assert_eq!(read.expect("direct").unwrap()["of"], "page.html");
        }
        println!(
            "300 KB read over the direct connection in {:?}",
            began.elapsed()
        );

        mac.clear().await;
        phone.clear().await;
        assert!(
            upload.call(methods::UPLOAD_CHUNK, &slice).await.is_none(),
            "gone: the relay's again"
        );
        assert!(
            upload
                .call(methods::READ_ATTACHMENT_CHUNK, &piece)
                .await
                .is_none(),
            "from the very next piece"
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
        assert!(upload.0.is_gone(), "and it isn't asked for every slice");
    }

    /// A computer within reach. One from before files were read this way too knows none of those methods.
    #[derive(Clone)]
    struct Near {
        reads: bool,
        opened: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl RpcService for Near {
        async fn handle(
            &self,
            method: &str,
            params: Value,
        ) -> std::result::Result<RpcReply, RpcError> {
            if !self.reads {
                return Err(RpcError::UnknownMethod(method.to_owned()));
            }
            Ok(RpcReply::Value(json!({ "of": params["path"] })))
        }
    }

    #[async_trait::async_trait]
    impl Direct for Near {
        async fn ready(&self, _: &str) -> bool {
            true
        }
        async fn open(&self, _: &str, _: &str) -> anyhow::Result<BoxIo> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            let (ours, theirs) = tokio::io::duplex(1024);
            tokio::spawn(zeron_rpc::serve_stream(Arc::new(self.clone()), ours));
            Ok(Box::new(theirs))
        }
    }

    #[tokio::test]
    async fn files_are_read_straight_and_all_else_is_asked_over_the_relay() {
        let dir = tempfile::tempdir().unwrap();
        let client = Client::new(
            ClientConfig::new("https://edge.invalid", dir.path()),
            Credentials::Demo(DemoOptions::default()),
            Arc::new(NullListener),
        )
        .unwrap();
        for reads in [true, false] {
            // No edge there: what goes over the relay gets no answer.
            let relay = Relay::new(
                &client.inner,
                "http://127.0.0.1:1",
                Bearer(Arc::downgrade(&client.inner)),
            );
            let opened = Arc::new(AtomicUsize::new(0));
            let near = Near {
                reads,
                opened: opened.clone(),
            };
            assert!(relay.direct.set(DirectDevices::new(Arc::new(near))).is_ok());
            let straight = async |method: &str| {
                let call = relay.call("device-a", method, json!({ "path": "page.html" }));
                tokio::time::timeout(Duration::from_millis(300), call)
                    .await
                    .is_ok_and(|read| read.is_ok_and(|read| read["of"] == "page.html"))
            };
            for method in [
                methods::READ_ATTACHMENT_CHUNK,
                methods::READ_WORKSPACE_FILE,
                methods::READ_WORKSPACE_IMAGE,
            ] {
                assert_eq!(straight(method).await, reads, "{method}");
            }
            assert!(!straight(methods::LIST_FOLDERS).await);
            assert_eq!(
                opened.load(Ordering::SeqCst),
                1,
                "an older host isn't asked for every piece"
            );
        }
    }
}
