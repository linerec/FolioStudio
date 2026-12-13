//! Private hosts present their own certificate. Only the inner authenticated channel is returned.
use super::{ClientSocket, connect};
use crate::{
    device::DeviceKeys,
    handshake::{self, Authenticated, Invitation, ParticipantAuth},
};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{ring::default_provider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::io;
use tokio::net::TcpStream;

#[derive(Debug)]
struct PrivateHost;

impl ServerCertVerifier for PrivateHost {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if !chain.is_empty() {
            return Err(Error::General(
                "private host must present one certificate".into(),
            ));
        }
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone().into_owned())?;
        let verifier =
            WebPkiServerVerifier::builder_with_provider(roots.into(), default_provider().into())
                .build()
                .map_err(|e| Error::General(e.to_string()))?;
        verifier.verify_server_cert(cert, chain, name, ocsp, now)
    }
    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            msg,
            cert,
            sig,
            &default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            msg,
            cert,
            sig,
            &default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Connects directly to a private host. The host's own certificate protects the outer TLS leg.
/// Device identity comes from the mandatory inner password exchange or previously stored pin.
pub async fn connect_private(
    stream: TcpStream,
    uri: &str,
    local: &DeviceKeys,
    invite: Invitation,
    auth: ParticipantAuth<'_>,
) -> io::Result<(ClientSocket, Authenticated)> {
    connect_private_with_hint(stream, uri, local, invite, auth, None).await
}

/// The optional fixed-size hint selects an invitation on a multi-user host. Its
/// contents are public and acquire no authority until the inner handshake succeeds.
pub async fn connect_private_with_hint(
    stream: TcpStream,
    uri: &str,
    local: &DeviceKeys,
    invite: Invitation,
    auth: ParticipantAuth<'_>,
    hint: Option<[u8; 49]>,
) -> io::Result<(ClientSocket, Authenticated)> {
    use crate::transport::Transport;
    let cfg = ClientConfig::builder_with_provider(default_provider().into())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(PrivateHost))
        .with_no_client_auth();
    let mut socket = connect(stream, uri, cfg.into()).await?;
    if let Some(hint) = hint {
        socket.send(hint.to_vec()).await?;
    }
    let authenticated = handshake::participant(&mut socket, local, invite, auth).await?;
    Ok((socket, authenticated))
}
