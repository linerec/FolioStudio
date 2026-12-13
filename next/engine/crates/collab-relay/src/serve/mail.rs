use super::{
    Service,
    routing::{Connection, now},
};
use folio_collab_proto::relay::mail::{Entry, Reply, Request};
use folio_collab_relay::mailbox::access::Access;
use std::{io, sync::Arc, time::Duration};

pub(super) fn handle(service: &Service, actor: &Connection, req: Request) -> io::Result<Reply> {
    // Hold the registry grant through this single storage operation so a revoked
    // ticket cannot race a read, append or acknowledgement.
    let mut registry = service.registry.lock().unwrap();
    let mut store = service.mailbox.lock().unwrap();
    let now = now()?;
    let access = match actor {
        Connection::Owner(owner) => Access::owner(&registry, &mut store, owner, now),
        Connection::Mailbox {
            space,
            person,
            ticket,
        } => Access::participant(&mut registry, &mut store, *space, *person, ticket, now),
        Connection::Peer(_) => return Err(io::ErrorKind::PermissionDenied.into()),
    }
    .map_err(|_| io::ErrorKind::PermissionDenied)?;
    let reply = match req {
        Request::Begin {
            recipient,
            message,
            size,
        } => access.begin(recipient, message, size).map(Reply::Offset),
        Request::Append {
            recipient,
            message,
            offset,
            chunk,
        } => access
            .append(recipient, message, offset, &chunk)
            .map(Reply::Offset),
        Request::Pending(after) => access.pending(after).map(|rows| {
            Reply::Entries(
                rows.into_iter()
                    .map(|r| Entry {
                        cursor: r.cursor,
                        sender: r.sender,
                        message: r.message,
                        bytes: r.bytes,
                    })
                    .collect(),
            )
        }),
        Request::Read { cursor, offset } => access.read(cursor, offset).map(Reply::Chunk),
        Request::Acknowledge(cursor) => access.acknowledge(cursor).map(|()| Reply::Acknowledged),
        Request::Expiry { recipient, message } => access.expiry(recipient, message).map(Reply::ExpiresAt),
    };
    Ok(reply.unwrap_or(Reply::Refused))
}

pub(super) async fn maintain(service: Arc<Service>) {
    loop {
        if let Ok(time) = now() {
            if service
                .storage(move |s| {
                    s.registry
                        .lock()
                        .unwrap()
                        .prune(time)
                        .map_err(io::Error::other)
                })
                .await
                .is_err()
            {
                eprintln!("relay registry maintenance failed");
            }
            loop {
                let result = service
                    .storage(move |s| {
                        s.mailbox
                            .lock()
                            .unwrap()
                            .prune(time)
                            .map_err(io::Error::other)
                    })
                    .await;
                match result {
                    Ok(128) => tokio::task::yield_now().await,
                    Ok(_) => break,
                    Err(_) => {
                        eprintln!("relay mailbox maintenance failed");
                        break;
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
