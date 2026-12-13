//! Public, data-free diagnostics for a directly accepted connection. The local
//! runner never interprets forwarding headers or accepts a callback destination.
use crate::probe::Probes;
use serde::{Deserialize, Serialize};
use std::{io, net::SocketAddr, num::NonZeroU16, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Online,
    Busy,
    Maintenance,
    Stopped,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Status {
    pub state: State,
    pub version: String,
    pub load_percent: u8,
    pub maintenance_at: Option<u64>,
    pub notice: Option<String>,
}
impl Status {
    pub fn validate(&self) -> bool {
        self.load_percent <= 100
            && !self.version.is_empty()
            && self.version.len() <= 80
            && self.notice.as_ref().is_none_or(|n| n.len() <= 2048)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Probe {
    port: NonZeroU16,
    challenge: [u8; 32],
}

async fn handle(
    socket: &mut (impl tokio::io::AsyncRead + Unpin),
    peer: std::net::IpAddr,
    catalog: Option<&[u8]>,
    status: &Status,
    probes: &Probes,
) -> io::Result<(u16, Vec<u8>)> {
    let mut reader = BufReader::new((&mut *socket).take(4097));
    let mut first = String::new();
    reader.read_line(&mut first).await?;
    let mut size = None;
    let mut forwarded = false;
    let mut n = first.len();
    loop {
        let mut line = String::new();
        let len = reader.read_line(&mut line).await?;
        n += len;
        if n > 3072 || len == 0 {
            return Ok((400, vec![]));
        }
        if line == "\r\n" {
            break;
        }
        let Some((k, v)) = line.trim_end().split_once(':') else {
            return Ok((400, vec![]));
        };
        if k.eq_ignore_ascii_case("Transfer-Encoding") {
            return Ok((400, vec![]));
        }
        forwarded |= ["Forwarded", "X-Forwarded-For", "X-Real-IP"]
            .iter()
            .any(|name| k.eq_ignore_ascii_case(name));
        if k.eq_ignore_ascii_case("Content-Length") {
            let Ok(s) = v.trim().parse::<usize>() else {
                return Ok((400, vec![]));
            };
            if s > 1024 || size.replace(s).is_some() {
                return Ok((400, vec![]));
            }
        }
    }
    let mut bytes = vec![0; size.unwrap_or(0)];
    reader.read_exact(&mut bytes).await?;
    drop(reader);
    let value = match first.trim_end() {
        "GET /healthz HTTP/1.1" if bytes.is_empty() => serde_json::json!({"healthy":true}),
        "GET /servers.json HTTP/1.1" if bytes.is_empty() => {
            return Ok(match catalog {
                Some(bytes) => (200, bytes.to_vec()),
                None => (404, vec![]),
            });
        }
        "GET /status HTTP/1.1" if bytes.is_empty() => serde_json::to_value(status)?,
        "GET /whoami HTTP/1.1" | "POST /probe HTTP/1.1" if forwarded => return Ok((400, vec![])),
        "GET /whoami HTTP/1.1" if bytes.is_empty() => {
            serde_json::json!({"ip":peer})
        }
        "POST /probe HTTP/1.1" => {
            let Ok(p) = serde_json::from_slice::<Probe>(&bytes) else {
                return Ok((400, vec![]));
            };
            let ok = match probes.check_peer(peer, p.port.get(), &p.challenge).await {
                Ok(ok) => ok,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok((429, vec![])),
                Err(_) => false,
            };
            serde_json::json!({"reachable":ok})
        }
        _ => return Ok((404, vec![])),
    };
    Ok((200, serde_json::to_vec(&value)?))
}

pub async fn serve_connection(
    socket: TcpStream,
    status: Status,
    probes: &Probes,
) -> io::Result<()> {
    let peer = crate::probe::whoami(&socket)?;
    serve_http(socket, peer, &status, probes, None).await
}

/// Serves diagnostics over the accepted transport using its kernel-reported peer.
pub async fn serve_http(
    mut socket: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    peer: std::net::IpAddr,
    status: &Status,
    probes: &Probes,
    catalog: Option<&[u8]>,
) -> io::Result<()> {
    timeout(Duration::from_secs(6), async {
        let (code, body) = handle(&mut socket, peer, catalog, status, probes).await?;
        let phrase = match code {
            200 => "OK", 400 => "Bad Request", 429 => "Too Many Requests", _ => "Not Found",
        };
        let head = format!(
            "HTTP/1.1 {code} {phrase}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await?;
        socket.write_all(&body).await?;
        socket.shutdown().await
    }).await.map_err(|_|io::ErrorKind::TimedOut)?
}

/// Standalone loopback runner used for interoperability tests.
pub async fn run_local(addr: SocketAddr, status: Status) -> io::Result<()> {
    if !addr.ip().is_loopback() || !status.validate() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let server = TcpListener::bind(addr).await?;
    println!("{}", server.local_addr()?);
    let probes = Arc::new(Probes::default());
    let slots = Arc::new(Semaphore::new(32));
    loop {
        let permit = slots
            .clone()
            .acquire_owned()
            .await
            .map_err(io::Error::other)?;
        let (socket, _) = server.accept().await?;
        let probes = probes.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = serve_connection(socket, status, &probes).await;
        });
    }
}
