use super::*;
use folio_collab::net::{participant::RegionalRelays, vault::Secrets};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{
    collections::BTreeMap,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
};

/// Each test engine keeps its credentials inside its own temporary profile.
struct TestSecrets(PathBuf);
impl TestSecrets {
    fn path(&self, name: &str) -> PathBuf {
        self.0
            .join(folio_project::hash::sha256_bytes(name.as_bytes()))
    }
}
impl Secrets for TestSecrets {
    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(name)) {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn write(&self, name: &str, value: &[u8]) -> io::Result<()> {
        folio_project::atomic::write_bytes(&self.path(name), value)
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.path(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
pub(super) fn new_service() -> io::Result<Service> {
    let Some(addr) = std::env::var_os("FOLIO_T4_RELAY") else {
        return Service::new();
    };
    let addr: SocketAddr = addr.to_string_lossy().parse().map_err(io::Error::other)?;
    if addr.ip() != Ipv4Addr::LOCALHOST || addr.port() == 0 {
        return Err(io::Error::other("로컬 시험 중계 주소가 필요합니다."));
    }
    let root = crate::recovery::user_dir()?.join("t4-credentials");
    fs::create_dir_all(&root)?;
    let cert = include_bytes!("../../../../collab-proto/tests/fixtures/loopback.pem");
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(cert).map_err(io::Error::other)?)
        .map_err(io::Error::other)?;
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(io::Error::other)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Service::with_environment(
        Arc::new(TestSecrets(root)),
        Some(RegionalRelays {
            endpoints: BTreeMap::from([("us-east-nyc".into(), format!("wss://{addr}/"))]),
            tls: Arc::new(tls),
        }),
    )
}

#[test]
#[ignore = "T4 starts four isolated engine processes over standard I/O"]
fn engine_worker() {
    assert!(std::env::var_os("FOLIO_T4_RELAY").is_some());
    crate::main();
}
