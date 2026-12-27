//! Joins a WebSocket to a plain connection.

use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
pub use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Something between two ends drops connections that stay quiet, often after a minute.
pub const PING_EVERY: Duration = Duration::from_secs(25);

/// Open a WebSocket on a pintu server. `server` is the address people use, like https://pintu.example.com.
pub async fn connect(server: &str, path: &str, headers: &[(&'static str, String)]) -> anyhow::Result<Ws> {
    let url = format!("ws{}{path}", server.strip_prefix("http").ok_or_else(|| anyhow::anyhow!("bad server address"))?);
    let mut req = url.into_client_request()?;
    for (k, v) in headers {
        req.headers_mut().insert(*k, HeaderValue::from_str(v)?);
    }
    let dial = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(req)).await;
    match dial {
        Err(_) => anyhow::bail!("{server} does not answer"),
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(WsError::Http(r))) => {
            let said = r.body().as_deref().and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok()).and_then(|v| v["error"].as_str().map(String::from));
            anyhow::bail!("{}", said.unwrap_or_else(|| format!("{server} answered {}", r.status())))
        }
        Ok(Err(e)) => anyhow::bail!("can't reach {server}: {e}"),
    }
}

/// Copy both ways until either side is done. Says why when the other side gave a reason.
pub async fn join<S>(ws: Ws, plain: S) -> Option<String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut tx, mut rx) = ws.split();
    let (mut r, mut w) = tokio::io::split(plain);
    let up = async {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match tokio::time::timeout(PING_EVERY, r.read(&mut buf)).await {
                Err(_) => tx.send(Message::Ping(Default::default())).await.ok()?,
                Ok(Ok(n)) if n > 0 => tx.send(Message::Binary(buf[..n].to_vec().into())).await.ok()?,
                _ => {
                    let _ = tx.send(Message::Close(None)).await;
                    return None::<String>;
                }
            }
        }
    };
    let down = async {
        while let Some(Ok(m)) = rx.next().await {
            match m {
                Message::Binary(b) => {
                    if w.write_all(&b).await.is_err() {
                        break;
                    }
                }
                Message::Close(c) => {
                    let _ = w.shutdown().await;
                    return c.map(|c| c.reason.to_string()).filter(|r| !r.is_empty());
                }
                _ => {}
            }
        }
        let _ = w.shutdown().await;
        None
    };
    tokio::select! { a = up => a, b = down => b }
}
