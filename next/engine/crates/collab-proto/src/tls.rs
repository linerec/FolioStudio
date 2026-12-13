//! TLS configuration for official relays and private hosts.
mod private;
use crate::websocket::WebSocket;
pub use private::{connect_private, connect_private_with_hint};
use rustls::{
    ClientConfig, RootCertStore, ServerConfig,
    crypto::ring::default_provider,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName},
};
use std::{io, sync::Arc, time::Duration};
use tokio::net::TcpStream;
pub use tokio_rustls::TlsAcceptor;
use tokio_rustls::{TlsConnector, client::TlsStream};

/// Connected binary WebSocket over TLS.
pub type ClientSocket = WebSocket<TlsStream<TcpStream>>;

/// Checks the certificate chain and private key before a listener can bind.
pub fn listener(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> io::Result<TlsAcceptor> {
    let cfg = ServerConfig::builder_with_provider(default_provider().into())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(io::Error::other)?;
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

/// Creates a certificate-verifying client using the platform trust roots supplied by the caller.
/// A private installation may supply its own certificate as an explicit trust anchor.
pub fn trusted(roots: RootCertStore) -> io::Result<Arc<ClientConfig>> {
    if roots.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let cfg = ClientConfig::builder_with_provider(default_provider().into())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

/// Dials the verified endpoint from the signed directory.
pub async fn dial(uri: &str, config: Arc<ClientConfig>) -> io::Result<ClientSocket> {
    let parsed: tokio_tungstenite::tungstenite::http::Uri =
        uri.parse().map_err(io::Error::other)?;
    if parsed.scheme_str() != Some("wss") || uri.contains('@') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let host = parsed
        .host()
        .ok_or(io::ErrorKind::InvalidInput)?
        .trim_matches(['[', ']']);
    let stream = tokio::time::timeout(
        Duration::from_secs(5),
        TcpStream::connect((host, parsed.port_u16().unwrap_or(443))),
    )
    .await??;
    connect(stream, uri, config).await
}

/// Establishes WSS on an already connected socket. Certificate verification uses the URI's host.
pub async fn connect(
    stream: TcpStream,
    uri: &str,
    config: Arc<ClientConfig>,
) -> io::Result<ClientSocket> {
    use tokio_tungstenite::tungstenite::http::Uri;
    let parsed: Uri = uri.parse().map_err(io::Error::other)?;
    if parsed.scheme_str() != Some("wss") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let host = parsed
        .host()
        .ok_or(io::ErrorKind::InvalidInput)?
        .trim_matches(['[', ']']);
    let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
    stream.set_nodelay(true)?;
    tokio::time::timeout(Duration::from_secs(15), async {
        let tls = TlsConnector::from(config).connect(name, stream).await?;
        WebSocket::client(tls, uri).await
    })
    .await
    .map_err(|_| io::ErrorKind::TimedOut)?
}
