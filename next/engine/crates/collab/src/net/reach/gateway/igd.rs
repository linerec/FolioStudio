use super::super::{
    http::{Url, router_http},
    invalid,
};
use super::Gateway;
use folio_edit::xml::Index;
use serde::{Deserialize, Serialize};
use std::{
    io,
    net::{IpAddr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

const IGD: &str = "urn:schemas-upnp-org:device:InternetGatewayDevice:1";
const SERVICES: [&str; 4] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:2",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    router: IpAddr,
    local: IpAddr,
    control: String,
    kind: String,
}

fn xml(bytes: &[u8]) -> io::Result<(&str, Index)> {
    let s = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let idx = Index::scan(s).map_err(|_| invalid())?;
    if idx.roots().count() != 1 {
        return Err(invalid());
    }
    Ok((s, idx))
}
fn content<'a>(s: &'a str, idx: &Index, i: usize) -> &'a str {
    let node = &idx.nodes[i];
    s[node.open_end..node.close_start].trim()
}
fn resolve(base: &str, path: &str, router: IpAddr) -> io::Result<String> {
    let b = Url::parse(base)?;
    let url = if path.starts_with("http://") {
        path.to_string()
    } else {
        if path.contains("://") || path.starts_with("//") {
            return Err(invalid());
        }
        let prefix = if path.starts_with('/') {
            ""
        } else {
            b.path().rsplit_once('/').unwrap().0
        };
        format!(
            "http://{}{prefix}/{}",
            b.authority(),
            path.trim_start_matches('/')
        )
    };
    let u = Url::parse(&url)?;
    if u.secure() || u.ip() != Some(router) {
        return Err(invalid());
    }
    Ok(url)
}

pub fn discover(local: IpAddr, router: IpAddr) -> io::Result<Gateway> {
    let target = SocketAddr::from(([239, 255, 255, 250], 1900));
    discover_at(local, router, target)
}

fn discover_at(local: IpAddr, router: IpAddr, destination: SocketAddr) -> io::Result<Gateway> {
    let sock = UdpSocket::bind(SocketAddr::new(local, 0))?;
    sock.set_multicast_ttl_v4(2)?;
    let message = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {destination}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {IGD}\r\n\r\n"
    );
    sock.send_to(message.as_bytes(), destination)?;
    let deadline = Instant::now() + Duration::from_millis(1600);
    let mut buf = [0; 2049];
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        sock.set_read_timeout(Some(left))?;
        let (len, from) = sock.recv_from(&mut buf)?;
        if from.ip() != router || len > 2048 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&buf[..len]) else {
            continue;
        };
        if !text.starts_with("HTTP/1.1 200 ") {
            continue;
        }
        let location = text
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.trim());
        if let Some(location) = location {
            return description(local, router, location);
        }
    }
}

