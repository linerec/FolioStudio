//! Message-oriented transport boundary, shared by the engine and its in-process tests.
use crate::frame::MAX_FRAME;
use std::{future::Future, io};
use tokio::sync::mpsc;

/// Each successful send delivers one complete binary message, in order.
pub trait Transport {
    /// Applies backpressure when the peer's input queue is full.
    fn send(&mut self, bytes: Vec<u8>) -> impl Future<Output = io::Result<()>> + Send;
    /// Returns the next message, or None when the peer has closed the transport.
    fn receive(&mut self) -> impl Future<Output = io::Result<Option<Vec<u8>>>> + Send;
}

/// One side of a bounded duplex channel.
pub struct MemoryTransport {
    writer: mpsc::Sender<Vec<u8>>,
    reader: mpsc::Receiver<Vec<u8>>,
}

impl MemoryTransport {
    /// Opens two endpoints, each with space for four pending frames.
    pub fn pair() -> (Self, Self) {
        let (a, b) = mpsc::channel(4);
        let (c, d) = mpsc::channel(4);
        (
            Self {
                writer: a,
                reader: d,
            },
            Self {
                writer: c,
                reader: b,
            },
        )
    }
}

impl Transport for MemoryTransport {
    async fn send(&mut self, bytes: Vec<u8>) -> io::Result<()> {
        if bytes.len() > MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "frame too large",
            ));
        }
        self.writer
            .send(bytes)
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    async fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.reader.recv().await)
    }
}
