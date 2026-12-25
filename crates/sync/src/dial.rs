use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::task::{Context, Waker};
use std::time::{Duration, SystemTime};

use futures::stream::{FuturesUnordered, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::{Error as WsError, TlsError, UrlError};

const DIAL_DEADLINE: Duration = Duration::from_secs(20);
const STAGGER: Duration = Duration::from_millis(250);
/// The edge closes a connection 400 s after its last request (measured 2026-12-23).
const SPARE_LIFE: Duration = Duration::from_secs(300);
/// An upgrade on a live spare took 0.25 s, 0.52 s at p90.
const SPARE_ANSWER: Duration = Duration::from_secs(2);

type Stream = MaybeTlsStream<crate::socket::ProgressIo<TcpStream>>;
pub type WsStream = crate::socket::Connection<Stream>;

/// What a device link keeps in the kernel. Left to grow it reaches megabytes, minutes of a slow uplink that
/// nothing urgent can overtake; this much still carries 800 KB/s over a 60 ms round trip.
const LINK_SEND_BUFFER: u32 = 48 * 1024;

pub async fn connect_ws(url: &str) -> Result<WsStream, WsError> {
    connect(url, None).await.map(|(ws, _)| ws)
}

/// A device link: calls and answers of every size, where the small ones must not wait long.
pub async fn connect_link(
    url: &str,
) -> Result<(WsStream, tokio_tungstenite::tungstenite::http::HeaderMap), WsError> {
    connect(url, Some(LINK_SEND_BUFFER)).await
}

async fn connect(
    url: &str,
    send_buffer: Option<u32>,
) -> Result<(WsStream, tokio_tungstenite::tungstenite::http::HeaderMap), WsError> {
    tokio::time::timeout(DIAL_DEADLINE, connect_ws_inner(url, send_buffer))
        .await
        .map_err(|_| {
            WsError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "WebSocket dial timed out",
            ))
        })?
}

fn ws_config() -> tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
    const MAX_MESSAGE_BYTES: usize = 512 << 20;
    tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE_BYTES),
        max_frame_size: Some(MAX_MESSAGE_BYTES),
        ..Default::default()
    }
}

async fn connect_ws_inner(
    url: &str,
    send_buffer: Option<u32>,
) -> Result<(WsStream, tokio_tungstenite::tungstenite::http::HeaderMap), WsError> {
    let request = url.into_client_request()?;
    let uri = request.uri();
    let host = uri
        .host()
        .ok_or(WsError::Url(UrlError::NoHostName))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
        Some("wss") => 443,
        _ => 80,
    });
    let tls = uri.scheme_str() == Some("wss");
    let uses_spare = tls && send_buffer.is_none();
    let mut connected = None;
    if uses_spare && let Some(spare) = take_spare(&host, port) {
        match tokio::time::timeout(SPARE_ANSWER, upgrade(request.clone(), spare)).await {
            Ok(Ok(joined)) => connected = Some(joined),
            Ok(Err(refused @ WsError::Http(_))) => return Err(refused),
            Ok(Err(_)) | Err(_) => tracing::debug!("the spare connection was dead; dialing"),
        }
    }
    let connected = match connected {
        Some(connected) => connected,
        None => upgrade(request, open_conn(&host, port, tls, send_buffer).await?).await?,
    };
    crate::wake::notify_online();
    if uses_spare {
        keep_spare(host, port);
    }
    Ok(connected)
}

async fn upgrade(
    request: tokio_tungstenite::tungstenite::handshake::client::Request,
    conn: Conn,
) -> Result<(WsStream, tokio_tungstenite::tungstenite::http::HeaderMap), WsError> {
    let (socket, response) =
        tokio_tungstenite::client_async_with_config(request, conn.stream, Some(ws_config()))
            .await?;
    Ok((
        crate::socket::Connection {
            socket,
            progress: conn.progress,
        },
        response.headers().clone(),
    ))
}

struct Conn {
    stream: Stream,
    progress: crate::socket::Progress,
    local: SocketAddr,
    peer: SocketAddr,
    opened: SystemTime,
}

async fn open_conn(
    host: &str,
    port: u16,
    tls: bool,
    send_buffer: Option<u32>,
) -> Result<Conn, WsError> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await?.collect();
    let stream = race_connect(interleave_families(addrs), send_buffer)
        .await
        .map_err(|err| io::Error::new(err.kind(), format!("{host}:{port}: {err}")))?;
    let _ = stream.set_nodelay(true);
    let (local, peer) = (stream.local_addr()?, stream.peer_addr()?);
    let (stream, progress) = crate::socket::ProgressIo::new(stream);
    let stream = if tls {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| TlsError::InvalidDnsName)?;
        let connector = tokio_rustls::TlsConnector::from(tls_config());
        MaybeTlsStream::Rustls(connector.connect(name, stream).await?)
    } else {
        MaybeTlsStream::Plain(stream)
    };
    Ok(Conn {
        stream,
        progress,
        local,
        peer,
        opened: SystemTime::now(),
    })
}