fn description(local: IpAddr, router: IpAddr, location: &str) -> io::Result<Gateway> {
    let bytes = router_http(location, router, "", None)?;
    let (doc, idx) = xml(&bytes)?;
    let base = (0..idx.nodes.len())
        .find(|i| idx.local(doc, *i) == "URLBase")
        .map(|i| content(doc, &idx, i))
        .unwrap_or(location);
    for i in 0..idx.nodes.len() {
        if idx.local(doc, i) != "service" {
            continue;
        }
        let child = |name| {
            idx.children(i)
                .iter()
                .find(|&&j| idx.local(doc, j) == name)
                .map(|&j| content(doc, &idx, j))
        };
        let Some(kind) = child("serviceType").filter(|s| SERVICES.contains(s)) else {
            continue;
        };
        let control = resolve(base, child("controlURL").ok_or_else(invalid)?, router)?;
        let service = Service {
            local,
            router,
            control,
            kind: kind.into(),
        };
        let external = service.external().ok();
        return Ok(Gateway {
            service: super::Service::Igd(service),
            external,
        });
    }
    Err(io::ErrorKind::Unsupported.into())
}
impl Service {
    fn action(&self, name: &str, args: &str) -> io::Result<Vec<u8>> {
        if !SERVICES.contains(&self.kind.as_str()) {
            return Err(invalid());
        }
        let body = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{name} xmlns:u=\"{}\">{args}</u:{name}></s:Body></s:Envelope>",
            self.kind
        );
        let headers = format!(
            "Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{}#{name}\"\r\n",
            self.kind
        );
        router_http(&self.control, self.router, &headers, Some(body.as_bytes()))
    }
    fn external(&self) -> io::Result<IpAddr> {
        let bytes = self.action("GetExternalIPAddress", "")?;
        let (doc, idx) = xml(&bytes)?;
        (0..idx.nodes.len())
            .find(|i| idx.local(doc, *i) == "NewExternalIPAddress")
            .and_then(|i| content(doc, &idx, i).parse().ok())
            .ok_or_else(invalid)
    }
    pub(super) fn map(
        &self,
        internal: u16,
        external: u16,
        seconds: u32,
        nonce: &[u8; 12],
    ) -> io::Result<()> {
        let tag = format!(
            "Folio-{}",
            nonce.iter().map(|n| format!("{n:02x}")).collect::<String>()
        );
        let mut args = format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{external}</NewExternalPort><NewProtocol>TCP</NewProtocol>"
        );
        let entry = self.action("GetSpecificPortMappingEntry", &args)?;
        let (doc, idx) = xml(&entry)?;
        let field = |key| {
            (0..idx.nodes.len())
                .find(|i| idx.local(doc, *i) == key)
                .map(|i| content(doc, &idx, i))
        };
        if field("errorCode") == Some("714") {
            if seconds == 0 {
                return Ok(());
            }
        } else if field("NewPortMappingDescription") != Some(tag.as_str())
            || field("NewInternalPort").and_then(|v| v.parse::<u16>().ok()) != Some(internal)
            || field("NewInternalClient").and_then(|v| v.parse::<IpAddr>().ok()) != Some(self.local)
        {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        let name = if seconds == 0 {
            "DeletePortMapping"
        } else {
            args.push_str(&format!("<NewInternalPort>{internal}</NewInternalPort><NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>{tag}</NewPortMappingDescription><NewLeaseDuration>{seconds}</NewLeaseDuration>",self.local));
            "AddPortMapping"
        };
        let bytes = self.action(name, &args)?;
        let (doc, idx) = xml(&bytes)?;
        let response = format!("{name}Response");
        if (0..idx.nodes.len()).any(|i| idx.local(doc, i) == response) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    #[test]
    fn fake_igd_discovers_reads_maps_and_deletes_only_at_gateway() {
        let http = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = http.local_addr().unwrap();
        let url = format!("http://{addr}/desc/device.xml");
        assert!(resolve(&url, "http://192.0.2.1/x", addr.ip()).is_err());
        let ssdp = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let discovery = ssdp.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let mut b = [0; 1024];
            let (n, from) = ssdp.recv_from(&mut b).unwrap();
            assert!(b[..n].starts_with(b"M-SEARCH"));
            ssdp.send_to(
                format!("HTTP/1.1 200 OK\r\nLOCATION: {url}\r\n\r\n").as_bytes(),
                from,
            )
            .unwrap();
            let mut description = None::<String>;
            for name in [
                "description",
                "GetExternalIPAddress",
                "GetSpecificPortMappingEntry",
                "AddPortMapping",
                "GetSpecificPortMappingEntry",
                "DeletePortMapping",
            ] {
                let (mut socket, _) = http.accept().unwrap();
                let mut reader = BufReader::new(&socket);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    head += &line;
                }
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let reply = if name == "description" {
                    format!(
                        "<root><service><serviceType>{}</serviceType><controlURL>control</controlURL></service></root>",
                        SERVICES[0]
                    )
                } else {
                    assert!(head.starts_with("POST /desc/control "));
                    assert!(head.contains(&format!("#{name}\"")));
                    let content=match name {
                        "GetExternalIPAddress"=>"<NewExternalIPAddress>100.64.1.1</NewExternalIPAddress>".into(),
                        "GetSpecificPortMappingEntry"=>description.as_ref().map_or_else(||"<errorCode>714</errorCode>".into(),|d|format!("<NewPortMappingDescription>{d}</NewPortMappingDescription><NewInternalClient>127.0.0.1</NewInternalClient><NewInternalPort>47100</NewInternalPort>")),
                        "AddPortMapping"=>{
                            let body=std::str::from_utf8(&body).unwrap();
                            description=Some(body.split_once("<NewPortMappingDescription>").unwrap().1.split('<').next().unwrap().into());String::new()
                        }
                        _=>String::new()
                    };
                    format!(
                        "<Envelope><Body><u:{name}Response>{content}</u:{name}Response></Body></Envelope>"
                    )
                };
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let g = discover_at(addr.ip(), addr.ip(), discovery).unwrap();
        assert_eq!(g.external, Some(IpAddr::from([100, 64, 1, 1])));
        g.map_tcp(47100, 47555, 600).unwrap().release().unwrap();
        worker.join().unwrap();
    }
}
