use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio::time::Instant;
use zeron_rpc::{DIRECT_UPLOADS, RpcClient, RpcError};

use crate::remote::Direct;

/// For finding out whether the two reach each other and opening the stream, together.
const OPEN_BUDGET: Duration = Duration::from_secs(3);
/// Without a byte of the answer. A big one on a slow line takes as long as it takes, within [`CALL_MOST`].
const CALL_QUIET: Duration = Duration::from_secs(10);
const CALL_MOST: Duration = Duration::from_secs(600);
const TRY_AGAIN: Duration = Duration::from_secs(60);

/// What the relay has left of `deadline` for a call that was made at `asked` and got no answer here. The
/// silence here counts, but not the time in which part of a big answer came.
pub fn left_for_the_relay(deadline: Duration, asked: Instant) -> Duration {
    deadline.saturating_sub(asked.elapsed().min(OPEN_BUDGET + CALL_QUIET))
}

/// Calls that carry files, straight to the other device once the two reach each other, which on one Wi-Fi is
/// most of the time. After its first failure it leaves everything to the relay.
pub struct DirectCalls {
    direct: Option<Arc<dyn Direct>>,
    device: String,
    link: tokio::sync::Mutex<Option<Arc<RpcClient>>>,
    warmed: AtomicBool,
    gave_up: watch::Sender<Option<Instant>>,
}

impl DirectCalls {
    pub fn new(direct: Option<Arc<dyn Direct>>, device: &str) -> Self {
        Self {
            gave_up: watch::channel(direct.is_none().then(Instant::now)).0,
            direct,
            device: device.to_owned(),
            link: tokio::sync::Mutex::new(None),
            warmed: AtomicBool::new(false),
        }
    }

    pub fn is_gone(&self) -> bool {
        self.gave_up.borrow().is_some()
    }

    fn give_up(&self) {
        self.gave_up.send_replace(Some(Instant::now()));
    }

    /// Or being opened by a call right now.
    fn is_open(&self) -> bool {
        !self.is_gone()
            && self.link.try_lock().map_or(true, |link| {
                link.as_ref().is_some_and(|link| !link.is_closed())
            })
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
        match direct.open(&self.device, DIRECT_UPLOADS).await {
            Ok(io) => {
                tracing::info!(device = %self.device, "files go over the direct connection");
                self.warmed.store(false, Ordering::Release);
                *link = Some(Arc::new(zeron_rpc::stream_client(io)));
                link.clone()
            }
            // A host from before files went this way refuses.
            Err(_) => {
                self.give_up();
                None
            }
        }
    }

    /// `None`: ask the relay.
    pub async fn call(&self, method: &str, params: &Value) -> Option<Result<Value, RpcError>> {
        let mut gave_up = self.gave_up.subscribe();
        tokio::select! {
            biased;
            answer = self.call_over_it(method, params) => answer,
            // Another call found it dead.
            _ = gave_up.wait_for(Option::is_some) => None,
        }
    }

