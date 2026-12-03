use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use zeron_proto::computer::{
    CuaToolResult, RespondZeronBrowserParams, ZeronBrowserGrant, ZeronBrowserHostKind,
    ZeronBrowserHostRequest,
};

use super::backend::ComputerError;
use super::tools::native_browser::PaneTransport;

const NO_PANE_HOST: &str =
    "The Zeron browser needs the Zeron desktop app open on this Mac; no browser pane is connected.";
const PANE_HOST_LOST: &str = "The Zeron app closed before the browser answered; an action may have been dispatched. Inspect before retrying.";
const PANE_CANCELLED: &str =
    "The browser call was cancelled; an action may have been dispatched. Inspect before retrying.";
const PANE_TIMEOUT: Duration = Duration::from_secs(30);

type Reply = Result<CuaToolResult, String>;

struct Live {
    id: u64,
    items: tokio::sync::mpsc::UnboundedSender<ZeronBrowserHostRequest>,
    pending: HashMap<String, tokio::sync::oneshot::Sender<Reply>>,
}

#[derive(Default)]
pub struct PaneHost {
    live: Mutex<Option<Live>>,
    next_id: AtomicU64,
}

struct Registration {
    host: Arc<PaneHost>,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let lost = {
            let mut live = self.host.live();
            match live.as_ref() {
                Some(current) if current.id == self.id => live.take(),
                _ => None,
            }
        };
        for (_, pending) in lost.into_iter().flat_map(|live| live.pending) {
            let _ = pending.send(Err(PANE_HOST_LOST.into()));
        }
    }
}

impl PaneHost {
    fn live(&self) -> MutexGuard<'_, Option<Live>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn register(
        self: &Arc<Self>,
    ) -> Result<BoxStream<'static, ZeronBrowserHostRequest>, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (items, received) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut live = self.live();
            if live.as_ref().is_some_and(|live| !live.items.is_closed()) {
                return Err(
                    "Another Zeron desktop app already hosts the browser pane for this engine."
                        .into(),
                );
            }
            *live = Some(Live {
                id,
                items,
                pending: HashMap::new(),
            });
        }
        let registration = Registration {
            host: self.clone(),
            id,
        };
        Ok(futures::stream::unfold(
            (received, registration),
            |(mut received, registration)| async move {
                received
                    .recv()
                    .await
                    .map(|item| (item, (received, registration)))
            },
        )
        .boxed())
    }

    pub fn respond(&self, params: RespondZeronBrowserParams) {
        let sender = self
            .live()
            .as_mut()
            .and_then(|live| live.pending.remove(&params.id));
        if let Some(sender) = sender {
            let _ = sender.send(match (params.result, params.error) {
                (Some(result), _) => Ok(result),
                (None, error) => Err(error.unwrap_or_else(|| "The browser pane failed.".into())),
            });
        }
    }

    pub fn notify(&self, kind: ZeronBrowserHostKind, chat_id: &str) {
        if let Some(live) = self.live().as_ref() {
            let _ = live.items.send(ZeronBrowserHostRequest {
                id: uuid::Uuid::new_v4().to_string(),
                kind,
                chat_id: chat_id.to_owned(),
                turn_id: None,
                args: Value::Null,
                grant: ZeronBrowserGrant::default(),
            });
        }
    }

    fn forget(&self, id: &str) {
        if let Some(live) = self.live().as_mut() {
            live.pending.remove(id);
        }
    }
}

#[async_trait]
impl PaneTransport for PaneHost {
    async fn call(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
        args: serde_json::Map<String, Value>,
        grant: ZeronBrowserGrant,
        signal: CancellationToken,
    ) -> Result<CuaToolResult, ComputerError> {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut live = self.live();
            if signal.is_cancelled() {
                return Err(ComputerError::Other(PANE_CANCELLED.into()));
            }
            let live = live
                .as_mut()
                .ok_or_else(|| ComputerError::Other(NO_PANE_HOST.into()))?;
            let request = ZeronBrowserHostRequest {
                id: id.clone(),
                kind: ZeronBrowserHostKind::Call,
                chat_id: chat_id.to_owned(),
                turn_id: turn_id.map(str::to_owned),
                args: Value::Object(args),
                grant,
            };
            if live.items.send(request).is_err() {
                return Err(ComputerError::Other(NO_PANE_HOST.into()));
            }
            live.pending.insert(id.clone(), tx);
        }
        let answer = tokio::select! {
            answer = tokio::time::timeout(PANE_TIMEOUT, rx) => answer,
            () = signal.cancelled() => {
                self.forget(&id);
                return Err(ComputerError::Other(PANE_CANCELLED.into()));
            }
        };
        match answer {
            Ok(Ok(reply)) => reply.map_err(ComputerError::Other),
            Ok(Err(_)) => Err(ComputerError::Other(PANE_HOST_LOST.into())),
            Err(_) => {
                self.forget(&id);
                Err(ComputerError::Other(
                    "The browser did not answer within 30 seconds; an action may have been dispatched. Inspect before retrying.".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_app_hosts_the_pane_and_its_answer_reaches_the_waiting_call() {
        let host = Arc::new(PaneHost::default());
        let mut stream = host.register().unwrap();
        assert!(host.register().is_err());
        let caller = host.clone();
        let call = tokio::spawn(async move {
            caller
                .call(
                    "chat",
                    Some("turn"),
                    serde_json::Map::new(),
                    ZeronBrowserGrant::default(),
                    CancellationToken::new(),
                )
                .await
        });
        let request = stream.next().await.unwrap();
        assert_eq!(request.kind, ZeronBrowserHostKind::Call);
        assert_eq!(request.chat_id, "chat");
        host.respond(RespondZeronBrowserParams {
            id: request.id,
            result: None,
            error: Some("The user took over this tab.".into()),
        });
        let error = call.await.unwrap().unwrap_err().to_string();
        assert!(error.contains("took over"), "{error}");
        let stopped = CancellationToken::new();
        stopped.cancel();
        let refused = host
            .call(
                "chat",
                None,
                serde_json::Map::new(),
                ZeronBrowserGrant::default(),
                stopped,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("cancelled"), "{refused}");
        host.notify(ZeronBrowserHostKind::Revoke, "chat");
        assert_eq!(
            stream.next().await.unwrap().kind,
            ZeronBrowserHostKind::Revoke
        );
        drop(stream);
        let lost = host
            .call(
                "chat",
                None,
                serde_json::Map::new(),
                ZeronBrowserGrant::default(),
                CancellationToken::new(),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(lost.contains("no browser pane"), "{lost}");
        assert!(host.register().is_ok());
    }
}
