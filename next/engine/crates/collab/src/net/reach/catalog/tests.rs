use super::super::{
    random,
    status::{self, Availability, State},
};
use super::*;
use rustls::{pki_types::PrivatePkcs8KeyDer, sign::SigningKey};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Arc,
    thread,
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let root = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../artifacts/collab-c5-20261023/userdata")
            });
        let dir = root.join(format!("catalog-{}", u64::from_le_bytes(random().unwrap())));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn key() -> (Vec<u8>, Arc<dyn SigningKey>, [u8; 32]) {
    let mut der = vec![
        0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20,
    ];
    der.extend(random::<32>().unwrap());
    let key = default_provider()
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(der.clone()).into())
        .unwrap();
    let public = key.public_key().unwrap();
    let raw = public.as_ref().last_chunk::<32>().copied().unwrap();
    (der, key, raw)
}
fn list(revision: u64) -> Catalog {
    let mut list = builtin();
    list.revision = revision;
    list.expires_at = 200;
    list.regions[0].servers[0].endpoint = Some(Endpoint {
        address: "wss://relay.example.invalid".into(),
        status_url: "https://relay.example.invalid/status".into(),
        key_fingerprint: "ab".repeat(32),
    });
    list
}
fn signed(list: &Catalog, key: &dyn SigningKey) -> Vec<u8> {
    let payload = serde_json::to_string(list).unwrap();
    let signer = key.choose_scheme(&[SignatureScheme::ED25519]).unwrap();
    let sig = signer
        .sign(&[b"FolioStudio/servers/v1\0".as_slice(), payload.as_bytes()].concat())
        .unwrap();
    serde_json::to_vec(&serde_json::json!({"payload":payload,"signature":sig})).unwrap()
}
fn fixture(path: &'static str, replies: Vec<Vec<u8>>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}{path}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for body in replies {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            socket.write_all(&body).unwrap();
        }
    });
    (url, worker)
}
#[test]
fn signed_refresh_handles_tampering_expiry_rollback_and_restart() {
    let tmp = Temp::new();
    let (_, key, public) = key();
    let good = signed(&list(2), &*key);
    let mut changed: serde_json::Value = serde_json::from_slice(&good).unwrap();
    changed["payload"] = format!("{} ", changed["payload"].as_str().unwrap()).into();
    let mut equivocation = list(2);
    equivocation.regions[0].name_en = "Other".into();
    let mut bad_endpoint = list(3);
    bad_endpoint.regions[0].servers[0]
        .endpoint
        .as_mut()
        .unwrap()
        .status_url = "http://insecure.invalid/status".into();
    assert!(verify(&good, &[0; 32]).is_err());
    let (url, worker) = fixture(
        "/servers.json",
        vec![
            good.clone(),
            serde_json::to_vec(&changed).unwrap(),
            signed(&list(1), &*key),
            signed(&equivocation, &*key),
            signed(&bad_endpoint, &*key),
            good,
        ],
    );
    let source = || {
        Some(Source {
            url: url.clone(),
            public_key: public,
        })
    };
    let mut directory = Directory::open(&tmp.0, source());
    let mut stale = Directory::open(&tmp.0, source());
    assert!(directory.list(100).regions[0].servers[0].endpoint.is_none());
    let client = Client::default();
    assert_eq!(directory.refresh(&client, 100).unwrap().revision, 2);
    assert!(directory.refresh(&client, 100).is_err());
    assert!(stale.refresh(&client, 100).is_err());
    assert_eq!(stale.list(100).revision, 2);
    for _ in 0..2 {
        assert!(directory.refresh(&client, 100).is_err());
    }
    drop(directory);
    let mut reopened = Directory::open(&tmp.0, source());
    assert_eq!(reopened.list(199).revision, 2);
    assert!(reopened.refresh(&client, 200).is_err());
    assert_eq!(reopened.list(200).revision, 0);
    worker.join().unwrap();
    assert!(reopened.refresh(&client, 199).is_err());
    assert_eq!(reopened.list(199).revision, 2);
    let mut unconfigured = Directory::open(&tmp.0, None);
    assert_eq!(
        unconfigured.refresh(&client, 100).unwrap().regions[0].id,
        "us-east-nyc"
    );
}
#[test]
fn status_three_round_trips_and_healthy_selection() {
    let replies=(1..=3).map(|i| serde_json::to_vec(&serde_json::json!({"state":"online","version":"1","loadPercent":i,"maintenanceAt":500,"notice":"scheduled"})).unwrap()).collect();
    let (url, worker) = fixture("/status", replies);
    let mut sample = status::measure(&Client::default(), &url).unwrap();
    worker.join().unwrap();
    assert_eq!(sample.status.load_percent, 3);
    assert_eq!(sample.status.maintenance_at, Some(500));
    sample.median_ms = 10;
    let quick = Availability::Responded(sample.clone());
    sample.median_ms = 200;
    let slow = Availability::Responded(sample.clone());
    sample.median_ms = 0;
    sample.status.state = State::Maintenance;
    let down = Availability::Responded(sample);
    assert_eq!(
        status::fastest_online([("slow", &slow), ("offline", &down), ("quick", &quick)]),
        Some("quick")
    );
    assert!(matches!(
        status::check(&Client::default(), &builtin().regions[0].servers[0]),
        Availability::Planned
    ));
    assert!(status::measure(&Client::default(), &url).is_err());
}
#[test]
#[ignore = "requires locally built collab-relay"]
fn relay_signer_interoperability() {
    let tmp = Temp::new();
    let (der, _, public) = key();
    let pk = tmp.0.join("temporary.pk8");
    let list_path = tmp.0.join("list.json");
    fs::write(&pk, der).unwrap();
    fs::write(&list_path, serde_json::to_vec_pretty(&list(5)).unwrap()).unwrap();
    let output = std::process::Command::new(std::env::var_os("FOLIO_TEST_RELAY").unwrap())
        .arg("sign-servers")
        .arg(pk)
        .arg(list_path)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(verify(&output.stdout, &public).unwrap().catalog.revision, 5);
}
