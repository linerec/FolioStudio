use super::{MARKER, SPACE, Server, keys, runtime};
use folio_collab_proto::{
    envelope::Address,
    relay::{
        Host,
        mail::{Mailbox, Reply, Request},
    },
};
use folio_collab_relay::registry::OWNER_MAILBOX;
use sha2::{Digest, Sha256};

#[test]
fn sealed_delivery_while_host_is_offline() {
    let server = Server::start(1);
    runtime().block_on(deliver(&server));
}

async fn deliver(server: &Server) {
    let owner = keys();
    let peer = keys();
    let person = [1; 16];
    let ticket = [0x55; 32];
    let mut host = Host::connect(server.connect().await, SPACE, &owner)
        .await
        .unwrap();
    host.ticket(person, Some(Sha256::digest(ticket).into()))
        .await
        .unwrap();
    drop(host);
    let address = Address {
        space: SPACE,
        sender: person,
        recipient: OWNER_MAILBOX,
        message: [3; 16],
    };
    let sealed = address.seal(&peer, &owner.pin(), MARKER).unwrap();
    let size = sealed.len() as u64;
    let mut mailbox = Mailbox::connect(server.connect().await, SPACE, person, ticket)
        .await
        .unwrap();
    let start = mailbox
        .request(Request::Begin {
            recipient: OWNER_MAILBOX,
            message: address.message,
            size,
        })
        .await
        .unwrap();
    assert!(matches!(start, Reply::Offset(0)));
    let expiry = mailbox.request(Request::Expiry {
        recipient: OWNER_MAILBOX, message: address.message,
    }).await.unwrap();
    let Reply::ExpiresAt(expiry) = expiry else { panic!("expected expiry from the relay") };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((now - 60..=now).contains(&(expiry - folio_collab_relay::mailbox::RETENTION_SECS)));
    let appended = mailbox
        .request(Request::Append {
            recipient: OWNER_MAILBOX,
            message: address.message,
            offset: 0,
            chunk: sealed.clone(),
        })
        .await
        .unwrap();
    assert!(matches!(appended, Reply::Offset(n) if n == size));
    let mut host = Host::connect(server.connect().await, SPACE, &owner)
        .await
        .unwrap();
    let Reply::Entries(rows) = host.mail(Request::Pending(0)).await.unwrap() else {
        panic!("expected delivery list")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sender, person);
    assert_eq!(rows[0].message, address.message);
    let cursor = rows[0].cursor;
    assert!(matches!(
        mailbox
            .request(Request::Read { cursor, offset: 0 })
            .await
            .unwrap(),
        Reply::Refused
    ));
    let Reply::Chunk(mut wire) = host
        .mail(Request::Read { cursor, offset: 0 })
        .await
        .unwrap()
    else {
        panic!("expected envelope")
    };
    assert_eq!(wire, sealed);
    assert!(!wire.windows(MARKER.len()).any(|s| s == MARKER));
    assert_eq!(address.open(&owner, &peer.pin(), &wire).unwrap(), MARKER);
    wire[0] ^= 1;
    assert!(address.open(&owner, &peer.pin(), &wire).is_err());
    assert!(matches!(
        host.mail(Request::Acknowledge(cursor)).await.unwrap(),
        Reply::Acknowledged
    ));
    assert!(
        matches!(host.mail(Request::Pending(0)).await.unwrap(),Reply::Entries(v) if v.is_empty())
    );
    host.ticket(person, None).await.unwrap();
    assert!(mailbox.request(Request::Pending(0)).await.is_err());
}
