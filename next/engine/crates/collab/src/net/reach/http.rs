//! Small bounded HTTP/1.1 exchanges for diagnostics. Each request uses a fresh
//! connection. Redirects are never followed, including those advertised by IGDs.
use super::invalid;
use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};

const LIMIT: usize = 65536;

#[derive(Clone, Debug)]
pub(crate) struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}
impl Url {
    pub(crate) fn parse(url: &str) -> io::Result<Self> {
        if !url.is_ascii()
            || url.bytes().any(|b| b <= 32 || b >= 127 || b == 92)
            || url.contains(['#', '@'])
        {
            return Err(invalid());
        }
        let (tls, rest) = if let Some(s) = url.strip_prefix("https://") {
            (true, s)
        } else if let Some(s) = url.strip_prefix("http://") {
            (false, s)
        } else {
            return Err(invalid());
        };
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (ip, port) = v6.split_once(']').ok_or_else(invalid)?;
            ip.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
            (
                ip,
                if port.is_empty() {
                    None
                } else {
                    Some(port.strip_prefix(':').ok_or_else(invalid)?)
                },
            )
        } else {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(h, p)| (h, Some(p)));
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
            {
                return Err(invalid());
            }
            (host, port)
        };
        let port = port
            .map(str::parse::<u16>)
            .transpose()
            .map_err(|_| invalid())?
            .unwrap_or(if tls { 443 } else { 80 });
        if port == 0 {
            return Err(invalid());
        }
        Ok(Self {
            tls,
            host: host.into(),
            port,
            path: format!("/{path}"),
        })
    }
    pub(crate) fn secure(&self) -> bool {
        self.tls
    }
    pub(crate) fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
    pub(crate) fn ip(&self) -> Option<IpAddr> {
        self.host.parse().ok()
    }
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}

/// The engine supplies the normal HTTPS trust roots. Cleartext is accepted only
/// for an IP-literal loopback fixture. Router SOAP uses a separate address gate.
#[derive(Clone, Default)]
pub struct Client {
    pub tls: Option<Arc<ClientConfig>>,
}
impl Client {
    pub fn get(&self, url: &str) -> io::Result<Vec<u8>> {
        self.request(url, "GET", None, None)
    }
    pub(crate) fn request(
        &self,
        url: &str,
        method: &str,
        body: Option<&[u8]>,
        v6: Option<bool>,
    ) -> io::Result<Vec<u8>> {
        self.with_peer(url, method, body, v6, &mut |_, _| Ok(()))
    }
    pub(crate) fn with_peer(
        &self,
        url: &str,
        method: &str,
        body: Option<&[u8]>,
        v6: Option<bool>,
        on_peer: &mut dyn FnMut(SocketAddr, SocketAddr) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        let u = Url::parse(url)?;
        if !u.tls && !u.ip().is_some_and(|ip| ip.is_loopback()) {
            return Err(invalid());
        }
        let (status, bytes) = exchange(
            &u,
            self.tls.clone(),
            method,
            "Content-Type: application/json\r\n",
            body.unwrap_or_default(),
            v6,
            on_peer,
        )?;
        if status == 200 {
            Ok(bytes)
        } else {
            Err(io::Error::other("HTTP request unsuccessful"))
        }
    }
}
pub(crate) fn router_http(
    url: &str,
    router: IpAddr,
    headers: &str,
    body: Option<&[u8]>,
) -> io::Result<Vec<u8>> {
    let u = Url::parse(url)?;
    if u.tls || u.ip() != Some(router) {
        return Err(invalid());
    }
    let (status, bytes) = exchange(
        &u,
        None,
        if body.is_some() { "POST" } else { "GET" },
        headers,
        body.unwrap_or_default(),
        None,
        &mut |_, _| Ok(()),
    )?;
    if status == 200 || (body.is_some() && status == 500) {
        Ok(bytes)
    } else {
        Err(io::Error::other("router request unsuccessful"))
    }
}
trait Io: Read + Write {}
impl<T: Read + Write> Io for T {}

