//! Version-one relay controls. The relay treats the routed body as opaque.
use crate::{device::DeviceKeys, frame::Frame, transport::Transport};
use std::io;
mod host;
pub mod mail;
pub use host::{Host, Route};

/// Identifiers and controls carried in the V1 CBOR envelope.
#[derive(Debug)]
pub enum Packet {
    /// Open an owner registration.
    Register([u8; 16]),
    /// Fresh server nonce.
    Challenge([u8; 32]),
    /// Owner verification key and signature.
    Proof([u8; 32], [u8; 64]),
    /// Connection admitted.
    Ready,
    /// Record the destination region on the old relay after the host drains its mailbox.
    MoveRegion(String),
    /// Durable migration marker written.
    MoveSaved,
    /// Return only to a participant with a valid ticket.
    Moved(String),
    /// Set a ticket digest or revoke it.
    Ticket([u8; 16], Option<[u8; 32]>),
    /// Ticket change committed.
    TicketSaved([u8; 16]),
    /// Authenticate a participant with a per-person ticket.
    Join([u8; 16], [u8; 16], [u8; 32]),
    /// Participant side of the opaque channel.
    Data(Vec<u8>),
    /// Relay-assigned person and route on a message to the owner.
    Incoming([u8; 16], u64, Vec<u8>),
    /// Owner response to one route.
    Outgoing(u64, Vec<u8>),
    /// The selected route was closed or its queue full.
    Unavailable(u64),
    /// Owner requests the closure of one route.
    Close(u64),
    /// Opens the participant mailbox even when the owner is offline.
    Mailbox([u8; 16], [u8; 16], [u8; 32]),
    /// Connection-authenticated mailbox request.
    Mail(mail::Request),
    /// Reply on the requesting connection.
    MailResult(mail::Reply),
}

