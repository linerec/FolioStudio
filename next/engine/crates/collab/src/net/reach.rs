//! Engine-side diagnostics for a self-hosted collaboration space.
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;
pub mod catalog;
pub mod diagnose;
pub mod discovery;
pub mod result;
pub mod status;
pub mod witness;
pub use diagnose::test;
pub use firewall::firewall_allow;
pub mod firewall;
pub mod gateway;
pub mod http;
pub mod mapping;
pub mod monitor;
pub use mapping::port_map;
pub mod stun;
pub mod system;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("secure randomness unavailable"))?;
    Ok(bytes)
}

// Binding a particular interface also keeps loopback tests on that interface.
fn udp(local: IpAddr, remote: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(SocketAddr::new(local, 0))?;
    socket.connect(remote)?;
    socket.set_read_timeout(Some(Duration::from_millis(850)))?;
    socket.set_write_timeout(Some(Duration::from_millis(850)))?;
    Ok(socket)
}
