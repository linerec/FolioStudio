use super::Service;
use folio_collab_proto::{registration::Challenge, relay::Packet, transport::Transport};
use folio_collab_relay::routes::{Owner, Peer};
use std::{
    future::{Future, poll_fn},
    io,
    pin::pin,
    sync::Arc,
    task::Poll,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{sleep, timeout};

pub(super) fn now() -> io::Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs() as i64)
}
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
pub(super) enum Connection {
    Owner(Owner),
    Peer(Peer),
    Mailbox {
        space: [u8; 16],
        person: [u8; 16],
        ticket: [u8; 32],
    },
}
async fn admit(
    io: &mut impl Transport,
    service: &Arc<Service>,
) -> io::Result<([u8; 16], Connection)> {
    let request = Packet::receive(io).await?;
    let (space, conn) = match request {
        Packet::Register(space) => {
            let challenge = Challenge::new(space)?;
            Packet::Challenge(challenge.nonce()).send(io).await?;
            let Packet::Proof(key, sig) = Packet::receive(io).await? else {
                return Err(denied());
            };
            let owner = service
                .storage(move |service| {
                    service
                        .registry
                        .lock()
                        .unwrap()
                        .attach(challenge, key, &sig, now()?)
                        .map_err(|_| denied())
                })
                .await?;
            (space, Connection::Owner(owner))
        }
        Packet::Mailbox(space, person, ticket) | Packet::Join(space, person, ticket) => {
            let mailbox = matches!(request, Packet::Mailbox(..));
            let decision = service
                .storage(move |s| {
                    let mut registry = s.registry.lock().unwrap();
                    let time = now()?;
                    if let Some(region) = registry
                        .destination(space, person, &ticket, time)
                        .map_err(|_| denied())?
                    {
                        return Ok(Err(region));
                    }
                    Ok(Ok(if mailbox {
                        Connection::Mailbox {
                            space,
                            person,
                            ticket,
                        }
                    } else {
                        Connection::Peer(
                            registry
                                .join(space, person, &ticket, time)
                                .map_err(|_| denied())?,
                        )
                    }))
                })
                .await?;
            match decision {
                Ok(conn) => (space, conn),
                Err(region) => {
                    Packet::Moved(region).send(io).await?;
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
            }
        }
        _ => return Err(denied()),
    };
    Packet::Ready.send(io).await?;
    Ok((space, conn))
}

impl Connection {
    async fn outbound(&mut self) -> io::Result<Packet> {
        match self {
            Self::Owner(owner) => owner.next_event().await.map(|e| match e {
                folio_collab_relay::routes::OwnerEvent::Data(id, r, b) => {
                    Packet::Incoming(id, r, b)
                }
                folio_collab_relay::routes::OwnerEvent::Closed(r) => Packet::Unavailable(r),
            }),
            Self::Peer(peer) => peer.receive().await.map(Packet::Data),
            Self::Mailbox { .. } => std::future::pending().await,
        }
        .ok_or_else(|| io::ErrorKind::BrokenPipe.into())
    }
    fn storage(&self, packet: Packet, service: &Service) -> io::Result<Packet> {
        match (self, packet) {
            (actor, Packet::Mail(req)) => Ok(Packet::MailResult(super::mail::handle(
                service, actor, req,
            )?)),
            (Self::Owner(owner), Packet::MoveRegion(region)) => {
                // Use the mailbox operation's lock order to close the last-append race.
                let mut registry = service.registry.lock().unwrap();
                let now = now()?;
                if service
                    .mailbox
                    .lock()
                    .unwrap()
                    .has_deliveries(owner.space(), now)
                    .map_err(io::Error::other)?
                {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "mailbox has pending deliveries",
                    ));
                }
                registry
                    .move_region(owner, &region, now)
                    .map_err(|_| denied())?;
                Ok(Packet::MoveSaved)
            }
            (Self::Owner(owner), Packet::Ticket(id, digest)) => {
                service
                    .registry
                    .lock()
                    .unwrap()
                    .ticket(owner, id, digest, now()?)
                    .map_err(|_| denied())?;
                Ok(Packet::TicketSaved(id))
            }
            _ => Err(denied()),
        }
    }
    async fn forward(&self, packet: Packet) -> io::Result<Option<Packet>> {
        match (self, packet) {
            (Self::Owner(owner), Packet::Close(route)) => {
                owner.close(route);
                Ok(None)
            }
            (Self::Owner(owner), Packet::Outgoing(route, bytes)) => Ok(timeout(
                Duration::from_secs(15),
                owner.send_wait(route, bytes),
            )
            .await?
            .err()
            .map(|_| Packet::Unavailable(route))),
            (Self::Peer(peer), Packet::Data(bytes)) => {
                timeout(Duration::from_secs(15), peer.send_wait(bytes)).await??;
                Ok(None)
            }
            _ => Err(denied()),
        }
    }
}
enum Event {
    Read(Packet),
    Write(Packet),
}

pub(super) async fn run(io: &mut impl Transport, service: &Arc<Service>) -> io::Result<()> {
    let (space, mut conn) = timeout(Duration::from_secs(15), admit(io, service)).await??;
    let mut prefer_read = true;
    loop {
        let event = {
            let mut read = pin!(Packet::receive(io));
            let mut outbound = pin!(conn.outbound());
            poll_fn(|cx| {
                if prefer_read {
                    if let Poll::Ready(r) = read.as_mut().poll(cx) {
                        return Poll::Ready(r.map(Event::Read));
                    }
                }
                if let Poll::Ready(r) = outbound.as_mut().poll(cx) {
                    return Poll::Ready(r.map(Event::Write));
                }
                if !prefer_read {
                    if let Poll::Ready(r) = read.as_mut().poll(cx) {
                        return Poll::Ready(r.map(Event::Read));
                    }
                }
                Poll::Pending
            })
            .await?
        };
        prefer_read = matches!(event, Event::Write(_));
        let write = match event {
            Event::Read(packet) => {
                let size = match &packet {
                    Packet::Data(b) | Packet::Outgoing(_, b) => b.len(),
                    Packet::Mail(folio_collab_proto::relay::mail::Request::Append {
                        chunk,
                        ..
                    }) => chunk.len(),
                    _ => 0,
                };
                if size > 0 {
                    while !service.gate.lock().unwrap().transfer(space, size as u64) {
                        sleep(Duration::from_millis(50)).await
                    }
                }
                if matches!(
                    packet,
                    Packet::Ticket(..) | Packet::Mail(_) | Packet::MoveRegion(_)
                ) {
                    let (actor, reply) = service
                        .storage(move |service| {
                            let reply = conn.storage(packet, service)?;
                            Ok((conn, reply))
                        })
                        .await?;
                    conn = actor;
                    Some(reply)
                } else {
                    conn.forward(packet).await?
                }
            }
            Event::Write(packet) => Some(packet),
        };
        if let Some(packet) = write {
            if let Packet::MailResult(folio_collab_proto::relay::mail::Reply::Chunk(chunk)) =
                &packet
            {
                while !service
                    .gate
                    .lock()
                    .unwrap()
                    .transfer(space, chunk.len() as u64)
                {
                    sleep(Duration::from_millis(50)).await;
                }
            }
            timeout(Duration::from_secs(15), packet.send(io)).await??;
        }
    }
}
