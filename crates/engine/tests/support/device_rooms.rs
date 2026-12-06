//! A device room per device (route-only, like the edge's DO), all on one
//! local port: each device hosts its own room and clients are routed by path.
#![allow(clippy::result_large_err)]
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{
    Request as WsRequest, Response as WsResponse,
};
use zeron_rpc::{DeviceFrameHeader, decode_device_frame, encode_device_frame};

#[derive(Default)]
struct Rooms {
    hosts: HashMap<String, mpsc::UnboundedSender<Vec<u8>>>,
    clients: HashMap<(String, String), mpsc::UnboundedSender<Vec<u8>>>,
}

pub async fn device_rooms() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let rooms = Arc::new(Mutex::new(Rooms::default()));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let rooms = rooms.clone();
            tokio::spawn(async move {
                let mut uri = String::new();
                let Ok(ws) = tokio_tungstenite::accept_hdr_async(
                    stream,
                    |req: &WsRequest, res: WsResponse| {
                        uri = req.uri().to_string();
                        Ok(res)
                    },
                )
                .await
                else {
                    return;
                };
                let (path, query) = uri.split_once('?').unwrap_or((&uri, ""));
                let device = path
                    .trim_start_matches("/device/")
                    .trim_end_matches("/ws")
                    .to_string();
                let is_host = query.contains("role=host");
                let conn = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("connId="))
                    .unwrap_or("anon")
                    .to_string();
                // The dialing device, as the edge stamps it once its proof
                // checks out (this stand-in takes the dial's word).
                let caller = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("callerDevice="))
                    .map(str::to_owned);
                let (mut sink, mut incoming) = ws.split();
                let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
                {
                    let mut rooms = rooms.lock().unwrap();
                    if is_host {
                        rooms.hosts.insert(device.clone(), tx);
                    } else {
                        rooms.clients.insert((device.clone(), conn.clone()), tx);
                    }
                }
                let writer = tokio::spawn(async move {
                    while let Some(bytes) = rx.recv().await {
                        if sink.send(WsMessage::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                });
                while let Some(Ok(message)) = incoming.next().await {
                    let WsMessage::Binary(bytes) = message else {
                        continue;
                    };
                    let Ok((header, payload)) = decode_device_frame(&bytes) else {
                        break;
                    };
                    let rooms = rooms.lock().unwrap();
                    if is_host {
                        let Some(to) = header.to else { continue };
                        if let Some(client) = rooms.clients.get(&(device.clone(), to)) {
                            let stripped = DeviceFrameHeader::new(header.s, header.k);
                            let _ = client.send(encode_device_frame(&stripped, &payload).unwrap());
                        }
                    } else if let Some(host) = rooms.hosts.get(&device) {
                        let mut routed = DeviceFrameHeader::new(header.s, header.k);
                        routed.from = Some(conn.clone());
                        routed.from_device = caller.clone();
                        let _ = host.send(encode_device_frame(&routed, &payload).unwrap());
                    }
                }
                writer.abort();
            });
        }
    });
    url
}