/// Region identifiers select an entry in the signed directory. Never follow a relay-supplied URL.
pub fn valid_region(region: &str) -> bool {
    (1..=64).contains(&region.len())
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Authenticated admission was redirected to another signed-directory region.
#[derive(Debug)]
pub struct MovedRegion(pub String);
impl std::fmt::Display for MovedRegion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for MovedRegion {}

fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn take<const N: usize>(b: &mut &[u8]) -> io::Result<[u8; N]> {
    let (v, r) = b.split_first_chunk().ok_or_else(bad)?;
    *b = r;
    Ok(*v)
}

impl Packet {
    /// Sends one typed relay control.
    pub async fn send(self, io: &mut impl Transport) -> io::Result<()> {
        use Packet::*;
        let (kind, body) = match self {
            Register(id) => (1, id.to_vec()),
            Challenge(n) => (2, n.to_vec()),
            Proof(key, sig) => (3, [&key[..], &sig].concat()),
            Ready => (4, vec![]),
            MoveRegion(s) if valid_region(&s) => (14, s.into_bytes()),
            MoveSaved => (15, vec![]),
            Moved(s) if valid_region(&s) => (16, s.into_bytes()),
            MoveRegion(_) | Moved(_) => return Err(bad()),
            Ticket(id, digest) => {
                let mut b = id.to_vec();
                if let Some(d) = digest {
                    b.extend(d);
                }
                (5, b)
            }
            TicketSaved(id) => (6, id.to_vec()),
            Join(space, id, t) => (7, [&space[..], &id, &t].concat()),
            Data(b) => (8, b),
            Incoming(id, r, b) => (9, [&id[..], &r.to_be_bytes(), &b].concat()),
            Outgoing(r, b) => (10, [&r.to_be_bytes()[..], &b].concat()),
            Unavailable(r) => (11, r.to_be_bytes().to_vec()),
            Close(r) => (12, r.to_be_bytes().to_vec()),
            Mailbox(space, id, t) => (13, [&space[..], &id, &t].concat()),
            Mail(req) => req.encode()?,
            MailResult(reply) => reply.encode()?,
        };
        io.send(
            Frame {
                kind,
                payload: &body,
            }
            .encode()?,
        )
        .await
    }
    /// Receives a complete control and checks all fixed-size fields.
    pub async fn receive(io: &mut impl Transport) -> io::Result<Self> {
        let bytes = io.receive().await?.ok_or(io::ErrorKind::UnexpectedEof)?;
        let Frame { kind, payload: b } = Frame::decode(&bytes)?;

        let mut b = b;
        use Packet::*;
        let packet = match kind {
            1 => Register(take(&mut b)?),
            2 => Challenge(take(&mut b)?),
            3 => Proof(take(&mut b)?, take(&mut b)?),
            4 => Ready,
            5 => {
                let id = take(&mut b)?;
                Ticket(
                    id,
                    if b.is_empty() {
                        None
                    } else {
                        Some(take(&mut b)?)
                    },
                )
            }
            6 => TicketSaved(take(&mut b)?),
            7 => Join(take(&mut b)?, take(&mut b)?, take(&mut b)?),
            8 => return Ok(Data(b.to_vec())),
            9 => {
                return Ok(Incoming(
                    take(&mut b)?,
                    u64::from_be_bytes(take(&mut b)?),
                    b.to_vec(),
                ));
            }
            10 => return Ok(Outgoing(u64::from_be_bytes(take(&mut b)?), b.to_vec())),
            11 => Unavailable(u64::from_be_bytes(take(&mut b)?)),
            12 => Close(u64::from_be_bytes(take(&mut b)?)),
            13 => Mailbox(take(&mut b)?, take(&mut b)?, take(&mut b)?),
            14 | 16 => {
                let region = std::str::from_utf8(b).map_err(|_| bad())?;
                if !valid_region(region) {
                    return Err(bad());
                }
                return Ok(if kind == 14 {
                    MoveRegion(region.into())
                } else {
                    Moved(region.into())
                });
            }
            15 => MoveSaved,
            20..=24 | 30 => Mail(mail::Request::decode(kind, &mut b)?),
            25..=29 | 31 => MailResult(mail::Reply::decode(kind, &mut b)?),
            _ => return Err(bad()),
        };
        if !b.is_empty() {
            return Err(bad());
        }
        Ok(packet)
    }
}

/// Signs a fresh challenge. On success the transport can exchange owner controls.
pub async fn register(
    io: &mut impl Transport,
    space: [u8; 16],
    keys: &DeviceKeys,
) -> io::Result<()> {
    Packet::Register(space).send(io).await?;
    let Packet::Challenge(n) = Packet::receive(io).await? else {
        return Err(bad());
    };
    Packet::Proof(keys.pin().signing(), keys.relay_signature(&space, &n))
        .send(io)
        .await?;
    ready(io).await
}
async fn ready(io: &mut impl Transport) -> io::Result<()> {
    match Packet::receive(io).await? {
        Packet::Ready => Ok(()),
        Packet::Moved(s) => Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            MovedRegion(s),
        )),
        _ => Err(bad()),
    }
}

/// A routed participant transport suitable for the end-to-end handshake.
pub struct Participant<T>(T);
impl<T: Transport> Participant<T> {
    /// Exchanges the ticket over a verified relay connection.
    pub async fn join(
        mut io: T,
        space: [u8; 16],
        person: [u8; 16],
        ticket: [u8; 32],
    ) -> io::Result<Self> {
        Packet::Join(space, person, ticket).send(&mut io).await?;
        ready(&mut io).await?;
        Ok(Self(io))
    }
}
impl<T: Transport + Send> Transport for Participant<T> {
    async fn send(&mut self, bytes: Vec<u8>) -> io::Result<()> {
        Packet::Data(bytes).send(&mut self.0).await
    }
    async fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        match Packet::receive(&mut self.0).await {
            Ok(Packet::Data(b)) => Ok(Some(b)),
            Ok(_) => Err(bad()),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e),
        }
    }
}