struct Timed {
    socket: TcpStream,
    end: Instant,
}
impl Timed {
    fn left(&self) -> io::Result<Duration> {
        self.end
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut.into())
    }
}
impl Read for Timed {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.left()?))?;
        self.socket.read(b)
    }
}
impl Write for Timed {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.left()?))?;
        self.socket.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}
fn exchange(
    u: &Url,
    tls: Option<Arc<ClientConfig>>,
    method: &str,
    headers: &str,
    body: &[u8],
    v6: Option<bool>,
    on_peer: &mut dyn FnMut(SocketAddr, SocketAddr) -> io::Result<()>,
) -> io::Result<(u16, Vec<u8>)> {
    let end = Instant::now() + Duration::from_secs(6);
    let mut socket = None;
    for addr in (u.host.as_str(), u.port)
        .to_socket_addrs()?
        .filter(|a| v6.is_none_or(|v| a.is_ipv6() == v))
    {
        let remaining = end
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        if let Ok(tcp) = TcpStream::connect_timeout(&addr, remaining) {
            socket = Some(tcp);
            break;
        }
    }
    let socket = socket.ok_or(io::ErrorKind::NotConnected)?;
    on_peer(socket.local_addr()?, socket.peer_addr()?)?;
    let tcp = Timed { socket, end };
    let mut stream: Box<dyn Io> = if u.tls {
        let name = ServerName::try_from(u.host.clone()).map_err(|_| invalid())?;
        let conn = ClientConnection::new(tls.ok_or(io::ErrorKind::Unsupported)?, name)
            .map_err(io::Error::other)?;
        Box::new(StreamOwned::new(conn, tcp))
    } else {
        Box::new(tcp)
    };
    write!(
        stream,
        "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n",
        u.path,
        u.authority(),
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    response(&mut BufReader::new(stream))
}
fn line(r: &mut impl BufRead, budget: &mut usize) -> io::Result<String> {
    let mut b = Vec::new();
    let n = r
        .take((*budget).min(4096) as u64)
        .read_until(b'\n', &mut b)?;
    if !b.ends_with(b"\r\n") {
        return Err(invalid());
    }
    *budget -= n;
    b.truncate(n - 2);
    String::from_utf8(b).map_err(|_| invalid())
}
fn response(r: &mut impl BufRead) -> io::Result<(u16, Vec<u8>)> {
    let mut budget = 16384;
    let status = line(r, &mut budget)?;
    let code = status
        .split_whitespace()
        .nth(1)
        .ok_or_else(invalid)?
        .parse::<u16>()
        .map_err(|_| invalid())?;
    let mut length = None;
    let mut chunked = false;
    loop {
        let head = line(r, &mut budget)?;
        if head.is_empty() {
            break;
        }
        let (name, val) = head.split_once(':').ok_or_else(invalid)?;
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return Err(invalid());
            }
            length = Some(val.trim().parse::<usize>().map_err(|_| invalid())?);
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            if chunked || !val.trim().eq_ignore_ascii_case("chunked") {
                return Err(invalid());
            }
            chunked = true;
        }
    }
    let mut bytes = Vec::new();
    if chunked {
        if length.is_some() {
            return Err(invalid());
        }
        loop {
            let size = line(r, &mut budget)?;
            let n = usize::from_str_radix(size.split(';').next().unwrap_or(""), 16)
                .map_err(|_| invalid())?;
            if n == 0 {
                while !line(r, &mut budget)?.is_empty() {}
                break;
            }
            if n > LIMIT - bytes.len() {
                return Err(invalid());
            }
            let start = bytes.len();
            bytes.resize(start + n, 0);
            r.read_exact(&mut bytes[start..])?;
            if !line(r, &mut budget)?.is_empty() {
                return Err(invalid());
            }
        }
    } else if let Some(n) = length {
        if n > LIMIT {
            return Err(invalid());
        }
        bytes.resize(n, 0);
        r.read_exact(&mut bytes)?;
    } else {
        r.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
    }
    Ok((code, bytes))
}
