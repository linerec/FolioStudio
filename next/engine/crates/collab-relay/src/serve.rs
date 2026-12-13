//! One TLS listener for public diagnostics and authenticated WebSocket routing.
mod mail;
mod routing;
use crate::config::Config;
use folio_collab_proto::{tls, websocket::WebSocket};
use folio_collab_relay::{
    admission::Admission,
    diagnostics::{self, State, Status},
    probe::Probes,
    registry::Registry,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::{
    error::Error,
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};

struct Service {
    tls: tls::TlsAcceptor,
    registry: Mutex<Registry>,
    mailbox: Mutex<folio_collab_relay::mailbox::Mailbox>,
    gate: Mutex<Admission>,
    probes: Probes,
    status: Status,
    catalog: Option<Vec<u8>>,
}

impl Service {
    // The relay also forwards live edits on this runtime. Keep SQLite and mailbox
    // file access off its network thread, including on a slow storage volume.
    async fn storage<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let service = self.clone();
        tokio::task::spawn_blocking(move || work(&service)).await?
    }
}

fn bounded(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

pub async fn run(cfg: Config) -> Result<(), Box<dyn Error>> {
    let cert = cfg
        .tls_certificate
        .as_ref()
        .ok_or("relay unavailable: authenticated transport is required")?;
    let key = cfg
        .tls_key
        .as_ref()
        .ok_or("relay unavailable: authenticated transport is required")?;
    let certs = CertificateDer::pem_file_iter(cert)?.collect::<Result<Vec<_>, _>>()?;
    let acceptor = tls::listener(certs, PrivateKeyDer::from_pem_file(key)?)?;
    let limits = cfg.limits();
    let status = match cfg.status_file {
        Some(path) => serde_json::from_slice(&bounded(&path)?)?,
        None => Status {
            state: State::Online,
            version: env!("CARGO_PKG_VERSION").into(),
            load_percent: 0,
            maintenance_at: None,
            notice: None,
        },
    };
    if !status.validate() {
        return Err("invalid status".into());
    }
    let catalog = cfg.server_list.as_deref().map(bounded).transpose()?;
    if let Some(list) = &catalog {
        let signed: serde_json::Value = serde_json::from_slice(list)?;
        if signed["payload"].as_str().is_none()
            || !signed["signature"].as_array().is_some_and(|v| {
                v.len() == 64 && v.iter().all(|x| x.as_u64().is_some_and(|n| n <= 255))
            })
        {
            return Err("invalid signed server list".into());
        }
    }
    let registry = Registry::open(&cfg.data_dir).map_err(|e| e as Box<dyn Error>)?;
    let service = Arc::new(Service {
        tls: acceptor,
        status,
        catalog,
        probes: Probes::default(),
        registry: Mutex::new(registry),
        mailbox: Mutex::new(folio_collab_relay::mailbox::Mailbox::open(
            &cfg.data_dir,
            limits,
        )?),
        gate: Mutex::new(
            cfg.loopback_connections_per_hour
                .map(Admission::with_connection_limit)
                .unwrap_or_default(),
        ),
    });
    let listener = TcpListener::bind(cfg.listen).await?;
    println!("{}", listener.local_addr()?);
    tokio::spawn(mail::maintain(service.clone()));
    let slots = Arc::new(Semaphore::new(1024));
    loop {
        let permit = slots.clone().acquire_owned().await?;
        let (stream, peer) = listener.accept().await?;
        if !service.gate.lock().unwrap().connection(peer.ip()) {
            continue;
        }
        let service = service.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = connection(service, stream).await;
        });
    }
}

async fn connection(service: Arc<Service>, stream: TcpStream) -> io::Result<()> {
    let peer = stream.peer_addr()?.ip().to_canonical();
    stream.set_nodelay(true)?;
    let (is_ws, socket) = timeout(Duration::from_secs(10), async {
        let tls = service.tls.accept(stream).await?;
        let (mut read, write) = tokio::io::split(tls);
        let mut first = [0; 8];
        read.read_exact(&mut first).await?;
        let ws = &first == b"GET /ws " || &first == b"GET / HT";
        Ok::<_, io::Error>((
            ws,
            tokio::io::join(AsyncReadExt::chain(Cursor::new(first), read), write),
        ))
    })
    .await??;
    if is_ws {
        let mut ws = timeout(Duration::from_secs(10), WebSocket::accept(socket)).await??;
        routing::run(&mut ws, &service).await
    } else {
        diagnostics::serve_http(
            socket,
            peer,
            &service.status,
            &service.probes,
            service.catalog.as_deref(),
        )
        .await
    }
}
