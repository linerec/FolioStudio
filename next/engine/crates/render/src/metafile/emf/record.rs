//! Bounds each record before its fields are interpreted.

use super::super::{i32le, u32le};

#[derive(Clone, Copy)]
pub(super) struct Record<'a> {
    pub(super) kind: u32,
    bytes: &'a [u8],
}

impl<'a> Record<'a> {
    pub(super) fn payload(self) -> &'a [u8] {
        &self.bytes[8..]
    }

    // Bitmap offsets are measured from the record header.
    pub(super) fn block(self, offset_word: usize, size_word: usize) -> Option<&'a [u8]> {
        let start = self.unsigned(offset_word) as usize;
        self.bytes.get(start..start + self.unsigned(size_word) as usize)
    }

    pub(super) fn signed(self, word: usize) -> f64 {
        i32le(self.payload(), word * 4).map(f64::from).unwrap_or(0.0)
    }

    pub(super) fn pair(self, word: usize) -> (f64, f64) {
        (self.signed(word), self.signed(word + 1))
    }

    pub(super) fn unsigned(self, word: usize) -> u32 {
        u32le(self.payload(), word * 4).unwrap_or(0)
    }
}

pub(super) fn records(mut remaining: &[u8]) -> impl Iterator<Item = Record<'_>> {
    std::iter::from_fn(move || {
        let kind = u32le(remaining, 0)?;
        let size = u32le(remaining, 4)? as usize;
        if size < 8 {
            return None;
        }
        let bytes = remaining.get(..size)?;
        remaining = &remaining[size..];
        Some(Record { kind, bytes })
    })
    .take(2_000_000)
}
