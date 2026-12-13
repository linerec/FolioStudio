use super::*;
use crate::net::{
    participant::{self, RegionalRelays},
    vault::tests::Memory,
};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const CERT: &[u8] = include_bytes!("../../../../collab-proto/tests/fixtures/loopback.pem");
const KEY: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH\n-----END PRIVATE KEY-----\n";
struct Relay(Child, String);
impl Relay {
    fn launch(path: &Path) -> Self {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("cert.pem"), CERT).unwrap();
        fs::write(path.join("key.pem"), KEY).unwrap();
        let cfg = json!({"listen":"127.0.0.1:0","data_dir":"store","space_bytes":1000000,"space_entries":100,"tls_certificate":"cert.pem","tls_key":"key.pem"});
        fs::write(path.join("relay.json"), cfg.to_string()).unwrap();
        let exe = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("collab-relay{}", std::env::consts::EXE_SUFFIX));
        let mut child = Command::new(exe)
            .current_dir(path)
            .args(["serve", "relay.json"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let mut relay = Self(child, String::new());
        let addr: SocketAddr = line.trim().parse().unwrap();
        assert!(addr.ip().is_loopback());
        relay.1 = format!("wss://{addr}/");
        relay
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn until(mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(50));
    }
}
#[test]
#[ignore = "requires the collab-relay binary built in the same target directory"]
fn old_invite_reaches_authenticated_new_region() {
    let base = PathBuf::from(std::env::var_os("FOLIO_USER_DATA").unwrap())
        .join(folio_project::util::hex(&random::<16>().unwrap()));
    let a = Relay::launch(&base.join("a"));
    let b = Relay::launch(&base.join("b"));
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(CERT).unwrap())
        .unwrap();
    let tls = folio_collab_proto::tls::trusted(roots).unwrap();
    let endpoints = std::collections::BTreeMap::from([
        ("us-east-nyc".into(), a.1.clone()),
        ("second".into(), b.1.clone()),
    ]);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let secrets = Arc::new(Memory::default());
    let root = base.join("project");
    let copy = base.join("copy");
    for p in [&root, &copy] {
        fs::create_dir_all(p).unwrap();
        folio_project::manifest::create(p, "June").unwrap();
    }
    let mut host = Running::start(
        rt.handle(),
        &root,
        &base.join("host-settings"),
        secrets.clone(),
        Some("us-east-nyc"),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let member = host
        .command(
            "collab.member.add",
            &json!({"name":"편집자","password":"regional-test"}),
            None,
        )
        .unwrap();
    let mut invite = host.command("collab.invite.create", &member, None).unwrap();
    invite.as_object_mut().unwrap().remove("direct");
    host.connect_relays(rt.handle(), endpoints.clone(), tls.clone());
    let status = || host.command("collab.status", &json!({}), None).unwrap();
    until(|| status()["relayConnected"] == true);
    let join = |req: &Value| {
        participant::Running::join(
            rt.handle(),
            &copy,
            &base.join("participant-settings"),
            &*secrets,
            req,
            Some(RegionalRelays {
                endpoints: endpoints.clone(),
                tls: tls.clone(),
            }),
            Arc::new(|_| {}),
        )
    };
    let peer = join(&json!({"invite":invite,"password":"regional-test"})).unwrap();
    assert_eq!(
        peer.command("collab.status", &json!({})).unwrap()["region"],
        "us-east-nyc"
    );
    drop(peer);
    host.command("collab.space.moveRegion", &json!({"region":"second"}), None)
        .unwrap();
    until(|| {
        let v = status();
        v["region"] == "second" && v["relayConnected"] == true
    });
    let peer = join(&json!({"invite":invite})).unwrap();
    assert_eq!(
        peer.command("collab.status", &json!({})).unwrap()["region"],
        "second"
    );
    drop(peer);
    drop(host);
    drop(rt);
    drop(b);
    drop(a);
    fs::remove_dir_all(base).unwrap();
}
