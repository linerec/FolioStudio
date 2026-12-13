//! Bounded binary WebSocket transport. The relay supplies an accepted TLS stream.
mod io;
use self::io::{Socket, upgrade};
use crate::{frame::MAX_FRAME, transport::Transport};
use std::{future::poll_fn, io as stdio, task::Poll};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::{
    self as ws,
    client::IntoClientRequest,
    handshake::{
        client::ClientHandshake,
        server::{NoCallback, ServerHandshake},
    },
    protocol::WebSocketConfig,
};

/// A single binary WebSocket. Reads are cancellation safe; complete each write or close the connection.
pub struct WebSocket<S>(ws::WebSocket<Socket<S>>);

fn config() -> Option<WebSocketConfig> {
    Some(
        WebSocketConfig::default()
            .read_buffer_size(4096)
            .write_buffer_size(4096)
            .max_write_buffer_size(MAX_FRAME + 8192)
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME)),
    )
}

impl<S: AsyncRead + AsyncWrite + Unpin> WebSocket<S> {
    /// Performs the server-side HTTP upgrade on a stream supplied by the TLS listener.
    pub async fn accept(stream: S) -> stdio::Result<Self> {
        Ok(Self(
            upgrade(ServerHandshake::start(
                Socket::new(stream),
                NoCallback,
                config(),
            ))
            .await?,
        ))
    }
    pub(crate) async fn client(stream: S, uri: &str) -> stdio::Result<Self> {
        let req = uri.into_client_request().map_err(stdio::Error::other)?;
        let start = ClientHandshake::start(Socket::new(stream), req, config())
            .map_err(stdio::Error::other)?;
        Ok(Self(upgrade(start).await?.0))
    }

    async fn poll_codec<T>(
        &mut self,
        mut operation: impl FnMut(&mut ws::WebSocket<Socket<S>>) -> ws::Result<T>,
    ) -> stdio::Result<T> {
        poll_fn(|cx| {
            self.0.get_mut().waker.clone_from(cx.waker());
            match operation(&mut self.0) {
                Err(ws::Error::Io(e)) if e.kind() == stdio::ErrorKind::WouldBlock => Poll::Pending,
                Err(e) => Poll::Ready(Err(stdio::Error::other(e))),
                Ok(v) => Poll::Ready(Ok(v)),
            }
        })
        .await
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Transport for WebSocket<S> {
    async fn send(&mut self, bytes: Vec<u8>) -> stdio::Result<()> {
        if bytes.len() > MAX_FRAME {
            return Err(stdio::ErrorKind::InvalidInput.into());
        }
        // On WouldBlock tungstenite owns the queued frame; retry only the flush.
        let mut msg = Some(ws::Message::Binary(bytes.into()));
        self.poll_codec(|socket| {
            if let Some(frame) = msg.take() {
                socket.write(frame)?;
            }
            socket.flush()
        })
        .await
    }
    async fn receive(&mut self) -> stdio::Result<Option<Vec<u8>>> {
        loop {
            match self.poll_codec(|socket| socket.read()).await? {
                ws::Message::Binary(b) => return Ok(Some(b.to_vec())),
                ws::Message::Close(_) => {
                    self.poll_codec(|socket| socket.flush()).await.ok();
                    return Ok(None);
                }
                ws::Message::Ping(_) | ws::Message::Pong(_) => continue,
                _ => return Err(stdio::ErrorKind::InvalidData.into()),
            }
        }
    }
}
