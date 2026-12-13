#[path = "secure/credentials.rs"]
mod credentials;
#[path = "secure/mail.rs"]
mod mail;
#[path = "secure/support.rs"]
mod support;
use folio_collab_proto::{
    device::DeviceKeys,
    handshake::{self, HostAuth, Invitation, ParticipantAuth},
    login::InvitationLogins,
    relay::{Host, Participant, Route},
    session::Session,
    tls::ClientSocket,
    transport::Transport,
};
use sha2::{Digest, Sha256};
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use support::Server;
use tokio::{task::JoinHandle, time::timeout};

const SPACE: [u8; 16] = [0x31; 16];
const PW: &[u8] = b"this password stays between the devices";
const MARKER: &[u8] = b"unpublished document for end-to-end verification";
type Channel = (Participant<ClientSocket>, Session);
fn keys() -> DeviceKeys {
    let [x, ed] = DeviceKeys::generate_seeds().unwrap();
    DeviceKeys::restore(&x, &ed).unwrap()
}

// Observes exactly the opaque body passed on by the relay after TLS termination.
struct Observed(Route, bool);
impl Observed {
    fn inspect(&self, body: &[u8]) {
        if self.1 {
            for secret in [PW, MARKER] {
                assert!(!body.windows(secret.len()).any(|w| w == secret));
            }
        }
    }
}
impl Transport for Observed {
    async fn send(&mut self, b: Vec<u8>) -> io::Result<()> {
        self.inspect(&b);
        self.0.send(b).await
    }
    async fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        let body = self.0.receive().await?;
        if let Some(b) = &body {
            self.inspect(b);
        }
        Ok(body)
    }
}
struct Group {
    connections: Vec<Channel>,
    _host: Host,
    workers: Vec<JoinHandle<()>>,
}
async fn group(server: &Server, n: usize, space: [u8; 16]) -> Group {
    let owner = Arc::new(keys());
    let host_pin = owner.pin();
    let mut host = Host::connect(server.connect().await, space, &owner)
        .await
        .unwrap();
    let mut connections = vec![];
    let mut workers = vec![];
    let logins = Arc::new(InvitationLogins::default());
    for i in 0..n {
        let person = (i as u128).to_be_bytes();
        let invite = Invitation {
            space,
            person,
        };
        let peer = keys();
        let pin = peer.pin();
        let ticket = DeviceKeys::generate_seeds().unwrap()[0];
        host.ticket(person, Some(Sha256::digest(ticket).into()))
            .await
            .unwrap();
        if i == 0 && n == 3 {
            assert!(
                Participant::join(server.connect().await, space, person, [0; 32])
                    .await
                    .is_err()
            );
        }
        let mut client = Participant::join(server.connect().await, space, person, ticket)
            .await
            .unwrap();
        let participant = tokio::spawn(async move {
            let verified = handshake::participant(
                &mut client,
                &peer,
                invite,
                ParticipantAuth::Enroll(PW, Some(host_pin.fingerprint())),
            )
            .await
            .unwrap();
            assert_eq!(verified.peer, host_pin);
            (client, verified.session)
        });
        let route = host.accept().await.unwrap();
        assert_eq!(route.person, person);
        let owner = owner.clone();
        let gate = logins.clone();
        workers.push(tokio::spawn(async move {
            let mut route = Observed(route, n == 3);
            let verified = handshake::host(&mut route, &owner, invite, HostAuth::Enroll(PW, &gate))
                .await
                .unwrap();
            assert_eq!(verified.peer, pin);
            let mut session = verified.session;
            let mut previous = None;
            while let Some(bytes) = route.receive().await.unwrap() {
                if previous.as_deref() == Some(bytes.as_slice()) {
                    assert!(session.open(&bytes).is_err());
                    route
                        .send(session.seal(b"duplicate rejected").unwrap())
                        .await
                        .unwrap();
                    continue;
                }
                let plain = session.open(&bytes).unwrap();
                if n == 3 {
                    previous = Some(bytes);
                }
                route.send(session.seal(&plain).unwrap()).await.unwrap();
            }
        }));
        connections.push(participant.await.unwrap());
    }
    Group {
        connections,
        _host: host,
        workers,
    }
}
async fn roundtrip((io, session): &mut Channel, body: &[u8]) {
    io.send(session.seal(body).unwrap()).await.unwrap();
    assert_eq!(
        session.open(&io.receive().await.unwrap().unwrap()).unwrap(),
        body
    );
}
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn one_owner_and_three_participants_over_tls() {
    let server = Server::start(3);
    server.check_diagnostics();
    runtime().block_on(async {
        timeout(Duration::from_secs(30), async {
            let mut group = group(&server, 3, SPACE).await;
            for (i, peer) in group.connections.iter_mut().enumerate() {
                let body = [MARKER, &[i as u8]].concat();
                let (io, session) = &mut *peer;
                let record = session.seal(&body).unwrap();
                io.send(record.clone()).await.unwrap();
                io.send(record).await.unwrap();
                for expected in [body.as_slice(), b"duplicate rejected"] {
                    assert_eq!(
                        session.open(&io.receive().await.unwrap().unwrap()).unwrap(),
                        expected
                    );
                }
                roundtrip(peer, &body).await;
            }
            drop(group.connections);
            for worker in group.workers {
                worker.await.unwrap();
            }
        })
        .await
        .unwrap()
    })
}

#[test]
#[ignore = "run with artifacts/collab-c2b-20261023/measure.py"]
fn secure_load() {
    let server = Server::start(499);
    runtime().block_on(async {
        let (rooms, peers) = if std::env::var("FOLIO_BENCH_ROOMS").as_deref() == Ok("50") { (50, 9) } else { (1, 499) };
        let mut groups = Vec::new();
        for room in 0..rooms {
            groups.push(group(&server, peers, (room as u128 + 1).to_be_bytes()).await);
        }
        println!("BENCH_READY {}", server.pid());
        let mut index = 0;
        let mut body = vec![0x71; 65536];
        for run in 0..3 {
            let mut go = String::new();
            assert!(std::io::stdin().read_line(&mut go).unwrap() > 0);
            body[0] = run;
            let mut count = 0;
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(4) {
                roundtrip(&mut groups[index % rooms].connections[(index / rooms) % peers], &body).await;
                index += 1;
                count += 1;
            }
            println!("BENCH_RUN {count} {}", start.elapsed().as_secs_f64());
        }
        // Keep all sockets resident until the sampler has read the last counters.
        let mut done = String::new();
        let _ = std::io::stdin().read_line(&mut done).unwrap();
    });
}
