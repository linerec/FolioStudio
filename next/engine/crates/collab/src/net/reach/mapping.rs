//! One owner per shared listening port. A caller can release only its own
//! finite lease. Neither a router URL nor a lease token comes from UI input.
use super::{
    discovery::Routers,
    firewall::Consent,
    gateway::{Gateway, Lease},
    system::{self, Network},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    num::NonZeroU16,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    UpnpIgd,
    NatPmp,
    Pcp,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub protocol: Protocol,
    pub internal_port: NonZeroU16,
    pub external_port: NonZeroU16,
    pub seconds: u32,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Open { request: Request, consent: Consent },
    Renew,
    Close,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    pub protocol: Protocol,
    pub internal_port: u16,
    pub external_port: u16,
    pub external_ip: Option<IpAddr>,
    pub seconds: u32,
}
struct Active {
    request: Request,
    lease: Lease,
    until: Instant,
    route: (Ipv4Addr, Ipv4Addr, String),
}
impl Active {
    fn info(&self) -> Mapping {
        Mapping {
            protocol: self.request.protocol,
            internal_port: self.lease.internal_port,
            external_port: self.lease.external_port,
            external_ip: self.lease.external_ip,
            seconds: self.lease.seconds,
        }
    }
}
#[derive(Default)]
pub struct PortMaps {
    active: Option<Active>,
}
/// collab.net.portMap. C4 keeps this handle for the lifespan of the space.
pub fn port_map(owner: &mut PortMaps, operation: Operation) -> io::Result<Option<Mapping>> {
    if matches!(
        operation,
        Operation::Open {
            consent: Consent::NotConfirmed,
            ..
        }
    ) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if matches!(operation, Operation::Close) && owner.active.is_none() {
        return Ok(None);
    }
    let network = system::snapshot()?;
    owner.apply(&network, operation, |protocol| {
        let routers = Routers::read(&network);
        match protocol {
            Protocol::UpnpIgd => routers.igd,
            Protocol::NatPmp => routers.nat_pmp,
            Protocol::Pcp => routers.pcp,
        }
        .ok_or(io::ErrorKind::NotFound.into())
    })
}
impl PortMaps {
    fn apply(
        &mut self,
        n: &Network,
        operation: Operation,
        discover: impl FnOnce(Protocol) -> io::Result<Gateway>,
    ) -> io::Result<Option<Mapping>> {
        if self
            .active
            .as_ref()
            .is_some_and(|a| Instant::now() >= a.until)
        {
            self.active = None;
        }
        if self.active.is_none() && matches!(operation, Operation::Close) {
            return Ok(None);
        }
        let route = n
            .gateway
            .zip(n.gateway_source)
            .zip(n.interface.clone())
            .map(|((a, b), c)| (a, b, c))
            .ok_or(io::ErrorKind::NotConnected)?;
        if self.active.as_ref().is_some_and(|a| a.route != route) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        match operation {
            Operation::Open { request, consent } => {
                if consent != Consent::UserConfirmed {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                if !(1..=86400).contains(&request.seconds) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                if let Some(a) = &self.active {
                    if a.request == request {
                        return Ok(Some(a.info()));
                    }
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let gateway = discover(request.protocol)?;
                let lease = gateway.map_tcp(
                    request.internal_port.get(),
                    request.external_port.get(),
                    request.seconds,
                )?;
                let until = Instant::now() + Duration::from_secs(lease.seconds.into());
                self.active = Some(Active {
                    request,
                    lease,
                    until,
                    route,
                });
            }
            Operation::Renew => {
                let a = self.active.as_mut().ok_or(io::ErrorKind::NotFound)?;
                let renewed = a.lease.request(a.request.seconds)?;
                a.until = Instant::now() + Duration::from_secs(renewed.seconds.into());
                a.lease = renewed;
            }
            Operation::Close => {
                if let Some(a) = &self.active {
                    a.lease.release()?;
                }
                self.active = None;
            }
        }
        Ok(self.active.as_ref().map(Active::info))
    }
}
impl Drop for PortMaps {
    fn drop(&mut self) {
        // Explicit Close reports a failure and permits retry. An interrupted
        // process or a changed route leaves only a time-limited router entry.
        if self.active.is_some() {
            let _ = port_map(self, Operation::Close);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    #[test]
    fn consent_retry_renew_and_close_are_scoped_to_one_route() {
        let mut maps = PortMaps::default();
        let request = Request {
            protocol: Protocol::NatPmp,
            internal_port: 48001.try_into().unwrap(),
            external_port: 48002.try_into().unwrap(),
            seconds: 600,
        };
        assert_eq!(
            port_map(
                &mut maps,
                Operation::Open {
                    request,
                    consent: Consent::NotConfirmed
                }
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::PermissionDenied
        );
        let local = Ipv4Addr::LOCALHOST;
        let n = Network {
            gateway: Some(local),
            gateway_source: Some(local),
            interface: Some("test".into()),
            ..Default::default()
        };
        let sock = UdpSocket::bind((local, 0)).unwrap();
        let addr = sock.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for life in [600u32, 600, 0] {
                let mut b = [0; 12];
                let (len, peer) = sock.recv_from(&mut b).unwrap();
                assert_eq!(len, 12);
                assert_eq!(b[8..], life.to_be_bytes());
                let mut reply = vec![0, 130, 0, 0, 0, 0, 0, 1];
                reply.extend(&b[4..]);
                sock.send_to(&reply, peer).unwrap();
            }
        });
        let g = Gateway {
            service: super::super::gateway::Service::NatPmp {
                gateway: addr,
                local: local.into(),
            },
            external: None,
        };
        let open = || Operation::Open {
            request,
            consent: Consent::UserConfirmed,
        };
        let info = maps.apply(&n, open(), |_| Ok(g)).unwrap();
        assert_eq!(maps.apply(&n, open(), |_| panic!()).unwrap(), info);
        let changed = Network {
            interface: Some("other".into()),
            ..n.clone()
        };
        assert!(
            maps.apply(&changed, Operation::Close, |_| panic!())
                .is_err()
        );
        assert_eq!(
            maps.apply(&n, Operation::Renew, |_| panic!()).unwrap(),
            info
        );
        assert_eq!(
            maps.apply(&n, Operation::Close, |_| panic!()).unwrap(),
            None
        );
        assert_eq!(
            maps.apply(&n, Operation::Close, |_| panic!()).unwrap(),
            None
        );
        server.join().unwrap();
    }
}
