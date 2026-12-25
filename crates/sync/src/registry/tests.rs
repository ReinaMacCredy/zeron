use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::socket::Progress;

/// Sockets that open at once and hold a list at step 5. The first "silent" ones never answer.
struct Sockets {
    silent: AtomicUsize,
    hellos: Arc<Mutex<Vec<Option<u64>>>>,
}

impl TextConnector for Sockets {
    fn connect(&self) -> BoxFuture<'static, Result<TextPipe, SyncError>> {
        let left = |n: usize| n.checked_sub(1);
        let silent = self.silent.fetch_update(Ordering::SeqCst, Ordering::SeqCst, left).is_ok();
        let hellos = self.hellos.clone();
        let (tx, mut from_client) = mpsc::channel::<String>(64);
        let (to_client, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            while let Some(text) = from_client.recv().await {
                let frame: serde_json::Value = serde_json::from_str(&text).unwrap();
                if frame["t"] == "hello" {
                    lock(&hellos).push(frame["cursor"].as_u64());
                    if !silent {
                        let state = serde_json::json!({ "t": "state", "seq": 5, "full": frame["cursor"].is_null(), "rows": [] });
                        let _ = to_client.send(state.to_string()).await;
                    }
                }
            }
        });
        Box::pin(async move { Ok(TextPipe { tx, rx, progress: Progress::default() }) })
    }
}

/// Brings a piece of the list every half second, then the rest at once or never.
struct Pull {
    pieces: u32,
    ends: bool,
}

const PIECE: Duration = Duration::from_millis(500);

impl RegistryTransport for Pull {
    fn fetch(&self, _: u64) -> BoxFuture<'static, Result<String, SyncError>> {
        unreachable!("the pull is watched")
    }

    fn fetch_moving(&self, _: u64, moved: Moved) -> BoxFuture<'static, Result<String, SyncError>> {
        let (pieces, ends) = (self.pieces, self.ends);
        Box::pin(async move {
            for _ in 0..pieces {
                tokio::time::sleep(PIECE).await;
                moved();
            }
            if !ends {
                std::future::pending::<()>().await;
            }
            Ok(serde_json::json!({ "seq": 5, "full": true, "gcFloor": 0, "rows": [] }).to_string())
        })
    }

    fn push(&self, _: String) -> BoxFuture<'static, Result<String, SyncError>> {
        unreachable!("nothing is queued")
    }
}

/// When a device without a list has it, and with which cursors its sockets said hello by a minute later.
async fn list_after(pull: Pull, silent: usize) -> (Duration, Vec<Option<u64>>) {
    let doc = Arc::new(Mutex::new(RegistryDoc::new("dev-a")));
    let hellos = Arc::default();
    let sockets = Sockets { silent: silent.into(), hellos: Arc::clone(&hellos) };
    let from = tokio::time::Instant::now();
    let client = RegistryClient::connect_with_transport(
        Arc::new(sockets),
        doc.clone(),
        "dev-a",
        RegistryTuning::default(),
        Some(Arc::new(pull)),
    )
    .await
    .unwrap();
    while lock(&doc).cursor() == 0 {
        assert!(from.elapsed() < Duration::from_secs(300), "never got it");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let took = from.elapsed();
    tokio::time::sleep(Duration::from_secs(60)).await;
    client.shutdown().await;
    let hellos = lock(&hellos).clone();
    (took, hellos)
}

#[tokio::test(start_paused = true)]
async fn the_socket_brings_the_list_when_https_falls_silent() {
    for (pieces, silent, within_ms) in [(0, 0, 3_100), (4, 0, 5_100), (0, 1, 13_600)] {
        let (took, hellos) = list_after(Pull { pieces, ends: false }, silent).await;
        println!("HTTPS stops after {pieces} pieces, {silent} silent sockets: {took:?} {hellos:?}");
        assert!(took <= Duration::from_millis(within_ms), "{pieces} pieces, {silent} silent sockets: {took:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_pull_that_moves_brings_the_list_alone() {
    let (took, hellos) = list_after(Pull { pieces: 240, ends: true }, 0).await;
    println!("a slow pull: {took:?} {hellos:?}");
    assert!(took >= PIECE * 240);
    assert_eq!(hellos, [Some(5)], "the socket brings only what is newer");
}
