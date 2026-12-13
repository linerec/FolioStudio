//! Mailbox controls. Authentication binds each request to its connection.
use super::{Packet, bad, ready, take};
use crate::{frame::CHUNK_BYTES, transport::Transport};
use std::io;
type Id = [u8; 16];
/// Well-known recipient for deliveries to the registered host.
pub const OWNER_MAILBOX: [u8; 16] = [0xff; 16];

/// Request to the authenticated actor's mailbox.
#[derive(Debug)]
pub enum Request {
    /// Reserve or resume a delivery addressed to a registered recipient.
    Begin {
        /// Intended recipient ID.
        recipient: Id,
        /// Stable sender-assigned delivery ID.
        message: Id,
        /// Complete sealed length in bytes.
        size: u64,
    },
    /// Append a bounded chunk at a known offset.
    Append {
        /// Intended recipient ID.
        recipient: Id,
        /// ID used for the reservation.
        message: Id,
        /// Start of this chunk within the delivery.
        offset: u64,
        /// Sealed envelope bytes.
        chunk: Vec<u8>,
    },
    /// List completed deliveries after the supplied cursor.
    Pending(i64),
    /// Read a chunk belonging to this actor.
    Read {
        /// Cursor returned by the recipient's pending list.
        cursor: i64,
        /// Start of the desired chunk.
        offset: u64,
    },
    /// Confirm receipt after checking and saving the complete envelope.
    Acknowledge(i64),
    /// Look up the original retention deadline of this sender's delivery.
    Expiry {
        /// Intended recipient.
        recipient: Id,
        /// Sender-assigned message ID.
        message: Id,
    },
}

/// Opaque delivery metadata returned to its recipient.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relay-local delivery cursor.
    pub cursor: i64,
    /// Authenticated sender ID.
    pub sender: Id,
    /// Sender-assigned message ID.
    pub message: Id,
    /// Length of the sealed envelope.
    pub bytes: u64,
}

/// Response to one mailbox request. No request can select the authenticated sender.
#[derive(Debug)]
pub enum Reply {
    /// Committed upload offset.
    Offset(u64),
    /// At most 128 rows belonging to this recipient.
    Entries(Vec<Entry>),
    /// Sealed bytes.
    Chunk(Vec<u8>),
    /// Receipt committed.
    Acknowledged,
    /// Storage, quota, address or conflicting upload refused.
    Refused,
    /// Relay-assigned Unix timestamp in seconds.
    ExpiresAt(i64),
}

impl Request {
    pub(super) fn encode(self) -> io::Result<(u16, Vec<u8>)> {
        use Request::*;
        Ok(match self {
            Begin {
                recipient,
                message,
                size,
            } => (20, [&recipient[..], &message, &size.to_be_bytes()].concat()),
            Append {
                recipient,
                message,
                offset,
                chunk,
            } if chunk.len() <= CHUNK_BYTES => (
                21,
                [&recipient[..], &message, &offset.to_be_bytes(), &chunk].concat(),
            ),
            Pending(c) => (22, c.to_be_bytes().to_vec()),
            Read { cursor, offset } => (23, [cursor.to_be_bytes(), offset.to_be_bytes()].concat()),
            Acknowledge(c) => (24, c.to_be_bytes().to_vec()),
            Expiry { recipient, message } => (30, [&recipient[..], &message].concat()),
            _ => return Err(bad()),
        })
    }
    pub(super) fn decode(kind: u16, b: &mut &[u8]) -> io::Result<Self> {
        use Request::*;
        Ok(match kind {
            20 => Begin {
                recipient: take(b)?,
                message: take(b)?,
                size: u64::from_be_bytes(take(b)?),
            },
            21 => {
                let recipient = take(b)?;
                let message = take(b)?;
                let offset = u64::from_be_bytes(take(b)?);
                Append {
                    recipient,
                    message,
                    offset,
                    chunk: chunk(b)?,
                }
            }
            22 => Pending(i64::from_be_bytes(take(b)?)),
            23 => Read {
                cursor: i64::from_be_bytes(take(b)?),
                offset: u64::from_be_bytes(take(b)?),
            },
            24 => Acknowledge(i64::from_be_bytes(take(b)?)),
            30 => Expiry { recipient: take(b)?, message: take(b)? },
            _ => return Err(bad()),
        })
    }
}

fn chunk(b: &mut &[u8]) -> io::Result<Vec<u8>> {
    if b.len() > CHUNK_BYTES {
        return Err(bad());
    }
    Ok(std::mem::take(b).to_vec())
}

impl Reply {
    pub(super) fn encode(self) -> io::Result<(u16, Vec<u8>)> {
        use Reply::*;
        Ok(match self {
            Offset(n) => (25, n.to_be_bytes().to_vec()),
            Entries(rows) if rows.len() <= 128 => {
                let mut b = Vec::with_capacity(rows.len() * 48);
                for row in rows {
                    b.extend(row.cursor.to_be_bytes());
                    b.extend(row.sender);
                    b.extend(row.message);
                    b.extend(row.bytes.to_be_bytes());
                }
                (26, b)
            }
            Chunk(b) if b.len() <= CHUNK_BYTES => (27, b),
            Acknowledged => (28, vec![]),
            Refused => (29, vec![]),
            ExpiresAt(t) => (31, t.to_be_bytes().to_vec()),
            _ => return Err(bad()),
        })
    }
    pub(super) fn decode(kind: u16, b: &mut &[u8]) -> io::Result<Self> {
        use Reply::*;
        Ok(match kind {
            25 => Offset(u64::from_be_bytes(take(b)?)),
            26 if b.len() <= 128 * 48 => {
                let mut rows = vec![];
                while !b.is_empty() {
                    rows.push(Entry {
                        cursor: i64::from_be_bytes(take(b)?),
                        sender: take(b)?,
                        message: take(b)?,
                        bytes: u64::from_be_bytes(take(b)?),
                    });
                }
                Entries(rows)
            }
            27 => Chunk(chunk(b)?),
            28 => Acknowledged,
            29 => Refused,
            31 => ExpiresAt(i64::from_be_bytes(take(b)?)),
            _ => return Err(bad()),
        })
    }
}

/// Participant mailbox connection, including while the owner is offline.
pub struct Mailbox<T>(Option<T>);
impl<T: Transport> Mailbox<T> {
    /// Authenticates to a trusted relay with a person-specific ticket.
    pub async fn connect(mut io: T, space: Id, person: Id, ticket: [u8; 32]) -> io::Result<Self> {
        Packet::Mailbox(space, person, ticket).send(&mut io).await?;
        ready(&mut io).await?;
        Ok(Self(Some(io)))
    }
    /// Sends one request and receives the corresponding reply. Reconnect after cancellation
    /// or a transport error so a late reply cannot be mistaken for another request's result.
    pub async fn request(&mut self, req: Request) -> io::Result<Reply> {
        let mut io = self.0.take().ok_or(io::ErrorKind::NotConnected)?;
        Packet::Mail(req).send(&mut io).await?;
        match Packet::receive(&mut io).await? {
            Packet::MailResult(reply) => {
                self.0 = Some(io);
                Ok(reply)
            }
            _ => Err(bad()),
        }
    }
}
