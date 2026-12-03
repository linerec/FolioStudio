//! Maps EMF shapes, line segments and polygons to device paths.

use super::super::{Out, State, draw_poly, i16le, i32le, num};
use super::record::Record;

fn points(record: Record<'_>, offset: usize, count: usize) -> Vec<(f64, f64)> {
    let bytes = record.payload().get(offset..).unwrap_or_default();
    if matches!(record.kind, 85..=91) {
        bytes
            .chunks_exact(4)
            .take(count)
            .filter_map(|point| Some((f64::from(i16le(point, 0)?), f64::from(i16le(point, 2)?))))
            .collect()
    } else {
        bytes
            .chunks_exact(8)
            .take(count)
            .filter_map(|point| Some((f64::from(i32le(point, 0)?), f64::from(i32le(point, 4)?))))
            .collect()
    }
}

pub(super) fn move_to(record: Record<'_>, state: &mut State, out: &mut Out) {
    state.at = record.pair(0);
    if let Some(path) = out.path.as_mut() {
        let (x, y) = state.device(state.at.0, state.at.1, out.metric);
        path.push_str(&format!("M{} {} ", num(x), num(y)));
    }
}

pub(super) fn line_to(record: Record<'_>, state: &mut State, out: &mut Out) {
    let to = record.pair(0);
    if let Some(path) = out.path.as_mut() {
        let (x, y) = state.device(to.0, to.1, out.metric);
        path.push_str(&format!("L{} {} ", num(x), num(y)));
    } else {
        let d = out.poly(state, &[state.at, to], false);
        out.draw(state, &d, false, true);
    }
    state.at = to;
}

pub(super) fn shape(record: Record<'_>, state: &State, out: &mut Out) {
    let (l, t, r, bt) = (record.signed(0), record.signed(1), record.signed(2), record.signed(3));
    let d = match record.kind {
        42 => out.ellipse(state, l, t, r, bt),
        43 => out.poly(state, &[(l, t), (r, t), (r, bt), (l, bt)], true),
        _ => out.round_rect(state, l, t, r, bt, record.signed(4), record.signed(5)),
    };
    out.figure(state, d, true);
}

pub(super) fn poly(record: Record<'_>, state: &mut State, out: &mut Out) {
    let pts = points(record, 20, record.unsigned(4) as usize);
    // The 16-bit record numbers are 83 above the equivalent 32-bit records.
    let kind = if record.kind <= 6 {
        record.kind + 83
    } else {
        record.kind
    };
    draw_poly(out, state, kind, &pts);
}

pub(super) fn multi_poly(record: Record<'_>, state: &State, out: &mut Out) {
    // bounds, number of polygons, number of points, counts, points
    let polys = record.unsigned(4) as usize;
    let total = record.unsigned(5) as usize;
    if polys > 100_000 || total > 10_000_000 {
        out.skip("oversized poly-polygon");
        return;
    }
    let counts: Vec<usize> = (0..polys).map(|k| record.unsigned(6 + k) as usize).collect();
    let from = 24 + polys * 4;
    let pts = points(record, from, total);
    let close = matches!(record.kind, 91 | 8);
    let mut d = String::new();
    let mut k = 0;
    for c in counts {
        if k + c > pts.len() {
            break;
        }
        d.push_str(&out.poly(state, &pts[k..k + c], close));
        k += c;
    }
    out.figure(state, d, close);
}
