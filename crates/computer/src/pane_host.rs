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
    RespondZeronBrowserParams, ZeronBrowserGrant, ZeronBrowserHostItem, ZeronBrowserHostKind,
    ZeronBrowserHostRequest,
};
use zeron_proto::control::HoldControlParams;

use super::backend::{ComputerBrowserCallResult, ComputerError};
use super::tools::native_browser::{PaneReply, PaneTransport};

const NO_PANE_HOST: &str =
    "The Zeron browser needs the Zeron desktop app open on this Mac; no browser pane is connected.";
const PANE_HOST_LOST: &str = "The Zeron app closed before the browser answered; an action may have been dispatched. Inspect before retrying.";
const PANE_CANCELLED: &str =
    "The browser call was cancelled; an action may have been dispatched. Inspect before retrying.";
const PANE_NOT_SENT: &str = "The browser call was cancelled before it was sent; nothing was done.";
const PANE_TIMEOUT: Duration = Duration::from_secs(30);

type Reply = Result<PaneReply, String>;

struct Live {
    id: u64,
    items: tokio::sync::mpsc::UnboundedSender<ZeronBrowserHostItem>,
    pending: HashMap<String, tokio::sync::oneshot::Sender<Reply>>,
}

#[derive(Default)]
pub struct PaneHost {
    live: Mutex<Option<Live>>,
    next_id: AtomicU64,
    /// The app does a chat's calls one at a time. A call waits for its turn here and not in the app, so
    /// its limit starts when the app can start it, and one given up on is never sent.
    turns: Mutex<HashMap<String, Turn>>,
}

type Turn = Arc<tokio::sync::Mutex<()>>;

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

    fn turn(&self, chat_id: &str) -> Turn {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.retain(|_, turn| Arc::strong_count(turn) > 1);
        turns.entry(chat_id.to_owned()).or_default().clone()
    }

    pub fn register(self: &Arc<Self>) -> Result<BoxStream<'static, ZeronBrowserHostItem>, String> {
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
                (Some(result), _) => Ok(PaneReply {
                    result,
                    picture: params.picture,
                }),
                (None, error) => Err(error.unwrap_or_else(|| "The browser pane failed.".into())),
            });
        }
    }

    pub fn notify(&self, kind: ZeronBrowserHostKind, chat_id: &str) {
        self.send(ZeronBrowserHostItem::Request(Box::new(
            ZeronBrowserHostRequest {
                id: uuid::Uuid::new_v4().to_string(),
                kind,
                chat_id: chat_id.to_owned(),
                turn_id: None,
                args: Value::Null,
                grant: ZeronBrowserGrant::default(),
                not_after_ms: None,
            },
        )));
    }

    pub fn hold(&self, chat_id: &str, held: bool) {
        self.send(ZeronBrowserHostItem::Hold(HoldControlParams {
            chat_id: chat_id.to_owned(),
            held,
        }));
    }

    fn send(&self, item: ZeronBrowserHostItem) {
        if let Some(live) = self.live().as_ref() {
            let _ = live.items.send(item);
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
    ) -> Result<PaneReply, ComputerError> {
        let kind = ZeronBrowserHostKind::Call;
        self.ask(kind, chat_id, turn_id, args, grant, signal).await
    }

    async fn fill(
        &self,
        chat_id: &str,
        args: serde_json::Map<String, Value>,
        grant: ZeronBrowserGrant,
        signal: CancellationToken,
    ) -> Result<ComputerBrowserCallResult, ComputerError> {
        let kind = ZeronBrowserHostKind::Fill;
        let reply = self.ask(kind, chat_id, None, args, grant, signal).await?;
        Ok(reply.result)
    }
}

