//! Relay mail for a document request larger than one sealed envelope.
//!
//! One relay chunk holds one signed envelope (`MAX_CONTENT`). A request that does not fit is split
//! into pieces; each piece is sealed and signed on its own under the same delivery address, and
//! the wires are concatenated so that piece `n` starts at relay offset `n * CHUNK_BYTES`.
//! Each piece carries the total plaintext length and its own offset, so a relay that drops,
//! repeats, reorders or truncates pieces is detected. A request that fits keeps the single
//! envelope format, unchanged.
use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    envelope::{Address, MAX_CONTENT},
    frame::CHUNK_BYTES,
};
use std::io;

const MAGIC: &[u8; 8] = b"FolioDP1";
const HEADER: usize = MAGIC.len() + 4 + 4;
const FINGERPRINT: usize = 32;
/// Plaintext that fits one envelope after the sender fingerprint in front of the wire.
pub const SINGLE: usize = MAX_CONTENT - FINGERPRINT;
const PIECE: usize = SINGLE - HEADER;
/// The largest request accepted in pieces (four relay chunks).
pub const MAX_PLAINTEXT: usize = 4 * PIECE;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid mail pieces")
}

/// The wire for one mailbox delivery: the sender fingerprint and a sealed envelope per piece.
pub fn seal(address: &Address, keys: &DeviceKeys, host: &DevicePin, plaintext: &[u8]) -> io::Result<Vec<u8>> {
    let fingerprint = keys.pin().fingerprint();
    if plaintext.len() <= SINGLE {
        let mut wire = fingerprint.to_vec();
        wire.extend(address.seal(keys, host, plaintext)?);
        return Ok(wire);
    }
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(bad());
    }
    let total = u32::try_from(plaintext.len()).map_err(|_| bad())?;
    let mut wire = Vec::with_capacity(plaintext.len().div_ceil(PIECE) * CHUNK_BYTES);
    for (n, piece) in plaintext.chunks(PIECE).enumerate() {
        let mut content = Vec::with_capacity(HEADER + piece.len());
        content.extend_from_slice(MAGIC);
        content.extend_from_slice(&total.to_be_bytes());
        content.extend_from_slice(&((n * PIECE) as u32).to_be_bytes());
        content.extend_from_slice(piece);
        let start = wire.len();
        wire.extend_from_slice(&fingerprint);
        wire.extend(address.seal(keys, host, &content)?);
        debug_assert!(wire.len() - start <= CHUNK_BYTES);
    }
    Ok(wire)
}

/// True when the opened first envelope is a piece of a larger request.
pub fn is_piece(first: &[u8]) -> bool {
    first.starts_with(MAGIC)
}

/// Opens a complete delivery wire (all relay chunks) and returns the request plaintext.
/// Every piece must come from the same sender device as the first.
pub fn open(address: &Address, keys: &DeviceKeys, sender: &DevicePin, wire: &[u8]) -> io::Result<Vec<u8>> {
    let fingerprint = sender.fingerprint();
    let mut chunks = wire.chunks(CHUNK_BYTES);
    let first = chunks.next().ok_or_else(bad)?;
    let opened = |chunk: &[u8]| {
        if chunk.get(..FINGERPRINT) != Some(fingerprint.as_slice()) {
            return Err(bad());
        }
        address.open(keys, sender, &chunk[FINGERPRINT..])
    };
    let head = opened(first)?;
    if !is_piece(&head) {
        return if wire.len() == first.len() { Ok(head) } else { Err(bad()) };
    }
    let total = header(&head)?.0 as usize;
    if total <= SINGLE || total > MAX_PLAINTEXT {
        return Err(bad());
    }
    let mut plaintext = Vec::with_capacity(total);
    for content in std::iter::once(Ok(head)).chain(chunks.map(opened)) {
        let content = content?;
        let (size, offset) = header(&content)?;
        let piece = &content[HEADER..];
        if size as usize != total || offset as usize != plaintext.len() || piece.is_empty()
            || (plaintext.len() + piece.len() < total && piece.len() != PIECE)
        {
            return Err(bad());
        }
        plaintext.extend_from_slice(piece);
    }
    if plaintext.len() != total {
        return Err(bad());
    }
    Ok(plaintext)
}

