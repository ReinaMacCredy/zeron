use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_tungstenite::tungstenite::{Error, handshake::derive_accept_key};
use zeron_sync::dial::{TEST_ROOT, connect_link, connect_ws};

/// What the edge does with a connection after answering its HEAD.
const SERVES: u8 = 0;
const CLOSES: u8 = 1;
const GOES_SILENT: u8 = 2;
const REFUSES: u8 = 3;

struct Edge {
    url: String,
    after_head: Arc<AtomicU8>,
    /// Every request and end, with the number of its connection.
    seen: Arc<Mutex<Vec<(usize, &'static str)>>>,
}

impl Edge {
    async fn start() -> Self {
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        TEST_ROOT.set(cert.cert.der().clone()).unwrap();
        let key = PrivateKeyDer::try_from(cert.signing_key.serialize_der()).unwrap();
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let edge = Self {
            url: format!("wss://{}/", listener.local_addr().unwrap()),
            after_head: Arc::default(),
            seen: Arc::default(),
        };
        let (after_head, seen) = (edge.after_head.clone(), edge.seen.clone());
        tokio::spawn(async move {
            for conn in 1.. {
                let (stream, _) = listener.accept().await.unwrap();
                let (acceptor, after_head) = (acceptor.clone(), after_head.clone());
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut stream = acceptor.accept(stream).await.unwrap();
                    let mut warmed = false;
                    loop {
                        let mut head = Vec::new();
                        while !head.ends_with(b"\r\n\r\n") {
                            if !matches!(stream.read_buf(&mut head).await, Ok(1..)) {
                                seen.lock().unwrap().push((conn, "end"));
                                return;
                            }
                        }
                        let head = String::from_utf8(head).unwrap();
                        let mode = if warmed {
                            after_head.load(Ordering::SeqCst)
                        } else {
                            SERVES
                        };
                        let answer = if head.starts_with("HEAD ") {
                            seen.lock().unwrap().push((conn, "head"));
                            warmed = true;
                            "HTTP/1.1 404 Not Found\r\nConnection: keep-alive\r\n\r\n".to_owned()
                        } else {
                            seen.lock().unwrap().push((conn, "upgrade"));
                            let key = head
                                .lines()
                                .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
                                .unwrap();
                            match mode {
                                GOES_SILENT => continue,
                                REFUSES => "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"
                                    .to_owned(),
                                _ => format!(
                                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                                    derive_accept_key(key.as_bytes())
                                ),
                            }
                        };
                        stream.write_all(answer.as_bytes()).await.unwrap();
                        if warmed && after_head.load(Ordering::SeqCst) == CLOSES {
                            let _ = stream.shutdown().await;
                            return;
                        }
                    }
                });
            }
        });
        edge
    }

    async fn sees(&self, event: (usize, &'static str)) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !self.seen.lock().unwrap().contains(&event) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{event:?} not in {:?}", self.seen.lock().unwrap()));
        // The answer still has to reach the client.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    fn upgrades(&self) -> Vec<usize> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|(_, what)| *what == "upgrade")
            .map(|(conn, _)| *conn)
            .collect()
    }
}

#[tokio::test]
async fn the_next_dial_upgrades_a_connection_that_is_ready() {
    let edge = Edge::start().await;
    let _first = connect_ws(&edge.url).await.unwrap();
    edge.sees((2, "head")).await;
    let _link = connect_link(&edge.url).await.unwrap();
    let _second = connect_ws(&edge.url).await.unwrap();
    assert_eq!(
        edge.upgrades(),
        [1, 3, 2],
        "the link leaves the spare alone"
    );

    // One the edge has closed.
    edge.after_head.store(CLOSES, Ordering::SeqCst);
    edge.sees((4, "head")).await;
    let _third = connect_ws(&edge.url).await.unwrap();
    assert_eq!(edge.upgrades(), [1, 3, 2, 5]);

    // One the network lost without a word.
    edge.after_head.store(GOES_SILENT, Ordering::SeqCst);
    edge.sees((6, "head")).await;
    let asked = std::time::Instant::now();
    let _fourth = connect_ws(&edge.url).await.unwrap();
    println!("past a silent spare: {:?}", asked.elapsed());
    assert_eq!(edge.upgrades(), [1, 3, 2, 5, 6, 7]);

    // A refusal is the edge's answer, not a dead connection.
    edge.after_head.store(REFUSES, Ordering::SeqCst);
    edge.sees((8, "head")).await;
    assert!(matches!(connect_ws(&edge.url).await, Err(Error::Http(_))));
    assert_eq!(edge.upgrades(), [1, 3, 2, 5, 6, 7, 8]);
    edge.after_head.store(SERVES, Ordering::SeqCst);

    // The app at rest closes it and opens no other.
    let _fifth = connect_ws(&edge.url).await.unwrap();
    edge.sees((10, "head")).await;
    zeron_sync::wake::set_resting(true);
    edge.sees((10, "end")).await;
    let _sixth = connect_ws(&edge.url).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(edge.seen.lock().unwrap().last(), Some(&(11, "upgrade")));
}
