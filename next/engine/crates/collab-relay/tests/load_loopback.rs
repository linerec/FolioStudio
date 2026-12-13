//! Controlled TCP adapter for measuring the relay routing core in isolation.
//! The Python driver owns all client sockets. No product server uses this adapter.
mod common;
use common::{Temp, signed};
use folio_collab_relay::registry::Registry;
use sha2::{Digest, Sha256};
use std::io;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const PEERS: u16 = 499;
const BODY: usize = 65536;

async fn accepted(listener: &TcpListener, ticket: &[u8; 32]) -> TcpStream {
    let (mut io, addr) = listener.accept().await.unwrap();
    assert!(addr.ip().is_loopback());
    let mut actual = [0; 32];
    io.read_exact(&mut actual).await.unwrap();
    assert_eq!(&actual, ticket);
    io.set_nodelay(true).unwrap();
    io
}

async fn bench() {
    let directory = Temp::new();
    let mut registry = Registry::open(&directory.0).unwrap();
    let space = [44; 16];
    let (c, key, sig) = signed(space, 4);
    let mut owner = registry.attach(c, key, &sig, 1).unwrap();
    // The private pipe from the driver supplies a new secret for each run.
    let mut secret = [0; 32];
    std::io::Read::read_exact(&mut io::stdin().lock(), &mut secret).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    println!("BENCH_PORT {}", listener.local_addr().unwrap().port());
    let mut host = accepted(&listener, &secret).await;
    let mut tasks = Vec::new();
    for n in 0..PEERS {
        let mut hash = Sha256::new();
        hash.update(secret);
        hash.update(n.to_be_bytes());
        let ticket: [u8; 32] = hash.finalize().into();
        let mut person = [0; 16];
        person[..2].copy_from_slice(&n.to_be_bytes());
        registry
            .ticket(&owner, person, Some(Sha256::digest(ticket).into()), 1)
            .unwrap();
        let mut socket = accepted(&listener, &ticket).await;
        let mut peer = registry.join(space, person, &ticket, 1).unwrap();
        socket.write_all(&[1]).await.unwrap();
        tasks.push(tokio::spawn(async move {
            loop {
                let mut bytes = vec![0; BODY];
                match socket.read_exact(&mut bytes).await {
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                    other => {
                        other.unwrap();
                    }
                }
                peer.send(bytes).unwrap();
                let reply = peer.receive().await.unwrap();
                socket.write_all(&reply).await.unwrap();
            }
        }));
    }
    drop(listener);
    let forwarding = tokio::spawn(async move {
        while let Some((_, route, bytes)) = owner.receive().await {
            host.write_all(&bytes).await.unwrap();
            let mut reply = vec![0; BODY];
            host.read_exact(&mut reply).await.unwrap();
            owner.send(route, reply).unwrap();
        }
    });
    println!("BENCH_READY");
    for task in tasks {
        task.await.unwrap();
    }
    forwarding.abort();
    let _ = forwarding.await;
}

#[test]
#[ignore = "run with artifacts/collab-c2-20261023/measure.py"]
fn loopback_load() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(120), bench())
                .await
                .expect("loopback measurement timeout");
        })
}
