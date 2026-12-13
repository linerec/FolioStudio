//! Default-router services. Discovery is read-only. Only an explicit mapping
//! request can allocate a TCP lease; its reply carries the information for release.
use super::{invalid, random, udp};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

pub mod igd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Service {
    NatPmp { gateway: SocketAddr, local: IpAddr },
    Pcp { gateway: SocketAddr, local: IpAddr },
    Igd(igd::Service),
}

#[derive(Debug, Clone)]
pub struct Gateway {
    pub service: Service,
    pub external: Option<IpAddr>,
}

#[derive(Debug, Clone)]
pub struct Lease {
    service: Service,
    pub internal_port: u16,
    pub external_port: u16,
    pub external_ip: Option<IpAddr>,
    pub seconds: u32,
    nonce: [u8; 12],
}

fn exchange(gateway: SocketAddr, local: IpAddr, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let socket = udp(local, gateway)?;
    socket.send(bytes)?;
    let mut buf = [0; 1101];
    let len = socket.recv(&mut buf)?;
    if len > 1100 {
        return Err(invalid());
    }
    Ok(buf[..len].to_vec())
}

fn address(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped().octets(),
        IpAddr::V6(ip) => ip.octets(),
    }
}

fn pcp_request(op: u8, local: IpAddr, seconds: u32) -> Vec<u8> {
    let mut data = vec![2, op, 0, 0];
    data.extend(seconds.to_be_bytes());
    data.extend(address(local));
    data
}
fn validate_pcp(reply: &[u8], op: u8) -> io::Result<()> {
    if reply.len() < 24 || reply.len() % 4 != 0 || reply[..2] != [2, 128 | op] || reply[3] != 0 {
        return Err(invalid());
    }
    Ok(())
}

pub fn discover_nat_pmp(local: IpAddr, gateway: SocketAddr) -> io::Result<Gateway> {
    let reply = exchange(gateway, local, &[0, 0])?;
    if reply.len() != 12 || reply[..4] != [0, 128, 0, 0] {
        return Err(invalid());
    }
    Ok(Gateway {
        service: Service::NatPmp { local, gateway },
        external: Some(Ipv4Addr::new(reply[8], reply[9], reply[10], reply[11]).into()),
    })
}
/// ANNOUNCE cannot disclose a public address. A MAP with lifetime zero is a
/// deletion and must never be substituted for this query.
pub fn discover_pcp(local: IpAddr, gateway: SocketAddr) -> io::Result<Gateway> {
    let reply = exchange(gateway, local, &pcp_request(0, local, 0))?;
    validate_pcp(&reply, 0)?;
    Ok(Gateway {
        service: Service::Pcp { local, gateway },
        external: None,
    })
}

impl Gateway {
    pub(super) fn map_tcp(&self, internal: u16, external: u16, seconds: u32) -> io::Result<Lease> {
        if internal == 0 || external == 0 || !(1..=86400).contains(&seconds) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let lease = Lease {
            service: self.service.clone(),
            internal_port: internal,
            external_port: external,
            external_ip: self.external,
            seconds,
            nonce: random()?,
        };
        lease.request(seconds)
    }
}
impl Lease {
    pub(super) fn release(&self) -> io::Result<()> {
        self.request(0).map(|_| ())
    }
    pub(super) fn request(&self, seconds: u32) -> io::Result<Self> {
        let mut lease = self.clone();
        match &self.service {
            Service::Igd(s) => {
                s.map(self.internal_port, self.external_port, seconds, &self.nonce)?;
                lease.seconds = seconds;
            }
            Service::NatPmp { gateway, local } => {
                let mut data = vec![0, 2, 0, 0];
                data.extend(self.internal_port.to_be_bytes());
                data.extend(self.external_port.to_be_bytes());
                data.extend(seconds.to_be_bytes());
                let r = exchange(*gateway, *local, &data)?;
                if r.len() != 16 || r[..4] != [0, 130, 0, 0] || r[8..10] != data[4..6] {
                    return Err(invalid());
                }
                lease.external_port = u16::from_be_bytes([r[10], r[11]]);
                lease.seconds = u32::from_be_bytes(r[12..16].try_into().unwrap());
            }
            Service::Pcp { gateway, local } => {
                let mut data = pcp_request(1, *local, seconds);
                data.extend(self.nonce);
                data.extend([6, 0, 0, 0]);
                data.extend(self.internal_port.to_be_bytes());
                data.extend(self.external_port.to_be_bytes());
                data.extend(self.external_ip.map(address).unwrap_or([0; 16]));
                let r = exchange(*gateway, *local, &data)?;
                validate_pcp(&r, 1)?;
                if r.len() < 60 || r[24..42] != data[24..42] {
                    return Err(invalid());
                }
                lease.seconds = u32::from_be_bytes(r[4..8].try_into().unwrap());
                lease.external_port = u16::from_be_bytes([r[42], r[43]]);
                lease.external_ip = Some(
                    IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&r[44..60]).unwrap()))
                        .to_canonical(),
                );
            }
        }
        if (seconds == 0) != (lease.seconds == 0) || (seconds > 0 && lease.external_port == 0) {
            return Err(invalid());
        }
        Ok(lease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    #[test]
    fn fake_routers_discovery_allocation_and_release() {
        for pcp in [false, true] {
            let sock = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
            let endpoint = sock.local_addr().unwrap();
            let host = std::thread::spawn(move || {
                let mut nonce = Vec::new();
                for step in 0..3 {
                    let mut b = [0; 100];
                    let (n, from) = sock.recv_from(&mut b).unwrap();
                    let mut r = if pcp {
                        let mut r = b[..n].to_vec();
                        r[1] |= 128;
                        r[8..24].fill(0);
                        if step == 0 {
                            assert_eq!(n, 24);
                            assert_eq!(b[1], 0);
                        } else {
                            assert_eq!(n, 60);
                            assert_eq!(b[1], 1);
                            assert_eq!(b[36], 6);
                            if step == 1 {
                                nonce = b[24..36].to_vec();
                            } else {
                                assert_eq!(&b[24..36], nonce);
                                assert_eq!(&b[4..8], [0; 4]);
                            }
                            r[42..44].copy_from_slice(&51001u16.to_be_bytes());
                            r[44..60]
                                .copy_from_slice(&address(Ipv4Addr::new(100, 64, 1, 2).into()));
                        }
                        r
                    } else if step == 0 {
                        assert_eq!(&b[..n], [0, 0]);
                        vec![0, 128, 0, 0, 0, 0, 0, 1, 100, 64, 1, 2]
                    } else {
                        assert_eq!(&b[..2], [0, 2]);
                        let mut r = vec![0, 130, 0, 0, 0, 0, 0, 1];
                        r.extend(&b[4..6]);
                        r.extend(51001u16.to_be_bytes());
                        r.extend(&b[8..12]);
                        if step == 2 {
                            assert_eq!(&b[6..8], 51001u16.to_be_bytes());
                            assert_eq!(&b[8..12], [0; 4]);
                        }
                        r
                    };
                    sock.send_to(&r, from).unwrap();
                    r.clear();
                }
            });
            let g = if pcp {
                discover_pcp(endpoint.ip(), endpoint)
            } else {
                discover_nat_pmp(endpoint.ip(), endpoint)
            }
            .unwrap();
            assert_eq!(g.external.is_none(), pcp);
            let lease = g.map_tcp(47100, 47100, 600).unwrap();
            assert_eq!(lease.external_port, 51001);
            lease.release().unwrap();
            host.join().unwrap();
        }
    }
}
