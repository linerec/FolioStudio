//! Drives tungstenite's resumable I/O against a Tokio stream without a blocking thread.
use std::{
    future::poll_fn,
    io::{self, Read, Write},
    pin::Pin,
    task::{Context, Poll, Waker},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::tungstenite::{
    HandshakeError,
    handshake::{HandshakeRole, MidHandshake},
};

pub(super) struct Socket<S> {
    stream: S,
    pub(super) waker: Waker,
}

impl<S> Socket<S> {
    pub(super) fn new(stream: S) -> Self {
        Self {
            stream,
            waker: Waker::noop().clone(),
        }
    }
}

fn ready<T>(result: Poll<io::Result<T>>) -> io::Result<T> {
    match result {
        Poll::Ready(r) => r,
        Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
    }
}

impl<S: AsyncRead + Unpin> Read for Socket<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut buf = ReadBuf::new(out);
        ready(
            Pin::new(&mut self.stream).poll_read(&mut Context::from_waker(&self.waker), &mut buf),
        )?;
        Ok(buf.filled().len())
    }
}
impl<S: AsyncWrite + Unpin> Write for Socket<S> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        ready(Pin::new(&mut self.stream).poll_write(&mut Context::from_waker(&self.waker), bytes))
    }
    fn flush(&mut self) -> io::Result<()> {
        ready(Pin::new(&mut self.stream).poll_flush(&mut Context::from_waker(&self.waker)))
    }
}

pub(super) async fn upgrade<S, R>(start: MidHandshake<R>) -> io::Result<R::FinalResult>
where
    S: AsyncRead + AsyncWrite + Unpin,
    R: HandshakeRole<InternalStream = Socket<S>>,
{
    let mut next = Some(start);
    poll_fn(|cx| {
        let mut step = next.take().expect("unfinished WebSocket handshake");
        step.get_mut().get_mut().waker.clone_from(cx.waker());
        match step.handshake() {
            Ok(ws) => Poll::Ready(Ok(ws)),
            Err(HandshakeError::Interrupted(step)) => {
                next = Some(step);
                Poll::Pending
            }
            Err(HandshakeError::Failure(e)) => Poll::Ready(Err(io::Error::other(e))),
        }
    })
    .await
}
