//! Decodes EMRTEXT strings and advances for the shared text renderer.

use super::super::{Out, State, content, i32le, u16le};
use super::record::Record;

pub(super) fn draw(record: Record<'_>, state: &mut State, out: &mut Out) {
    let p = record.payload();
    // bounds, graphics mode, x/y scale, EMRTEXT: reference, count, string offset, options, rectangle, advances offset
    let n = (record.unsigned(9) as usize).min(65_536);
    let off = (record.unsigned(10) as usize).saturating_sub(8);
    let options = record.unsigned(11);
    let off_dx = (record.unsigned(16) as usize).saturating_sub(8);
    let chars = if record.kind == 84 {
        let units: Vec<u16> = (0..n).filter_map(|k| u16le(p, off + k * 2)).collect();
        String::from_utf16_lossy(&units)
    } else {
        let charset = state.font.and_then(|i| out.fonts.get(i)).map_or(0, |f| f.charset);
        content::decode_ansi(p.get(off..off + n).unwrap_or(&[]), charset)
    };
    // ETO_PDY (0x2000): an x and a y advance per character
    let step = if options & 0x2000 != 0 { 8 } else { 4 };
    let dx: Vec<f64> = if off_dx > 0 {
        (0..n)
            .filter_map(|k| i32le(p, off_dx + k * step).map(f64::from))
            .collect()
    } else {
        Vec::new()
    };
    // ETO_OPAQUE: the rectangle filled with the background colour
    let opaque = (options & 2 != 0).then(|| {
        [
            record.signed(12),
            record.signed(13),
            record.signed(14),
            record.signed(15),
        ]
    });
    out.text(state, record.pair(7), &chars, &dx, opaque);
}