impl PaneHost {
    async fn ask(
        &self,
        kind: ZeronBrowserHostKind,
        chat_id: &str,
        turn_id: Option<&str>,
        args: serde_json::Map<String, Value>,
        grant: ZeronBrowserGrant,
        signal: CancellationToken,
    ) -> Result<PaneReply, ComputerError> {
        let turn = tokio::select! {
            biased;
            () = signal.cancelled() => return Err(ComputerError::Other(PANE_NOT_SENT.into())),
            turn = self.turn(chat_id).lock_owned() => turn,
        };
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        {
            let mut live = self.live();
            let live = live
                .as_mut()
                .ok_or_else(|| ComputerError::Other(NO_PANE_HOST.into()))?;
            let request = ZeronBrowserHostRequest {
                id: id.clone(),
                kind,
                chat_id: chat_id.to_owned(),
                turn_id: turn_id.map(str::to_owned),
                args: Value::Object(args),
                grant,
                not_after_ms: Some(
                    chrono::Utc::now().timestamp_millis() + PANE_TIMEOUT.as_millis() as i64,
                ),
            };
            let item = ZeronBrowserHostItem::Request(Box::new(request));
            if live.items.send(item).is_err() {
                return Err(ComputerError::Other(NO_PANE_HOST.into()));
            }
            live.pending.retain(|_, waiting| !waiting.is_closed());
            live.pending.insert(id, tx);
        }
        let given_up = tokio::select! {
            answer = &mut rx => {
                return match answer {
                    Ok(reply) => reply.map_err(ComputerError::Other),
                    Err(_) => Err(ComputerError::Other(PANE_HOST_LOST.into())),
                };
            }
            () = tokio::time::sleep(PANE_TIMEOUT) => "The browser did not answer within 30 seconds; an action may have been dispatched. Inspect before retrying.",
            () = signal.cancelled() => PANE_CANCELLED,
        };
        // The app may still be on it: the chat's next call waits for that, up to another limit.
        tokio::spawn(async move {
            let _turn = turn;
            let _ = tokio::time::timeout(PANE_TIMEOUT, rx).await;
        });
        Err(ComputerError::Other(given_up.into()))
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt;

    use super::*;

    fn sent(item: Option<ZeronBrowserHostItem>) -> ZeronBrowserHostRequest {
        match item {
            Some(ZeronBrowserHostItem::Request(request)) => *request,
            other => panic!("expected a request, got {other:?}"),
        }
    }

    fn call(
        host: &Arc<PaneHost>,
        chat: &'static str,
        turn: &'static str,
        signal: CancellationToken,
    ) -> tokio::task::JoinHandle<Result<PaneReply, ComputerError>> {
        let host = host.clone();
        tokio::spawn(async move {
            host.call(
                chat,
                Some(turn),
                serde_json::Map::new(),
                ZeronBrowserGrant::default(),
                signal,
            )
            .await
        })
    }

    fn done(id: String) -> RespondZeronBrowserParams {
        RespondZeronBrowserParams {
            id,
            result: Some(Default::default()),
            error: None,
            picture: Some("jpeg".into()),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_waits_for_its_own_chats_alone_and_then_has_its_whole_limit() {
        let host = Arc::new(PaneHost::default());
        let mut stream = host.register().unwrap();
        let slow = call(&host, "a", "slow", CancellationToken::new());
        let slow_id = sent(stream.next().await).id;
        let behind = call(&host, "a", "behind", CancellationToken::new());
        tokio::time::sleep(Duration::from_millis(1)).await;
        let cancelled = CancellationToken::new();
        let gone = call(&host, "a", "gone", cancelled.clone());
        let other = call(&host, "b", "other", CancellationToken::new());
        tokio::time::sleep(Duration::from_millis(1)).await;
        let at_once = stream.next().now_or_never();
        let request = sent(at_once.expect("another chat's call does not wait"));
        assert_eq!(request.chat_id, "b");
        host.respond(done(request.id));
        assert!(other.await.unwrap().is_ok());
        tokio::time::sleep(Duration::from_secs(20)).await;
        cancelled.cancel();
        let refused = gone.await.unwrap().unwrap_err().to_string();
        assert!(refused.contains("nothing was done"), "{refused}");
        tokio::time::sleep(Duration::from_secs(11)).await;
        let late = slow.await.unwrap().unwrap_err().to_string();
        assert!(late.contains("30 seconds"), "{late}");
        assert!(
            stream.next().now_or_never().is_none(),
            "the app is still on the first call"
        );
        host.respond(done(slow_id));
        let second = sent(stream.next().await);
        assert_eq!(
            second.turn_id.as_deref(),
            Some("behind"),
            "the call given up on is skipped"
        );
        tokio::time::sleep(Duration::from_secs(29)).await;
        host.respond(done(second.id));
        let reply = behind.await.unwrap().unwrap();
        assert_eq!(reply.picture.as_deref(), Some("jpeg"));
    }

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
        let request = sent(stream.next().await);
        assert_eq!(request.kind, ZeronBrowserHostKind::Call);
        assert_eq!(request.chat_id, "chat");
        host.respond(RespondZeronBrowserParams {
            id: request.id,
            result: None,
            error: Some("The user took over this tab.".into()),
            picture: None,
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
        assert_eq!(sent(stream.next().await).kind, ZeronBrowserHostKind::Revoke);
        host.hold("chat", true);
        assert_eq!(
            serde_json::to_value(stream.next().await.unwrap()).unwrap(),
            serde_json::json!({ "chatId": "chat", "held": true })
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
