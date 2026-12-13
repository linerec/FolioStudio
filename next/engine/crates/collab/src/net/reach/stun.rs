//! RFC 8489 binding transaction. A reply is accepted only from the connected peer
//! with the original transaction ID. Neither the mapped port nor STUN success
//! establishes TCP reachability.
use super::{invalid, random, udp};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

pub fn binding(local: IpAddr, server: SocketAddr) -> io::Result<IpAddr> {
    let socket = udp(local, server)?;
    let mut request = [0u8; 20];
    request[1] = 1;
    request[4..8].copy_from_slice(&COOKIE);
    request[8..].copy_from_slice(&random::<12>()?);
    socket.send(&request)?;
    let mut buffer = [0u8; 2049];
    let len = socket.recv(&mut buffer)?;
    if len > 2048 {
        return Err(invalid());
    }
    mapped(&request, &buffer[..len])
}
fn mapped(request: &[u8; 20], response: &[u8]) -> io::Result<IpAddr> {
    if response.len() < 20
        || response[..2] != [1, 1]
        || response[4..20] != request[4..]
        || usize::from(u16::from_be_bytes([response[2], response[3]])) != response.len() - 20
    {
        return Err(invalid());
    }
    let mut attrs = &response[20..];
    let mut address = None;
    while !attrs.is_empty() {
        let header = attrs.get(..4).ok_or_else(invalid)?;
        let kind = u16::from_be_bytes([header[0], header[1]]);
        let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let value = attrs.get(4..4 + len).ok_or_else(invalid)?;
        attrs = attrs
            .get(4 + len.next_multiple_of(4)..)
            .ok_or_else(invalid)?;
        if kind != 0x20 && kind != 1 {
            continue;
        }
        if value.len() < 4 || value[0] != 0 {
            return Err(invalid());
        }
        let mut bytes = value[4..].to_vec();
        if kind == 0x20 {
            for (b, mask) in bytes.iter_mut().zip(&request[4..]) {
                *b ^= mask;
            }
        }
        let ip = match value[1] {
            1 => IpAddr::V4(Ipv4Addr::from(
                <[u8; 4]>::try_from(bytes).map_err(|_| invalid())?,
            )),
            2 => IpAddr::V6(Ipv6Addr::from(
                <[u8; 16]>::try_from(bytes).map_err(|_| invalid())?,
            )),
            _ => return Err(invalid()),
        };
        if kind == 0x20 || address.is_none() {
            address = Some(ip);
        }
    }
    address.ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    #[test]
    fn fake_stun_returns_transaction_bound_ipv4_and_ipv6() {
        let server = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let dest = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for ip in [vec![100, 64, 2, 1], Ipv6Addr::LOCALHOST.octets().to_vec()] {
                let mut req = [0; 20];
                let (n, from) = server.recv_from(&mut req).unwrap();
                assert_eq!(n, 20);
                let mut reply = req.to_vec();
                reply[0] = 1;
                reply[3] = 8 + ip.len() as u8;
                reply.extend([
                    0,
                    32,
                    0,
                    4 + ip.len() as u8,
                    0,
                    if ip.len() == 4 { 1 } else { 2 },
                    0,
                    0,
                ]);
                reply.extend(ip.iter().zip(&req[4..]).map(|(b, k)| b ^ k));
                server.send_to(&reply, from).unwrap();
                req[8] ^= 1;
                assert!(mapped(&req, &reply).is_err());
            }
        });
        assert_eq!(
            binding(dest.ip(), dest).unwrap(),
            IpAddr::from([100, 64, 2, 1])
        );
        assert_eq!(
            binding(dest.ip(), dest).unwrap(),
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        );
        worker.join().unwrap();
    }
}
