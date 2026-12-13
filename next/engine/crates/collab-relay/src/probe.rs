//! Direct-connection reachability checks. These functions use the kernel's peer
//! address. A reverse proxy requires a separate authenticated peer-address adapter.
use crate::admission::Admission;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

/// Returns the remote address of this accepted connection.
pub fn whoami(connection: &TcpStream) -> io::Result<IpAddr> {
    Ok(connection.peer_addr()?.ip().to_canonical())
}

/// Reverse probes share per-IP limits and a global concurrency ceiling.
pub struct Probes {
    gate: Mutex<Admission>,
    slots: Semaphore,
}
impl Default for Probes {
    fn default() -> Self {
        Self {
            gate: Mutex::new(Admission::default()),
            slots: Semaphore::new(32),
        }
    }
}

impl Probes {
    /// Checks that the listener at the requester's own IP returns its single-use,
    /// client-generated 32-byte challenge. A probe writes no client data to that port.
    /// Use only with a directly accepted socket. No forwarded header is consulted.
    pub async fn check(
        &self,
        request: &TcpStream,
        port: u16,
        challenge: &[u8; 32],
    ) -> io::Result<bool> {
        self.check_peer(whoami(request)?, port, challenge).await
    }

    pub(crate) async fn check_peer(
        &self,
        peer: IpAddr,
        port: u16,
        challenge: &[u8; 32],
    ) -> io::Result<bool> {
        if port == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if !self.gate.lock().expect("probe gate").probe(peer) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let _slot = self
            .slots
            .try_acquire()
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        let target = SocketAddr::new(peer, port);
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut socket = TcpStream::connect(target).await?;
            let mut reply = [0u8; 32];
            socket.read_exact(&mut reply).await?;
            Ok(reply == *challenge)
        })
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
    }
}
