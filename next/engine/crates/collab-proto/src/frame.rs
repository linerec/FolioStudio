//! Versioned CBOR frames. V1 uses a definite-length map with unsigned keys.
//! Key 0 is a message kind and key 1 is a byte string. Unknown keys are skipped.
//! No key material or authentication state is inferred from the message kind.

use std::io::{Error, ErrorKind, Result};

/// The first octet of each V1 frame, outside the CBOR map.
pub const VERSION: u8 = 1;
/// Maximum bytes in a transport message, including its version and framing.
pub const MAX_FRAME: usize = 1024 * 1024 + 4096;
/// Maximum bytes of opaque envelope data in a mailbox upload request.
pub const CHUNK_BYTES: usize = 1024 * 1024;
const MAX_ITEMS: usize = 4096;
const MAX_DEPTH: usize = 16;

/// A borrowed frame body. The caller decides which kinds are valid in its current state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame<'a> {
    /// Protocol message discriminator.
    pub kind: u16,
    /// Uninterpreted contents of this message.
    pub payload: &'a [u8],
}

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid collaboration frame")
}

impl<'a> Frame<'a> {
    /// Writes a version byte and a CBOR map with shortest-form integer and length headers.
    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.payload.len() > MAX_FRAME {
            return Err(invalid());
        }
        let mut bytes = vec![VERSION, 0xa2, 0];
        header(&mut bytes, 0, self.kind.into());
        bytes.push(1);
        header(&mut bytes, 2, self.payload.len() as u32);
        if bytes.len() + self.payload.len() > MAX_FRAME {
            return Err(invalid());
        }
        bytes.extend_from_slice(self.payload);
        Ok(bytes)
    }

    /// Parses one complete frame without allocating for peer-controlled lengths.
    /// The V1 profile permits up to 16 nesting levels and 4096 CBOR items.
    pub fn decode(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() > MAX_FRAME || bytes.first() != Some(&VERSION) {
            return Err(invalid());
        }
        let mut reader = Reader {
            rest: &bytes[1..],
            budget: MAX_ITEMS,
        };
        let (5, pairs) = reader.head()? else {
            return Err(invalid());
        };
        let mut kind = None;
        let mut payload = None;
        for _ in 0..pairs {
            let (0, key) = reader.head()? else {
                return Err(invalid());
            };
            match key {
                0 if kind.is_none() => {
                    let (0, value) = reader.head()? else {
                        return Err(invalid());
                    };
                    kind = Some(u16::try_from(value).map_err(|_| invalid())?);
                }
                1 if payload.is_none() => {
                    let (2, size) = reader.head()? else {
                        return Err(invalid());
                    };
                    payload = Some(reader.take(size)?);
                }
                0 | 1 => return Err(invalid()),
                _ => reader.skip(1)?,
            }
        }
        if !reader.rest.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            kind: kind.ok_or_else(invalid)?,
            payload: payload.ok_or_else(invalid)?,
        })
    }
}

fn header(out: &mut Vec<u8>, major: u8, value: u32) {
    let tag = major << 5;
    match value {
        0..=23 => out.push(tag | value as u8),
        24..=255 => out.extend_from_slice(&[tag | 24, value as u8]),
        256..=65535 => {
            out.push(tag | 25);
            out.extend_from_slice(&(value as u16).to_be_bytes());
        }
        _ => {
            out.push(tag | 26);
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
}

struct Reader<'a> {
    rest: &'a [u8],
    budget: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, size: u64) -> Result<&'a [u8]> {
        let size = usize::try_from(size).map_err(|_| invalid())?;
        let (taken, rest) = self.rest.split_at_checked(size).ok_or_else(invalid)?;
        self.rest = rest;
        Ok(taken)
    }

    fn head(&mut self) -> Result<(u8, u64)> {
        self.budget = self.budget.checked_sub(1).ok_or_else(invalid)?;
        let first = self.take(1)?[0];
        let major = first >> 5;
        let info = first & 31;
        let value = match info {
            0..=23 => u64::from(info),
            24..=27 => {
                let mut value = 0u64;
                for b in self.take(1 << (info - 24))? {
                    value = (value << 8) | u64::from(*b);
                }
                if major == 7 && info == 24 && value < 32 {
                    return Err(invalid());
                }
                value
            }
            _ => return Err(invalid()),
        };
        Ok((major, value))
    }

    fn skip(&mut self, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid());
        }
        let (major, n) = self.head()?;
        match major {
            2 => {
                self.take(n)?;
            }
            3 => {
                std::str::from_utf8(self.take(n)?).map_err(|_| invalid())?;
            }
            4 => {
                for _ in 0..n {
                    self.skip(depth + 1)?;
                }
            }
            5 => {
                for _ in 0..n {
                    self.skip(depth + 1)?;
                    self.skip(depth + 1)?;
                }
            }
            6 => self.skip(depth + 1)?,
            _ => {}
        }
        Ok(())
    }
}
