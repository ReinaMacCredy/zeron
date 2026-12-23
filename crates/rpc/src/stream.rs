//! RPC over a plain byte stream, such as the direct connection two devices hold: each frame after its length.

use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::{RpcClient, RpcService, serve_connection};

/// Files between two devices over a direct connection. Hosts from before 2026-12-23 answer only
/// [`crate::methods::UPLOAD_CHUNK`] and its commit on it, and any method they don't know as unknown.
pub const DIRECT_UPLOADS: &str = "uploads/1";

/// Above the biggest answer there is, a workspace file of 8 MiB in base64. Before 2026-12-23 it was 1 MiB,
/// but no device asked for more than a small answer this way then.
const MAX_FRAME_BYTES: usize = 16 << 20;

async fn pump<S>(io: S, mut out: mpsc::Receiver<String>, inbound: mpsc::Sender<String>)
where
    S: AsyncRead + AsyncWrite,
{
    let (mut reader, mut writer) = tokio::io::split(io);
    let write = async {
        while let Some(text) = out.recv().await {
            let mut frame = Vec::with_capacity(4 + text.len());
            frame.extend_from_slice(&(text.len() as u32).to_be_bytes());
            frame.extend_from_slice(text.as_bytes());
            if writer.write_all(&frame).await.is_err() || writer.flush().await.is_err() {
                return;
            }
        }
    };
    let read = async {
        while let Ok(len) = reader.read_u32().await {
            if len as usize > MAX_FRAME_BYTES {
                return;
            }
            let mut frame = vec![0; len as usize];
            if reader.read_exact(&mut frame).await.is_err() {
                return;
            }
            let Ok(text) = String::from_utf8(frame) else {
                return;
            };
            if inbound.send(text).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        _ = write => {}
        _ = read => {}
    }
}

pub fn stream_client<S>(io: S) -> RpcClient
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (out_tx, out_rx) = mpsc::channel(64);
    let (in_tx, in_rx) = mpsc::channel(64);
    tokio::spawn(pump(io, out_rx, in_tx));
    RpcClient::new(out_tx, in_rx)
}

pub async fn serve_stream<S>(service: Arc<dyn RpcService>, io: S)
where
    S: AsyncRead + AsyncWrite,
{
    let (out_tx, out_rx) = mpsc::channel(64);
    let (in_tx, in_rx) = mpsc::channel(64);
    tokio::select! {
        _ = pump(io, out_rx, in_tx) => {}
        _ = serve_connection(service, out_tx, in_rx) => {}
    }
}
