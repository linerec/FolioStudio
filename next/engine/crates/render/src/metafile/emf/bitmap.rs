//! Decodes EMF bitmap transfers and their raster operations.

use super::super::{Out, State, content, hex};
use super::record::Record;

const SRCCOPY: u32 = 0x00CC_0020;

pub(super) fn dib(record: Record<'_>, state: &State, out: &mut Out) {
    // STRETCHDIBITS / SETDIBITSTODEVICE: bounds, dest x, y; source x, y, w, h; BITMAPINFO and bits (offsets from the
    // record); STRETCHDIBITS: usage, raster op, dest w, h
    let rop = if record.kind == 81 {
        record.unsigned(15)
    } else {
        SRCCOPY
    };
    let (dw, dh) = if record.kind == 81 {
        record.pair(16)
    } else {
        record.pair(8)
    };
    if rop != SRCCOPY {
        out.skip("bitmap raster operation");
    } else if let Some((bmi, bits)) = record.block(10, 11).zip(record.block(12, 13)) {
        let src = (record.kind == 81).then(|| {
            [
                record.signed(6) as i64,
                record.signed(7) as i64,
                record.signed(8) as i64,
                record.signed(9) as i64,
            ]
        });
        out.bitmap(
            state,
            content::dib(bmi, bits, src, false),
            (record.signed(4), record.signed(5), dw, dh),
            1.0,
        );
    }
}

pub(super) fn blit(record: Record<'_>, state: &State, out: &mut Out) {
    // BITBLT / STRETCHBLT / ALPHABLEND: dest x, y, w, h; raster op (ALPHABLEND: blend function); source x, y; …
    let rop = record.unsigned(8);
    let (x, y, w, h) = (record.signed(4), record.signed(5), record.signed(6), record.signed(7));
    if record.unsigned(20) == 0 || record.unsigned(22) == 0 {
        // no source: a pattern fill of the rectangle (PATCOPY with the brush, BLACKNESS, WHITENESS)
        let fill = match rop {
            0x00F0_0021 => state.brush.color,
            0x0000_0042 => Some([0, 0, 0]),
            0x00FF_0062 => Some([255, 255, 255]),
            _ => None,
        };
        match fill {
            Some(c) => {
                let d = out.poly(state, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], true);
                out.shapes.push_str(&format!(
                    "<path d=\"{}\" fill=\"{}\" stroke=\"none\"/>\n",
                    d.trim(),
                    hex(c)
                ));
            }
            None => out.skip("bitmap raster operation"),
        }
    } else if record.kind != 114 && rop != SRCCOPY {
        out.skip("bitmap raster operation");
    } else if let Some((bmi, bits)) = record.block(19, 20).zip(record.block(21, 22)) {
        let (sw, sh) = if record.kind == 76 { (w, h) } else { record.pair(23) };
        // ALPHABLEND: AC_SRC_ALPHA (per-pixel alpha) and the constant alpha
        let (per_pixel, constant) = if record.kind == 114 {
            ((rop >> 24) & 1 == 1, f64::from((rop >> 16) & 0xFF) / 255.0)
        } else {
            (false, 1.0)
        };
        out.bitmap(
            state,
            content::dib(
                bmi,
                bits,
                Some([record.signed(9) as i64, record.signed(10) as i64, sw as i64, sh as i64]),
                per_pixel,
            ),
            (x, y, w, h),
            constant,
        );
    }
}
