//! A reverse probe has one expected relay peer and expires after its exchange.
//! A manual check exposes only a fixed reply, independently of authentication.
use super::{http::Client, random};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    num::NonZeroU16,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub const PRESENCE_REQUEST: &[u8] = b"FOLIO-PRESENCE/1\n";
const PRESENT: &[u8] = b"FOLIO-PRESENT/1\n";

struct Expected {
    ip: IpAddr,
    token: [u8; 32],
    delivered: Arc<AtomicBool>,
    until: Instant,
}
#[derive(Default)]
pub struct Callbacks {
    expected: Mutex<Vec<Expected>>,
}
impl Callbacks {
    /// Invoke before handing the connection to the collaboration protocol.
    pub fn answer(&self, stream: &mut TcpStream) -> io::Result<bool> {
        let ip = stream.peer_addr()?.ip().to_canonical();
        let mut list = self.expected.lock().unwrap();
        list.retain(|p| p.until > Instant::now());
        let Some(i) = list.iter().position(|p| p.ip == ip) else {
            return Ok(false);
        };
        let expected = list.swap_remove(i);
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        stream.write_all(&expected.token)?;
        expected.delivered.store(true, Ordering::Release);
        Ok(true)
    }
    pub fn probe(
        &self,
        client: &Client,
        relay: &str,
        local: IpAddr,
        port: NonZeroU16,
    ) -> io::Result<bool> {
        #[derive(Deserialize)]
        struct Reply {
            reachable: bool,
        }
        let token = random::<32>()?;
        let delivered = Arc::new(AtomicBool::new(false));
        let body = serde_json::to_vec(&serde_json::json!({"port":port,"challenge":token}))?;
        let result = client.with_peer(
            &format!("{}/probe", relay.trim_end_matches('/')),
            "POST",
            Some(&body),
            Some(local.is_ipv6()),
            &mut |source, addr| {
                check_source(source, local)?;
                let mut list = self.expected.lock().unwrap();
                let ip = addr.ip().to_canonical();
                list.retain(|p| p.until > Instant::now());
                if list.len() >= 2 || list.iter().any(|p| p.ip == ip) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                list.push(Expected {
                    ip,
                    token,
                    delivered: delivered.clone(),
                    until: Instant::now() + Duration::from_secs(6),
                });
                Ok(())
            },
        );
        let mut list = self.expected.lock().unwrap();
        list.retain(|p| p.token != token);
        drop(list);
        Ok(serde_json::from_slice::<Reply>(&result?)?.reachable
            && delivered.load(Ordering::Acquire))
    }
}
fn check_source(source: SocketAddr, expected: IpAddr) -> io::Result<()> {
    if source.ip().to_canonical() == expected {
        Ok(())
    } else {
        Err(io::ErrorKind::AddrNotAvailable.into())
    }
}
pub fn whoami(client: &Client, relay: &str, local: IpAddr) -> io::Result<IpAddr> {
    #[derive(Deserialize)]
    struct Reply {
        ip: IpAddr,
    }
    let v6 = local.is_ipv6();
    let bytes = client.with_peer(
        &format!("{}/whoami", relay.trim_end_matches('/')),
        "GET",
        None,
        Some(v6),
        &mut |source, _| check_source(source, local),
    )?;
    let ip = serde_json::from_slice::<Reply>(&bytes)?.ip.to_canonical();
    if ip.is_ipv6() != v6 {
        return Err(super::invalid());
    }
    Ok(ip)
}

pub struct Presence {
    since: Instant,
    counts: HashMap<IpAddr, u8>,
    total: u16,
}
impl Default for Presence {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            counts: HashMap::new(),
            total: 0,
        }
    }
}
impl Presence {
    /// The caller has already consumed the fixed preface on an open space.
    pub fn reply(&mut self, peer: IpAddr, request: &[u8]) -> Option<&'static [u8]> {
        if request != PRESENCE_REQUEST {
            return None;
        }
        if self.since.elapsed() >= Duration::from_secs(60) {
            *self = Self::default();
        }
        if self.total >= 120 {
            return None;
        }
        let count = self.counts.entry(peer.to_canonical()).or_default();
        if *count >= 3 {
            return None;
        }
        *count += 1;
        self.total += 1;
        Some(PRESENT)
    }
}
/// A participant invokes this on one explicitly entered address from another network.
pub fn check_presence(destination: SocketAddr) -> io::Result<bool> {
    let mut s = TcpStream::connect_timeout(&destination, Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(PRESENCE_REQUEST)?;
    let mut reply = [0; PRESENT.len()];
    s.read_exact(&mut reply)?;
    Ok(reply == PRESENT)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn participant_checks_an_open_space_without_credentials() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let serve = std::thread::spawn(move || {
            let (mut stream, peer) = listener.accept().unwrap();
            let mut request = [0u8; PRESENCE_REQUEST.len()];
            stream.read_exact(&mut request).unwrap();
            stream
                .write_all(Presence::default().reply(peer.ip(), &request).unwrap())
                .unwrap();
        });
        assert!(check_presence(addr).unwrap());
        serve.join().unwrap();
    }
    #[test]
    fn presence_is_constant_and_rate_limited() {
        let mut p = Presence::default();
        let ip = IpAddr::from([127, 0, 0, 1]);
        assert_eq!(p.reply(ip, b"name?"), None);
        for _ in 0..3 {
            assert_eq!(p.reply(ip, PRESENCE_REQUEST), Some(PRESENT));
        }
        assert_eq!(p.reply(ip, PRESENCE_REQUEST), None);
    }
}
