//! Engines view transport: relay a WebSocket to the host's VNC server.
//!
//! The browser runs noVNC, which expects a binary WebSocket carrying the
//! raw RFB protocol stream (the role websockify usually plays). We bridge
//! it to a TCP connection to the VNC server already running on this host.
//! The target is loopback only — hardcoded, never configurable — so spaph
//! can never be used as a relay to a LAN host; `check-arch` enforces the
//! literal below. Nothing here starts, stops or configures the VNC server.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Upgrade to the VNC relay WebSocket (`/api/v1/vnc/ws`, authenticated).
pub(super) async fn ws_vnc(ws: WebSocketUpgrade) -> Response {
    let port = spaph_app::vnc_port();
    ws.on_upgrade(move |socket| proxy(socket, port))
}

async fn proxy(mut socket: WebSocket, port: u16) {
    let mut tcp = match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(stream) => stream,
        Err(_) => return,
    };
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        tokio::select! {
            msg = socket.recv() => match msg {
                Some(Ok(Message::Binary(data))) => {
                    if tcp.write_all(&data).await.is_err() { break; }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            },
            n = tcp.read(&mut buf) => match n {
                Ok(0) => break,
                Ok(n) => {
                    if socket.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }
    let _ = tcp.shutdown().await;
    let _ = socket.send(Message::Close(None)).await;
}
