//! Ordered Noise records for complete collaboration messages.
use crate::{device::invalid, frame::CHUNK_BYTES};
use snow::StatelessTransportState;
use std::io;

const HEADER: usize = 12;
const TAG: usize = 16;
const RECORD: usize = 60 * 1024;
/// Leaves room for application metadata around a 1 MiB chunk and for outer routing headers.
pub const MAX_PLAINTEXT: usize = CHUNK_BYTES + 1024;

/// Directional counters belong exclusively to this connection.
pub struct Session {
    cipher: StatelessTransportState,
    send: u64,
    receive: u64,
}

impl Session {
    pub(crate) fn new(cipher: StatelessTransportState) -> Self {
        Self {
            cipher,
            send: 0,
            receive: 0,
        }
    }

    /// Seals one complete message. Each constituent record authenticates the same length and first nonce.
    pub fn seal(&mut self, plain: &[u8]) -> io::Result<Vec<u8>> {
        if plain.len() > MAX_PLAINTEXT {
            return Err(invalid());
        }
        let count = plain.len().div_ceil(RECORD).max(1);
        let first = self.send;
        self.send = first.checked_add(count as u64).ok_or_else(invalid)?;
        let mut wire = vec![0; HEADER + plain.len() + count * TAG];
        let (header, mut body) = wire.split_at_mut(HEADER);
        header[..8].copy_from_slice(&first.to_be_bytes());
        header[8..].copy_from_slice(&(plain.len() as u32).to_be_bytes());
        for i in 0..count {
            let offset = i * RECORD;
            let chunk = &plain[offset..plain.len().min(offset + RECORD)];
            let (out, rest) = body.split_at_mut(chunk.len() + TAG);
            self.cipher
                .write_message_with_additional_data(first + i as u64, header, chunk, out)
                .map_err(|_| invalid())?;
            body = rest;
        }
        Ok(wire)
    }

    /// Opens only the next complete message. Invalid input cannot advance the receive counter.
    pub fn open(&mut self, wire: &[u8]) -> io::Result<Vec<u8>> {
        let (header, body) = wire.split_at_checked(HEADER).ok_or_else(invalid)?;
        let first = u64::from_be_bytes(header[..8].try_into().unwrap());
        let size = u32::from_be_bytes(header[8..].try_into().unwrap()) as usize;
        let count = size.div_ceil(RECORD).max(1);
        if first != self.receive || size > MAX_PLAINTEXT || body.len() != size + count * TAG {
            return Err(invalid());
        }
        let next = first.checked_add(count as u64).ok_or_else(invalid)?;
        let mut plain = vec![0; size];
        for (i, chunk) in body.chunks(RECORD + TAG).enumerate() {
            let offset = i * RECORD;
            self.cipher
                .read_message_with_additional_data(
                    first + i as u64,
                    header,
                    chunk,
                    &mut plain[offset..size.min(offset + RECORD)],
                )
                .map_err(|_| invalid())?;
        }
        self.receive = next;
        Ok(plain)
    }
}
