use super::{
    discovery::Routers,
    firewall,
    http::Client,
    result::{self, Level, PathResult, ResultData},
    stun, system,
    witness::{self, Callbacks},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, SocketAddr, TcpListener},
    num::NonZeroU16,
    path::Path,
    thread,
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Options {
    pub port: NonZeroU16,
    pub external_port: Option<NonZeroU16>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            port: NonZeroU16::new(47100).unwrap(),
            external_port: None,
        }
    }
}
/// Supplied by trusted engine configuration, separately from command arguments.
#[derive(Clone, Default)]
pub struct Witnesses {
    pub relay: Option<String>,
    pub stun_v4: Option<SocketAddr>,
    pub stun_v6: Option<SocketAddr>,
}

pub(crate) fn inspect_path(
    client: &Client,
    w: &Witnesses,
    local: IpAddr,
    port: NonZeroU16,
    bound: io::Result<()>,
    progress: &dyn Fn(&'static str),
    probe: impl FnOnce(&str, NonZeroU16) -> io::Result<bool>,
) -> PathResult {
    let mut path = PathResult {
        local,
        listening: bound.is_ok(),
        port_in_use: bound
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::AddrInUse),
        observed: None,
        inbound: None,
    };
    if !path.listening {
        return path;
    }
    let v6 = local.is_ipv6();
    progress("observed");
    path.observed = w
        .relay
        .as_ref()
        .and_then(|r| witness::whoami(client, r, local).ok())
        .or_else(|| {
            if v6 { w.stun_v6 } else { w.stun_v4 }
                .and_then(|server| stun::binding(local, server).ok())
        });
    progress("inbound");
    path.inbound = w.relay.as_ref().and_then(|r| probe(r, port).ok());
    path
}

fn bind(local: IpAddr, port: NonZeroU16) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(SocketAddr::new(local, port.get()))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}
fn temporary(
    client: &Client,
    w: &Witnesses,
    local: IpAddr,
    listener: io::Result<TcpListener>,
    external: NonZeroU16,
    progress: &dyn Fn(&'static str),
) -> PathResult {
    let bound = listener
        .as_ref()
        .map(|_| ())
        .map_err(|e| io::Error::from(e.kind()));
    inspect_path(client, w, local, external, bound, progress, |relay, p| {
        let listener = listener?;
        let callbacks = Callbacks::default();
        thread::scope(|scope| {
            let worker = scope.spawn(|| callbacks.probe(client, relay, local, p));
            while !worker.is_finished() {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = callbacks.answer(&mut stream);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(8))
                    }
                    Err(e) => return Err(e),
                }
            }
            worker
                .join()
                .map_err(|_| io::Error::other("probe worker stopped"))?
        })
    })
}

/// collab.net.test before opening a space.
pub fn test(
    client: &Client,
    w: &Witnesses,
    options: &Options,
    user_settings: &Path,
) -> io::Result<ResultData> {
    with_progress(client, w, options, user_settings, &|_| {})
}