    async fn call_over_it(&self, method: &str, params: &Value) -> Option<Result<Value, RpcError>> {
        let Ok(link) = tokio::time::timeout(OPEN_BUDGET, self.link()).await else {
            self.give_up();
            return None;
        };
        let link = link?;
        let answer = link
            .call_while_arriving(method, params.clone(), CALL_QUIET, CALL_MOST)
            .await;
        match answer {
            Some(Ok(reply)) => Some(Ok(reply)),
            Some(Err(why @ (RpcError::Failed(_) | RpcError::BadParams(_)))) => Some(Err(why)),
            // The other device is slow at this one alone.
            None if link.heard_within(CALL_QUIET) => None,
            Some(Err(_)) | None => {
                tracing::info!(device = %self.device, "the direct connection failed; the relay takes over");
                self.give_up();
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
        self.to(device).call(method, params).await
    }

    fn to(&self, device: &str) -> Arc<DirectCalls> {
        let mut all = self.lock();
        if let Some((since, calls)) = all.get(device)
            && (calls.is_open() || calls.gave_up.borrow().unwrap_or(*since).elapsed() < TRY_AGAIN)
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

#[cfg(test)]
mod tests {
    use super::*;
    use zeron_preview::mux::BoxIo;
    use zeron_rpc::{RpcReply, RpcService};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Way {
        /// Whether the devices reach each other is never known.
        ReadyHangs,
        OpenHangs,
        /// Opens, and nothing is ever heard over it.
        Silent,
        Answers,
    }

    struct Fake(Mutex<Way>);

    /// Answers at once, but for "Hangs".
    struct Host;

    #[async_trait::async_trait]
    impl RpcService for Host {
        async fn handle(&self, method: &str, _: Value) -> Result<RpcReply, RpcError> {
            if method == "Hangs" {
                std::future::pending::<()>().await;
            }
            Ok(RpcReply::Value(Value::Null))
        }
    }

    #[async_trait::async_trait]
    impl Direct for Fake {
        async fn ready(&self, _: &str) -> bool {
            let way = *self.0.lock().unwrap();
            if way == Way::ReadyHangs {
                std::future::pending::<()>().await;
            }
            true
        }
        async fn open(&self, _: &str, _: &str) -> anyhow::Result<BoxIo> {
            let way = *self.0.lock().unwrap();
            if way == Way::OpenHangs {
                std::future::pending::<()>().await;
            }
            let (ours, theirs) = tokio::io::duplex(256 * 1024);
            if way == Way::Answers {
                tokio::spawn(zeron_rpc::serve_stream(Arc::new(Host), theirs));
            } else {
                std::mem::forget(theirs);
            }
            Ok(Box::new(ours))
        }
    }

    fn to(way: Way) -> (Arc<Fake>, DirectDevices) {
        let fake = Arc::new(Fake(Mutex::new(way)));
        (fake.clone(), DirectDevices::new(fake))
    }

    async fn ask(ways: &DirectDevices, method: &str) -> (bool, u64) {
        let began = Instant::now();
        let answer = ways.call("pc", method, &Value::Null).await;
        (answer.is_some(), began.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn a_dead_connection_costs_one_wait_and_is_tried_again_a_minute_after() {
        for (way, first) in [(Way::ReadyHangs, 3), (Way::OpenHangs, 3), (Way::Silent, 10)] {
            let (fake, ways) = to(way);
            // All who ask meanwhile stop waiting with the first.
            let began = Instant::now();
            let asked = futures::future::join_all((0..5).map(|n| {
                let ways = &ways;
                async move {
                    tokio::time::sleep(Duration::from_millis(500 * n)).await;
                    ask(ways, "Read").await.0
                }
            }));
            assert_eq!(asked.await, [false; 5], "{way:?}");
            assert_eq!(began.elapsed().as_secs(), first, "{way:?}");

            *fake.0.lock().unwrap() = Way::Answers;
            assert_eq!(ask(&ways, "Read").await, (false, 0), "{way:?}: the relay has it");
            tokio::time::sleep(TRY_AGAIN).await;
            assert_eq!(ask(&ways, "Read").await, (true, 0), "{way:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_dies_after_long_use_is_not_opened_again_at_once() {
        let (fake, ways) = to(Way::Answers);
        assert!(ask(&ways, "Read").await.0);
        tokio::time::sleep(TRY_AGAIN * 2).await;
        // The other device fell asleep: what was open says nothing, and nothing opens.
        let calls = ways.lock().get("pc").unwrap().1.clone();
        let (ours, theirs) = tokio::io::duplex(1024);
        std::mem::forget(theirs);
        *calls.link.lock().await = Some(Arc::new(zeron_rpc::stream_client(ours)));
        *fake.0.lock().unwrap() = Way::OpenHangs;
        assert_eq!(ask(&ways, "Read").await, (false, 10));
        assert_eq!(ask(&ways, "Read").await, (false, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn one_file_the_other_device_is_slow_at_leaves_the_connection_to_the_rest() {
        let (_, ways) = to(Way::Answers);
        let others = async {
            loop {
                assert!(ask(&ways, "Read").await.0);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        };
        let (answered, after) = tokio::select! {
            asked = ask(&ways, "Hangs") => asked,
            _ = others => unreachable!(),
        };
        assert!(!answered && after <= 2 * CALL_QUIET.as_secs(), "{after}");
        assert!(ask(&ways, "Read").await.0);
    }
}
