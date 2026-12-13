//! Exercises offline delivery using a test TCP carrier and synthetic opaque bodies.
mod common;
use common::{Temp, sign_nonce};
use folio_collab_proto::{
    frame::{Frame, MAX_FRAME},
    registration::Challenge,
};
use folio_collab_relay::{
    mailbox::{Error, Id, Limits, Mailbox, RETENTION_SECS, access::Access},
    registry::{OWNER_MAILBOX, Registry},
    routes::Owner,
};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

struct Link {
    client: TcpStream,
    relay: TcpStream,
}

impl Link {
    fn open(listener: &TcpListener) -> Self {
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (relay, addr) = listener.accept().unwrap();
        assert_eq!(addr, client.local_addr().unwrap());
        for s in [&relay, &client] {
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            s.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
            s.set_nodelay(true).unwrap();
        }
        Self { client, relay }
    }
    fn claim(&mut self, data: &[u8]) -> Vec<u8> {
        copy_frame(&mut self.client, &mut self.relay, data)
    }
    fn reply(&mut self, data: &[u8]) -> Vec<u8> {
        copy_frame(&mut self.relay, &mut self.client, data)
    }
    fn register(&mut self, reg: &mut Registry, space: Id, now: i64) -> Owner {
        let c = Challenge::new(space).unwrap();
        let nonce = self.reply(&c.nonce()).try_into().unwrap();
        let (key, sig) = sign_nonce(space, 2, nonce);
        let key = self.claim(&key).try_into().unwrap();
        reg.attach(c, key, &self.claim(&sig), now).unwrap()
    }
}

fn copy_frame(tx: &mut TcpStream, rx: &mut TcpStream, payload: &[u8]) -> Vec<u8> {
    let wire = Frame { kind: 1, payload }.encode().unwrap();
    tx.write_all(&(wire.len() as u32).to_be_bytes()).unwrap();
    tx.write_all(&wire).unwrap();
    let mut size = [0; 4];
    rx.read_exact(&mut size).unwrap();
    let size = u32::from_be_bytes(size) as usize;
    assert!(size <= MAX_FRAME);
    let mut received = vec![0; size];
    rx.read_exact(&mut received).unwrap();
    Frame::decode(&received).unwrap().payload.to_vec()
}

#[test]
fn three_participants_send_while_owner_offline_and_receive_only_their_mail() {
    let tmp = Temp::new();
    let mut reg = Registry::open(&tmp.0).unwrap();
    let mut store = Mailbox::open(
        &tmp.0,
        Limits {
            bytes: 24,
            entries: 6,
        },
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let space = [4; 16];
    let mut host = Link::open(&listener);
    let owner = host.register(&mut reg, space, 1);
    assert!(reg.ticket(&owner, OWNER_MAILBOX, Some([0; 32]), 1).is_err());
    let mut clients = Vec::new();
    for n in 1..=3 {
        let person = [n; 16];
        let ticket = [n; 32];
        let digest = host.claim(&Sha256::digest(ticket)).try_into().unwrap();
        reg.ticket(&owner, person, Some(digest), 2).unwrap();
        let bytes = host.claim(&[n + 10; 4]);
        Access::owner(&reg, &mut store, &owner, 3)
            .unwrap()
            .begin(person, person, 4)
            .unwrap();
        Access::owner(&reg, &mut store, &owner, 3)
            .unwrap()
            .append(person, person, 0, &bytes)
            .unwrap();
        clients.push((Link::open(&listener), person, ticket));
    }
    drop(owner);
    drop(host);
    let (challenge, fake_key, signature) = common::signed(space, 99);
    assert!(reg.attach(challenge, fake_key, &signature, 4).is_err());
    for (client, person, ticket) in &mut clients {
        let n = person[0];
        let ticket = client.claim(ticket).try_into().unwrap();
        let body = client.claim(&[n; 4]);
        // Each operation obtains a fresh grant. A participant cannot send to another participant.
        macro_rules! access {
            () => {
                Access::participant(&mut reg, &mut store, space, *person, &ticket, 4).unwrap()
            };
        }
        assert!(access!().begin([1; 16], *person, 4).is_err());
        access!().begin(OWNER_MAILBOX, *person, 4).unwrap();
        access!().append(OWNER_MAILBOX, *person, 0, &body).unwrap();
        let mail = access!().pending(0).unwrap();
        assert_eq!(mail.len(), 1);
        assert_eq!(
            client.reply(&access!().read(mail[0].cursor, 0).unwrap()),
            [n + 10; 4]
        );
    }
    let (_, person, ticket) = &clients[0];
    assert!(Access::participant(&mut reg, &mut store, space, *person, &[9; 32], 5).is_err());
    assert!(matches!(
        Access::participant(&mut reg, &mut store, space, *person, ticket, 5)
            .unwrap()
            .begin(OWNER_MAILBOX, [99; 16], 1),
        Err(Error::Limit)
    ));
    let mut host = Link::open(&listener);
    let owner = host.register(&mut reg, space, 6);
    let inbox = Access::owner(&reg, &mut store, &owner, 6)
        .unwrap()
        .pending(0)
        .unwrap();
    assert_eq!(inbox.len(), 3);
    for mail in inbox {
        let bytes = Access::owner(&reg, &mut store, &owner, 6)
            .unwrap()
            .read(mail.cursor, 0)
            .unwrap();
        assert_eq!(host.reply(&bytes), [mail.sender[0]; 4]);
        Access::owner(&reg, &mut store, &owner, 6)
            .unwrap()
            .acknowledge(mail.cursor)
            .unwrap();
    }
    assert_eq!(store.prune(3 + RETENTION_SECS).unwrap(), 3);
}
