use folio_collab_proto::tls::{self, ClientSocket};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

const CERT: &[u8] = include_bytes!("../../../collab-proto/tests/fixtures/loopback.pem");
// PKCS#8 containing the public fixture seed, never used by the relay executable.
const KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH\n-----END PRIVATE KEY-----\n";
pub struct Server {
    child: Child,
    root: PathBuf,
    pub addr: SocketAddr,
    config: Arc<ClientConfig>,
    catalog: Vec<u8>,
}
impl Server {
    pub fn start(n: usize) -> Self {
        let base = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../artifacts/collab-c2b-20261023/userdata")
            });
        fs::create_dir_all(&base).unwrap();
        let root = base.join(format!("wss-{}-{n}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("cert.pem"), CERT).unwrap();
        fs::write(root.join("key.pem"), KEY).unwrap();
        let payload = r#"{"format":1,"revision":1,"expiresAt":4102444800,"regions":[]}"#;
        let mut der = vec![48, 46, 2, 1, 0, 48, 5, 6, 3, 43, 101, 112, 4, 34, 4, 32];
        der.extend([7; 32]);
        fs::write(root.join("sign.pk8"), der).unwrap();
        fs::write(root.join("catalog.json"), payload).unwrap();
        let signed = Command::new(env!("CARGO_BIN_EXE_collab-relay"))
            .current_dir(&root)
            .args(["sign-servers", "sign.pk8", "catalog.json"])
            .output()
            .unwrap();
        assert!(signed.status.success());
        fs::write(root.join("signed.json"), &signed.stdout).unwrap();
        let mut cfg = serde_json::json!({"listen":"127.0.0.1:0","data_dir":"store","space_bytes":1000000,"space_entries":100,"tls_certificate":"cert.pem","tls_key":"key.pem","server_list":"signed.json"});
        if n > 240 {
            cfg["loopback_connections_per_hour"] = 600.into();
        }
        fs::write(root.join("relay.json"), cfg.to_string()).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_collab-relay"))
            .current_dir(&root)
            .args(["serve", "relay.json"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let addr: SocketAddr = line.trim().parse().expect("relay bound port");
        assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(CERT).unwrap())
            .unwrap();
        Self {
            child,
            root,
            addr,
            config: tls::trusted(roots).unwrap(),
            catalog: signed.stdout,
        }
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    pub async fn connect(&self) -> ClientSocket {
        tls::connect(
            tokio::net::TcpStream::connect(self.addr).await.unwrap(),
            &format!("wss://{}/", self.addr),
            self.config.clone(),
        )
        .await
        .unwrap()
    }
    fn get(&self, path: &str) -> Vec<u8> {
        let tls =
            ClientConnection::new(self.config.clone(), ServerName::from(self.addr.ip())).unwrap();
        let stream = TcpStream::connect(self.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut tls = StreamOwned::new(tls, stream);
        write!(
            tls,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = vec![];
        tls.read_to_end(&mut response).unwrap();
        assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));
        response.split_off(response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4)
    }
    pub fn check_diagnostics(&self) {
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&self.get("/status")).unwrap()["state"],
            "online"
        );
        assert_eq!(self.get("/servers.json"), self.catalog);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&self.get("/healthz")).unwrap()["healthy"],
            true
        );
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}
