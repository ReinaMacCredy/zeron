use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;
use zeron_rpc::{DIRECT_UPLOADS, RpcClient, RpcError};

use crate::remote::Direct;

const OPEN_BUDGET: Duration = Duration::from_secs(3);
/// Without a byte of the answer. A big one on a slow line takes as long as it takes, within [`CALL_MOST`].
const CALL_QUIET: Duration = Duration::from_secs(10);
const CALL_MOST: Duration = Duration::from_secs(600);
const TRY_AGAIN: Duration = Duration::from_secs(60);

/// Calls that carry files, straight to the other device once the two reach each other, which on one Wi-Fi is
/// most of the time. After its first failure it leaves everything to the relay.
pub struct DirectCalls {
    direct: Option<Arc<dyn Direct>>,
    device: String,
    link: tokio::sync::Mutex<Option<Arc<RpcClient>>>,
    warmed: AtomicBool,
    gone: AtomicBool,
}

impl DirectCalls {
    pub fn new(direct: Option<Arc<dyn Direct>>, device: &str) -> Self {
        Self {
            gone: AtomicBool::new(direct.is_none()),
            direct,
            device: device.to_owned(),
            link: tokio::sync::Mutex::new(None),
            warmed: AtomicBool::new(false),
        }
    }

    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    async fn is_open(&self) -> bool {
        let link = self.link.lock().await;
        !self.is_gone() && link.as_ref().is_some_and(|link| !link.is_closed())
    }

    async fn link(&self) -> Option<Arc<RpcClient>> {
        let direct = self.direct.as_ref().filter(|_| !self.is_gone())?;
        let mut link = self.link.lock().await;
        if let Some(link) = link.as_ref().filter(|link| !link.is_closed()) {
            return Some(link.clone());
        }
        if self.is_gone() {
            return None;
        }
        if !direct.ready(&self.device).await {
            if !self.warmed.swap(true, Ordering::AcqRel) {
                direct.warm(&self.device);
            }
            return None;
        }
        let opened = tokio::time::timeout(OPEN_BUDGET, direct.open(&self.device, DIRECT_UPLOADS));
        match opened.await {
            Ok(Ok(io)) => {
                tracing::info!(device = %self.device, "files go over the direct connection");
                self.warmed.store(false, Ordering::Release);
                *link = Some(Arc::new(zeron_rpc::stream_client(io)));
                link.clone()
            }
            // A host from before files went this way refuses.
            Ok(Err(_)) | Err(_) => {
                self.gone.store(true, Ordering::Release);
                None
            }
        }
    }

    /// `None`: ask the relay.
    pub async fn call(&self, method: &str, params: &Value) -> Option<Result<Value, RpcError>> {
        let link = self.link().await?;
        let answer = link
            .call_while_arriving(method, params.clone(), CALL_QUIET, CALL_MOST)
            .await;
        match answer {
            Some(Ok(reply)) => Some(Ok(reply)),
            Some(Err(why @ (RpcError::Failed(_) | RpcError::BadParams(_)))) => Some(Err(why)),
            Some(Err(_)) | None => {
                tracing::info!(device = %self.device, "the direct connection failed; the relay takes over");
                self.gone.store(true, Ordering::Release);
                None
            }
        }
    }
}

/// One [`DirectCalls`] for each device, and a new one a while after it gave up.
pub struct DirectDevices {
    direct: Arc<dyn Direct>,
    calls: Mutex<HashMap<String, (Instant, Arc<DirectCalls>)>>,
}

impl DirectDevices {
    pub fn new(direct: Arc<dyn Direct>) -> Self {
        Self {
            direct,
            calls: Mutex::default(),
        }
    }

    /// `None`: ask the relay.
    pub async fn call(
        &self,
        device: &str,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RpcError>> {
        if zeron_proto::is_cloud_device(device, "") {
            return None;
        }
        self.to(device).await.call(method, params).await
    }

    async fn to(&self, device: &str) -> Arc<DirectCalls> {
        let known = self.lock().get(device).map(|(_, calls)| calls.clone());
        if let Some(calls) = known
            && calls.is_open().await
        {
            return calls;
        }
        let mut all = self.lock();
        if let Some((since, calls)) = all.get(device)
            && since.elapsed() < TRY_AGAIN
        {
            return calls.clone();
        }
        let calls = Arc::new(DirectCalls::new(Some(self.direct.clone()), device));
        all.insert(device.to_owned(), (Instant::now(), calls.clone()));
        calls
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, Arc<DirectCalls>)>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait::async_trait]
impl zeron_rpc::DirectWay for DirectDevices {
    async fn call(
        &self,
        device: &str,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RpcError>> {
        DirectDevices::call(self, device, method, params).await
    }
}