#[cfg(feature = "mock-server")]
pub static TEST_ROOT: OnceLock<tokio_rustls::rustls::pki_types::CertificateDer<'static>> =
    OnceLock::new();

fn tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            #[allow(unused_mut)]
            let mut roots = RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            };
            #[cfg(feature = "mock-server")]
            roots.add_parsable_certificates(TEST_ROOT.get().cloned());
            Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

/// A connection for the next dial to upgrade, saving it the round trips of TCP and TLS. The task
/// that opened it owns it; `conn` is empty until it is open.
struct Spare {
    host: String,
    port: u16,
    conn: Mutex<Option<Conn>>,
    taken: Notify,
}

static SPARE: Mutex<Weak<Spare>> = Mutex::new(Weak::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn take_spare(host: &str, port: u16) -> Option<Conn> {
    let mut slot = lock(&SPARE);
    let spare = slot
        .upgrade()
        .filter(|spare| spare.host == host && spare.port == port)?;
    let mut conn = lock(&spare.conn).take()?;
    *slot = Weak::new();
    drop(slot);
    spare.taken.notify_one();

    let young = conn.opened.elapsed().is_ok_and(|age| age < SPARE_LIFE);
    let same_network = local_ip_towards(conn.peer).is_ok_and(|ip| ip == conn.local.ip());
    let mut byte = [0u8; 1];
    let silent = Pin::new(&mut conn.stream)
        .poll_read(
            &mut Context::from_waker(Waker::noop()),
            &mut ReadBuf::new(&mut byte),
        )
        .is_pending();
    (young && same_network && silent && !crate::wake::path_is_offline()).then_some(conn)
}

/// The address a new connection would leave from. Nothing is sent.
fn local_ip_towards(peer: SocketAddr) -> io::Result<IpAddr> {
    let any: IpAddr = if peer.is_ipv6() {
        Ipv6Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0))?;
    socket.connect(peer)?;
    Ok(socket.local_addr()?.ip())
}

fn keep_spare(host: String, port: u16) {
    if crate::wake::is_resting() || crate::wake::path_is_offline() {
        return;
    }
    let mut slot = lock(&SPARE);
    if slot
        .upgrade()
        .is_some_and(|spare| spare.host == host && spare.port == port)
    {
        return;
    }
    let spare = Arc::new(Spare {
        host,
        port,
        conn: Mutex::new(None),
        taken: Notify::new(),
    });
    *slot = Arc::downgrade(&spare);
    tokio::spawn(async move {
        let mut resumed = crate::wake::subscribe();
        let hold = async {
            let opening = open_spare(&spare.host, spare.port);
            if let Ok(Ok(conn)) = tokio::time::timeout(DIAL_DEADLINE, opening).await {
                *lock(&spare.conn) = Some(conn);
                tokio::time::sleep(SPARE_LIFE).await;
            }
        };
        tokio::select! {
            _ = hold => {}
            _ = spare.taken.notified() => {}
            _ = crate::wake::until_resting() => {}
            _ = resumed.recv() => {}
        }
    });
}

async fn open_spare(host: &str, port: u16) -> Result<Conn, WsError> {
    let mut conn = open_conn(host, port, true, None).await?;
    // Without a request the edge closes it after 14 s. Cloudflare answers this one by itself.
    let request = format!("HEAD /cdn-cgi/trace HTTP/1.1\r\nHost: {host}\r\n\r\n");
    conn.stream.write_all(request.as_bytes()).await?;
    conn.stream.flush().await?;
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        if conn.stream.read_buf(&mut answer).await? == 0 || answer.len() > 16 << 10 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
    }
    Ok(conn)
}

async fn open(addr: SocketAddr, send_buffer: Option<u32>) -> io::Result<TcpStream> {
    let socket = if addr.is_ipv6() {
        TcpSocket::new_v6()?
    } else {
        TcpSocket::new_v4()?
    };
    if let Some(bytes) = send_buffer {
        let _ = socket.set_send_buffer_size(bytes);
    }
    socket.connect(addr).await
}