fn header(content: &[u8]) -> io::Result<(u32, u32)> {
    if !is_piece(content) || content.len() < HEADER {
        return Err(bad());
    }
    let word = |at: usize| u32::from_be_bytes(content[at..at + 4].try_into().expect("four bytes"));
    Ok((word(MAGIC.len()), word(MAGIC.len() + 4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> (DeviceKeys, DeviceKeys, Address) {
        let sender = DeviceKeys::restore(&[1; 32], &[2; 32]).unwrap();
        let host = DeviceKeys::restore(&[3; 32], &[4; 32]).unwrap();
        let address = Address { space: [1; 16], sender: [2; 16], recipient: [3; 16], message: [4; 16] };
        (sender, host, address)
    }

    #[test]
    fn small_requests_keep_the_single_envelope() {
        let (sender, host, address) = keys();
        let plain = vec![b'a'; SINGLE];
        let wire = seal(&address, &sender, &host.pin(), &plain).unwrap();
        assert!(wire.len() <= CHUNK_BYTES);
        let single = address.open(&host, &sender.pin(), &wire[FINGERPRINT..]).unwrap();
        assert_eq!(single, plain);
        assert_eq!(open(&address, &host, &sender.pin(), &wire).unwrap(), plain);
    }

    #[test]
    fn large_requests_round_trip_in_relay_chunks() {
        let (sender, host, address) = keys();
        let plain: Vec<u8> = (0..SINGLE + 5000).map(|n| (n % 251) as u8).collect();
        let wire = seal(&address, &sender, &host.pin(), &plain).unwrap();
        assert!(wire.len() > CHUNK_BYTES && wire.len() <= 2 * CHUNK_BYTES);
        assert_eq!(wire.chunks(CHUNK_BYTES).next().unwrap().len(), CHUNK_BYTES);
        let first = address.open(&host, &sender.pin(), &wire[FINGERPRINT..CHUNK_BYTES]).unwrap();
        assert!(is_piece(&first));
        assert_eq!(open(&address, &host, &sender.pin(), &wire).unwrap(), plain);
        let largest = vec![7; MAX_PLAINTEXT];
        let wire = seal(&address, &sender, &host.pin(), &largest).unwrap();
        assert_eq!(wire.len().div_ceil(CHUNK_BYTES), 4);
        assert_eq!(open(&address, &host, &sender.pin(), &wire).unwrap(), largest);
        assert!(seal(&address, &sender, &host.pin(), &vec![7; MAX_PLAINTEXT + 1]).is_err());
    }

    #[test]
    fn dropped_reordered_repeated_or_foreign_pieces_are_refused() {
        let (sender, host, address) = keys();
        let plain = vec![9; 2 * PIECE + 10];
        let wire = seal(&address, &sender, &host.pin(), &plain).unwrap();
        let parts: Vec<&[u8]> = wire.chunks(CHUNK_BYTES).collect();
        assert_eq!(parts.len(), 3);
        let join = |order: &[usize]| order.iter().flat_map(|&n| parts[n].iter().copied()).collect::<Vec<u8>>();
        let refuse = |bytes: &[u8]| assert!(open(&address, &host, &sender.pin(), bytes).is_err());
        refuse(&join(&[0, 1]));
        refuse(&join(&[0, 2, 1]));
        refuse(&join(&[0, 1, 1, 2]));
        refuse(&join(&[1, 0, 2]));
        // A piece from another delivery does not verify under this address.
        let other = Address { message: [5; 16], ..address };
        let foreign = seal(&other, &sender, &host.pin(), &plain).unwrap();
        let mut mixed = join(&[0, 1]);
        mixed.extend_from_slice(&foreign[2 * CHUNK_BYTES..]);
        refuse(&mixed);
        // Another device of the same person cannot add a piece.
        let intruder = DeviceKeys::restore(&[5; 32], &[6; 32]).unwrap();
        let forged = seal(&address, &intruder, &host.pin(), &plain).unwrap();
        let mut mixed = join(&[0, 1]);
        mixed.extend_from_slice(&forged[2 * CHUNK_BYTES..]);
        refuse(&mixed);
        assert_eq!(open(&address, &host, &sender.pin(), &join(&[0, 1, 2])).unwrap(), plain);
    }
}