pub(crate) fn with_progress(
    client: &Client,
    w: &Witnesses,
    options: &Options,
    user_settings: &Path,
    progress: &dyn Fn(&'static str),
) -> io::Result<ResultData> {
    progress("addresses");
    let network = system::snapshot()?;
    measure(&network, client, w, options, user_settings, &[], progress)
}
/// During retests use the open space's accept loop and callback gate, so its
/// occupied port is correctly recognized as belonging to this process.
pub fn run(
    client: &Client,
    w: &Witnesses,
    options: &Options,
    user_settings: &Path,
    active: &[(SocketAddr, &Callbacks)],
) -> io::Result<ResultData> {
    let n = system::snapshot()?;
    run_on(&n, client, w, options, user_settings, active)
}
pub fn run_on(
    n: &system::Network,
    client: &Client,
    w: &Witnesses,
    options: &Options,
    user_settings: &Path,
    active: &[(SocketAddr, &Callbacks)],
) -> io::Result<ResultData> {
    measure(n, client, w, options, user_settings, active, &|_| {})
}

fn measure(
    n: &system::Network,
    client: &Client,
    w: &Witnesses,
    options: &Options,
    user_settings: &Path,
    active: &[(SocketAddr, &Callbacks)],
    progress: &dyn Fn(&'static str),
) -> io::Result<ResultData> {
    progress("port");
    let external = options.external_port.unwrap_or(options.port);
    let mut addresses = n.addresses.clone();
    addresses.sort_by_key(|a| {
        if Some(*a) == n.gateway_source.map(IpAddr::V4) {
            0
        } else {
            1
        }
    });
    enum Listener<'a> {
        Active(&'a Callbacks),
        Temporary(io::Result<TcpListener>),
    }
    let listeners: Vec<_> = addresses
        .into_iter()
        .map(|local| {
            let address = SocketAddr::new(local, options.port.get());
            let selected = active.iter().find(|(s, _)| {
                s.port() == address.port()
                    && s.is_ipv6() == address.is_ipv6()
                    && (s.ip() == local || s.ip().is_unspecified())
            });
            let listener = match selected {
                Some((_, gate)) => Listener::Active(gate),
                None => Listener::Temporary(bind(local, options.port)),
            };
            (local, listener)
        })
        .collect();
    progress("firewall");
    let firewall = firewall::inspect(options.port);
    progress("router");
    let routers = Routers::read(n);
    let mut paths = Vec::new();
    for (local, listener) in listeners {
        let port = if local.is_ipv6() {
            options.port
        } else {
            external
        };
        let path = match listener {
            Listener::Active(gate) => inspect_path(client, w, local, port, Ok(()), progress, |relay, p| {
                gate.probe(client, relay, local, p)
            }),
            Listener::Temporary(listener) => temporary(client, w, local, listener, port, progress),
        };
        paths.push(path);
    }
    let mut data = ResultData {
        measured_at: result::now(),
        level: Level::Unavailable,
        port: options.port,
        external_port: external,
        firewall,
        gateway: n.gateway,
        router_external: routers.iter().find_map(|g| g.external),
        protocols: [
            ("upnpIgd", routers.igd.is_some()),
            ("natPmp", routers.nat_pmp.is_some()),
            ("pcp", routers.pcp.is_some()),
        ]
        .into_iter()
        .filter(|(_, seen)| *seen)
        .map(|(s, _)| s.into())
        .collect(),
        paths,
        findings: vec![],
    };
    data.classify();
    data.save(user_settings)?;
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    #[test]
    #[ignore = "requires the locally built collab-relay binary"]
    fn c2_loopback_reverse_probe() {
        let binary = std::env::var_os("FOLIO_TEST_RELAY").unwrap();
        let child = Command::new(binary)
            .args(["diagnostics", "127.0.0.1:0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        struct Owned(std::process::Child);
        impl Drop for Owned {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut child = Owned(child);
        let mut address = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let w = Witnesses {
            relay: Some(format!("http://{}", address.trim())),
            ..Default::default()
        };
        let local = IpAddr::from([127, 0, 0, 1]);
        let slot = TcpListener::bind((local, 0)).unwrap();
        let port = slot.local_addr().unwrap().port().try_into().unwrap();
        let busy = temporary(&Client::default(), &w, local, bind(local, port), port, &|_| {});
        assert!(!busy.listening);
        drop(slot);
        let result = temporary(&Client::default(), &w, local, bind(local, port), port, &|_| {});
        assert_eq!(result.observed, Some(local));
        assert_eq!(result.inbound, Some(true));
        use super::super::status;
        let url = format!("{}/status", w.relay.unwrap());
        let sample = status::measure(&Client::default(), &url).unwrap();
        assert_eq!(sample.status.state, status::State::Stopped);
        use std::io::Write;
        let mut stream = std::net::TcpStream::connect(address.trim()).unwrap();
        stream
            .write_all(
                b"GET /whoami HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 192.0.2.1\r\n\r\n",
            )
            .unwrap();
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400 "));
    }
}