async fn race_connect(
    mut queue: VecDeque<SocketAddr>,
    send_buffer: Option<u32>,
) -> io::Result<TcpStream> {
    let Some(first) = queue.pop_front() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no addresses resolved",
        ));
    };
    let mut pending = FuturesUnordered::new();
    pending.push(open(first, send_buffer));
    let stagger = tokio::time::sleep(STAGGER);
    tokio::pin!(stagger);

    loop {
        tokio::select! {
            res = pending.next(), if !pending.is_empty() => match res {
                Some(Ok(stream)) => return Ok(stream),
                Some(Err(err)) => {
                    match queue.pop_front() {
                        Some(addr) => {
                            pending.push(open(addr, send_buffer));
                            stagger.as_mut().reset(tokio::time::Instant::now() + STAGGER);
                        }
                        None if pending.is_empty() => return Err(err),
                        None => {}
                    }
                }
                None => unreachable!("guarded on !pending.is_empty()"),
            },
            _ = stagger.as_mut(), if !queue.is_empty() => {
                if let Some(addr) = queue.pop_front() {
                    pending.push(open(addr, send_buffer));
                }
                stagger.as_mut().reset(tokio::time::Instant::now() + STAGGER);
            }
        }
    }
}

fn interleave_families(addrs: Vec<SocketAddr>) -> VecDeque<SocketAddr> {
    let first_is_v6 = addrs.first().is_some_and(SocketAddr::is_ipv6);
    let (preferred, other): (Vec<_>, Vec<_>) =
        addrs.into_iter().partition(|a| a.is_ipv6() == first_is_v6);
    let mut out = VecDeque::with_capacity(preferred.len() + other.len());
    let (mut preferred, mut other) = (preferred.into_iter(), other.into_iter());
    loop {
        match (preferred.next(), other.next()) {
            (None, None) => break,
            (a, b) => {
                out.extend(a);
                out.extend(b);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[tokio::test]
    async fn stalled_upgrade_has_an_overall_deadline() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            accepted_tx.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        let mut dial = tokio::spawn(async move { connect_ws(&url).await });
        tokio::time::timeout(Duration::from_secs(5), accepted_rx)
            .await
            .unwrap()
            .unwrap();
        tokio::time::pause();
        let result = tokio::time::timeout(Duration::from_secs(21), &mut dial).await;
        server.abort();
        dial.abort();
        let err = result
            .expect("dial remained stuck after 21 seconds")
            .unwrap()
            .err()
            .expect("dial unexpectedly succeeded");
        assert!(matches!(err, WsError::Io(ref e) if e.kind() == io::ErrorKind::TimedOut));
    }

    #[test]
    fn interleaves_families_from_resolver_first_pick() {
        let ordered = interleave_families(vec![
            addr("[2001:db8::1]:443"),
            addr("[2001:db8::2]:443"),
            addr("192.0.2.1:443"),
            addr("192.0.2.2:443"),
            addr("192.0.2.3:443"),
        ]);
        let got: Vec<_> = ordered.into_iter().collect();
        assert_eq!(
            got,
            vec![
                addr("[2001:db8::1]:443"),
                addr("192.0.2.1:443"),
                addr("[2001:db8::2]:443"),
                addr("192.0.2.2:443"),
                addr("192.0.2.3:443"),
            ]
        );
    }

    #[test]
    fn single_family_passes_through() {
        let ordered = interleave_families(vec![addr("192.0.2.1:80"), addr("192.0.2.2:80")]);
        let got: Vec<_> = ordered.into_iter().collect();
        assert_eq!(got, vec![addr("192.0.2.1:80"), addr("192.0.2.2:80")]);
    }

    #[tokio::test]
    async fn blackholed_first_address_does_not_block_the_working_one() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let queue: VecDeque<SocketAddr> = vec![
            addr("192.0.2.1:9"),
            format!("127.0.0.1:{port}").parse().unwrap(),
        ]
        .into();
        let started = std::time::Instant::now();
        let stream = tokio::time::timeout(Duration::from_secs(5), race_connect(queue, None))
            .await
            .expect("raced connect hung on the blackholed address")
            .unwrap();
        assert_eq!(stream.peer_addr().unwrap().port(), port);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "raced connect took {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn all_failures_surface_the_last_error() {
        let a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (pa, pb) = (
            a.local_addr().unwrap().port(),
            b.local_addr().unwrap().port(),
        );
        drop((a, b));
        let queue: VecDeque<SocketAddr> = vec![
            format!("127.0.0.1:{pa}").parse().unwrap(),
            format!("127.0.0.1:{pb}").parse().unwrap(),
        ]
        .into();
        let err = tokio::time::timeout(Duration::from_secs(5), race_connect(queue, None))
            .await
            .expect("failed race must resolve promptly")
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
    }
}
