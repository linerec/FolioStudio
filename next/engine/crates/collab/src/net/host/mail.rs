//! A relay delivery goes through the same authorization and durable inbox as a live request.
use super::document::asset;
use super::{Host, Shared, missing};
use crate::net::{assets::Receiver, mail_asset::Transfer, mail_pieces};
use folio_collab_proto::device::DevicePin;
use folio_collab_proto::{
    envelope::Address,
    frame::CHUNK_BYTES,
    relay::{
        Host as Registered,
        mail::{Entry, OWNER_MAILBOX, Reply, Request},
    },
};
use serde_json::Value;
use std::{io, sync::Arc};

pub(super) async fn drain(
    owner: &mut Registered,
    host: &Arc<Host>,
    shared: &Arc<Shared>,
    cursor: &mut i64,
) -> io::Result<()> {
    let Reply::Entries(entries) = owner.mail(Request::Pending(*cursor)).await? else {
        return Err(missing());
    };
    if entries.is_empty() {
        *cursor = 0;
        return Ok(());
    }
    for entry in entries.into_iter().take(4) {
        *cursor = entry.cursor;
        if entry.bytes > crate::net::mail_asset::MAX_BYTES * 2 || entry.bytes <= 32 {
            continue;
        }
        let Reply::Chunk(bytes) = owner
            .mail(Request::Read {
                cursor: entry.cursor,
                offset: 0,
            })
            .await?
        else {
            continue;
        };
        if bytes.len() as u64 != entry.bytes.min(CHUNK_BYTES as u64) {
            continue;
        }
        let cursor = entry.cursor;
        let applied = apply_entry(owner, host, shared, &entry, &bytes).await;
        if applied.is_ok()
            && !matches!(
                owner.mail(Request::Acknowledge(cursor)).await?,
                Reply::Acknowledged
            )
        {
            return Err(missing());
        }
    }
    Ok(())
}
async fn apply_entry(
    owner: &mut Registered,
    host: &Host,
    state: &Arc<Shared>,
    entry: &Entry,
    bytes: &[u8],
) -> io::Result<()> {
    let id = folio_project::util::hex(bytes.get(..32).ok_or_else(missing)?);
    let pin = device(state, entry, &id)?;
    let address = Address {
        space: host.space,
        sender: entry.sender,
        recipient: OWNER_MAILBOX,
        message: entry.message,
    };
    let first = address.open(&host.keys, &pin, &bytes[32..])?;
    // A document request larger than one envelope arrives as sealed pieces, one per relay chunk.
    if mail_pieces::is_piece(&first) {
        let whole = read_whole(owner, entry, bytes.to_vec()).await?;
        let plain = mail_pieces::open(&address, &host.keys, &pin, &whole)?;
        return deliver(state, entry, id, &plain).await;
    }
    if Transfer::is_asset(&first) {
        let (transfer, _, _) = Transfer::unpack(&first, 0)?;
        if transfer.wire_size()? != entry.bytes {
            return Err(missing());
        }
        let (req, mut reference) =
            asset::authorize(state.clone(), &id, &transfer.request()).await?;
        if !Receiver::existing(&state.root, &transfer.offer, &reference)? {
            let mut receiver = Receiver::open(
                &state.root,
                transfer.offer.clone(),
                &reference,
                transfer.offer.bytes,
            )?;
            let capacity = transfer.capacity()?;
            let mut wire_offset = receiver.offset() / capacity * CHUNK_BYTES as u64;
            let mut buffer = Vec::with_capacity(CHUNK_BYTES);
            let mut chunks = 0;
            while receiver.offset() < transfer.offer.bytes {
                if chunks == 8 {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                chunks += 1;
                let next;
                let plain = if wire_offset == 0 {
                    &first
                } else {
                    let Reply::Chunk(wire) = owner
                        .mail(Request::Read {
                            cursor: entry.cursor,
                            offset: wire_offset,
                        })
                        .await?
                    else {
                        return Err(missing());
                    };
                    if wire.get(..32) != Some(pin.fingerprint().as_slice()) {
                        return Err(missing());
                    }
                    next = address.open(&host.keys, &pin, &wire[32..])?;
                    &next
                };
                let (same, offset, data) = Transfer::unpack(plain, wire_offset)?;
                if same != transfer {
                    return Err(missing());
                }
                let mut rest = data
                    .get((receiver.offset() + buffer.len() as u64 - offset) as usize..)
                    .ok_or_else(missing)?;
                while !rest.is_empty() {
                    let want =
                        (transfer.offer.bytes - receiver.offset()).min(CHUNK_BYTES as u64) as usize;
                    let take = rest.len().min(want - buffer.len());
                    buffer.extend_from_slice(&rest[..take]);
                    rest = &rest[take..];
                    if buffer.len() == want {
                        receiver.append(receiver.offset(), &buffer)?;
                        buffer.clear();
                    }
                }
                wire_offset += CHUNK_BYTES as u64;
            }
            state.files.finish_transfer(receiver, &mut reference)?;
        }
        return asset::commit(state.clone(), &id, req, reference).await;
    }
    if entry.bytes != bytes.len() as u64 {
        return Err(missing());
    }
    deliver(state, entry, id, &first).await
}
/// Largest relay entry read for one document request (the pieces of `mail_pieces::MAX_PLAINTEXT`).
pub(super) const DOCUMENT_MAIL_BYTES: u64 = 4 * CHUNK_BYTES as u64;
/// Reads the remaining chunks of one mailbox entry after `first`, which starts at offset 0.
pub(super) async fn read_whole(owner: &mut Registered, entry: &Entry, first: Vec<u8>) -> io::Result<Vec<u8>> {
    if entry.bytes > DOCUMENT_MAIL_BYTES || first.is_empty() {
        return Err(missing());
    }
    let mut whole = first;
    while (whole.len() as u64) < entry.bytes {
        let Reply::Chunk(chunk) = owner
            .mail(Request::Read {
                cursor: entry.cursor,
                offset: whole.len() as u64,
            })
            .await?
        else {
            return Err(missing());
        };
        if chunk.is_empty() || chunk.len() > CHUNK_BYTES {
            return Err(missing());
        }
        whole.extend_from_slice(&chunk);
    }
    if whole.len() as u64 != entry.bytes {
        return Err(missing());
    }
    Ok(whole)
}
async fn deliver(state: &Arc<Shared>, entry: &Entry, id: String, plain: &[u8]) -> io::Result<()> {
    let req: Value = serde_json::from_slice(plain)?;
    if !matches!(
        req["cmd"].as_str(),
        Some("collab.changes.send" | "collab.chat.send" | "collab.chat.markRead" | "collab.submit")
    ) {
        return Err(missing());
    }
    let shared = state.clone();
    let person = folio_project::util::hex(&entry.sender);
    tokio::task::spawn_blocking(move || shared.peer(&person, &id, &req)).await??;
    Ok(())
}
fn device(state: &Arc<Shared>, entry: &Entry, id: &str) -> io::Result<DevicePin> {
    let person = folio_project::util::hex(&entry.sender);
    let pin = {
        let store = state.storage()?;
        store.usable()?;
        if store.record.host_change(id).is_some() || !store
            .record
            .state
            .space
            .devices
            .get(id)
            .is_some_and(|d| d.allowed && d.person == person)
        {
            return Err(missing());
        }
        store.pin(id)?
    };
    Ok(pin)
}
