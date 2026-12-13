//! Draw a table piece's fills, diagonals and edge strokes in stacking order.

use super::super::strokes::{self, Ends};
use super::super::structures::segment_shape;
use super::super::{Paint, TextShape};
use super::rows::{Rows, cell_row_indices, row_bottom};
use folio_model::{CellStroke, Table};

/// A stroke run along a grid line: from `a` to `b` along it, centred on `pos` across.
struct Seg {
    a: f64,
    b: f64,
    pos: f64,
    w: f64,
    paint: Paint,
    op: bool,
    /// Stroke type ("Solid", "Dashed", …).
    kind: String,
    /// What fills the gaps of a patterned stroke.
    gap: Paint,
    gap_op: bool,
    /// How far a dotted horizontal edge starts and ends inside the cell edge: half a dot at the table's outer edge, none at a crossing,
    /// where a dot sits on the corner (oracle alt-row-stroke-dotted).
    inset: (f64, f64),
}

/// Fills, diagonals and edge strokes of the rows `seq` (row, top) of a table piece; `gx`
/// are the column grid lines.
pub(super) fn piece_shapes(t: &Table, owner: &[Vec<usize>], seq: &[(usize, f64)], sections: &Rows<'_>, gx: &[f64]) -> Vec<TextShape> {
    if seq.is_empty() {
        return Vec::new();
    }
    let ncols = gx.len() - 1;
    let nseq = seq.len();
    let (header, body_end, h) = (sections.header, sections.body_end, sections.heights);

    // Adjacent fills meet at the same line as the horizontal border. At a section
    // join this is the header's bottom or the footer's top, even if body rows shift.
    let boundaries: Vec<_> = (0..=nseq).map(|k| {
        match (k.checked_sub(1).map(|i| seq[i].0), seq.get(k)) {
            (Some(up), Some(&(down, _))) if up < header && down >= header => {
                (row_bottom(seq, h, k - 1), true, false)
            }
            (Some(up), Some(&(down, y))) if up < body_end && down >= body_end => {
                (y, false, true)
            }
            (_, Some(&(_, y))) => (y, true, true),
            _ => (row_bottom(seq, h, nseq - 1), true, true),
        }
    }).collect();

    let mut out: Vec<TextShape> = Vec::new();
    let rows: Vec<_> = t.cells.iter().map(|c| cell_row_indices(c, seq)).collect();
    let x_of = |c: &folio_model::TableCell| (gx[c.column.min(ncols)], gx[(c.column + c.column_span.max(1)).min(ncols)]);
    for (c, range) in t.cells.iter().zip(&rows) {
        if let Some((first, last)) = *range {
            let (x0, x1) = x_of(c);
            let (y0, y1) = (boundaries[first].0, boundaries[last + 1].0);
            out.extend(TextShape::rect(x0, y0, x1, y1, c.fill.clone(), c.fill_overprint));
        }
    }
    let diagonals = |front: bool, out: &mut Vec<TextShape>| {
        for (c, range) in t.cells.iter().zip(&rows) {
            let Some((first, last)) = *range else { continue };
            if c.diagonal_in_front != front || !(c.diagonal_down || c.diagonal_up) {
                continue;
            }
            let (y0, y1) = (seq[first].1, row_bottom(seq, h, last));
            let (left, right) = x_of(c);
            let [top, left_inset, bottom, right_inset] = c.edges.each_ref().map(|edge| {
                if edge.paint == Paint::None { 0.0 } else { edge.weight.max(0.0) / 2.0 }
            });
            let (x0, x1) = (left + left_inset, right - right_inset);
            let (y0, y1) = (y0 + top, y1 - bottom);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let d = &c.diagonal;
            let mut diagonal = |a: (f64, f64), b: (f64, f64)| match strokes::line_shapes(a, b, d.weight, &d.stroke_type, Ends::Free, &d.paint, d.overprint) {
                Some(s) => out.extend(s),
                None => out.extend(segment_shape(a, b, d.weight, d.paint.clone(), d.overprint)),
            };
            if c.diagonal_down {
                diagonal((x0, y0), (x1, y1));
            }
            if c.diagonal_up {
                diagonal((x1, y0), (x0, y1));
            }
        }
    };
    diagonals(false, &mut out);

    let at = |i: usize, col: usize| -> Option<usize> {
        let k = owner[seq[i].0][col];
        (k != usize::MAX).then_some(k)
    };
    // equal priorities: the stroke a cell or its cell style sets beats InDesign's default stroke of the other cell (oracle tablestyles
    // cs-edge-top: a cell style's top edge against the default bottom edge of the cell above, both priority 0)
    let pick = |x: &'_ CellStroke, y: &'_ CellStroke| -> CellStroke { if y.priority > x.priority || (y.priority == x.priority && y.explicit && !x.explicit) { y.clone() } else { x.clone() } };
    let visible = |s: CellStroke| (s.weight > 0.0 && s.paint != Paint::None).then_some(s);
    let between = |p: Option<usize>, q: Option<usize>, pe: usize, qe: usize| -> Option<CellStroke> {
        match (p, q) {
            (Some(p), Some(q)) if p == q => None,
            (Some(p), Some(q)) => visible(pick(&t.cells[p].edges[pe], &t.cells[q].edges[qe])),
            (Some(p), None) => visible(t.cells[p].edges[pe].clone()),
            (None, Some(q)) => visible(t.cells[q].edges[qe].clone()),
            (None, None) => None,
        }
    };
    // Vertical strokes at grid line j on row i.
    let vstroke = |i: usize, j: usize| between((j > 0).then(|| at(i, j - 1)).flatten(), (j < ncols).then(|| at(i, j)).flatten(), 3, 1);
    let vw = |i: usize, j: usize| vstroke(i, j).map_or(0.0, |s| s.weight);
    let mut segs: Vec<(bool, Seg)> = Vec::new();
    let flush = |run: &mut Option<Seg>, horizontal: bool, segs: &mut Vec<(bool, Seg)>| {
        if let Some(s) = run.take() {
            segs.push((horizontal, s));
        }
    };
    for (k, (y, keep_up, keep_down)) in boundaries.into_iter().enumerate() {
        let mut run: Option<Seg> = None;
        for c in 0..ncols {
            let s = between((k > 0 && keep_up).then(|| at(k - 1, c)).flatten(), (k < nseq && keep_down).then(|| at(k, c)).flatten(), 2, 0);
            let Some(s) = s else {
                flush(&mut run, true, &mut segs);
                continue;
            };
            let ext = |j: usize| {
                let mut e: f64 = 0.0;
                if k > 0 {
                    e = e.max(vw(k - 1, j));
                }
                if k < nseq {
                    e = e.max(vw(k, j));
                }
                e / 2.0
            };
            // A styled stroke is patterned edge by edge between the grid lines (InDesign
            // centres the pattern on every crossing); solid ones join into one rectangle
            // reaching over the crossing strokes.
            if strokes::pattern(&s.stroke_type, s.weight).is_some() {
                flush(&mut run, true, &mut segs);
                segs.push((true, Seg { a: gx[c], b: gx[c + 1], pos: y, w: s.weight, gap: s.gap, gap_op: s.gap_overprint, inset: (if c == 0 { s.weight / 2.0 } else { 0.0 }, if c + 1 == ncols { s.weight / 2.0 } else { 0.0 }), paint: s.paint, op: s.overprint, kind: s.stroke_type }));
                continue;
            }
            let (x0, x1) = (gx[c] - ext(c), gx[c + 1] + ext(c + 1));
            match run.as_mut() {
                Some(r) if r.w == s.weight && r.paint == s.paint && r.op == s.overprint => r.b = x1,
                _ => {
                    flush(&mut run, true, &mut segs);
                    run = Some(Seg { a: x0, b: x1, pos: y, w: s.weight, gap: Paint::None, gap_op: false, inset: (0.0, 0.0), paint: s.paint, op: s.overprint, kind: s.stroke_type });
                }
            }
        }
        flush(&mut run, true, &mut segs);
    }
    #[allow(clippy::needless_range_loop, reason = "the column count determines which border indexes to visit")]
    for j in 0..=ncols {
        let mut run: Option<Seg> = None;
        for i in 0..nseq {
            let Some(s) = vstroke(i, j) else {
                flush(&mut run, false, &mut segs);
                continue;
            };
            let (y0, y1) = (seq[i].1, seq[i].1 + h[seq[i].0]);
            if strokes::pattern(&s.stroke_type, s.weight).is_some() {
                flush(&mut run, false, &mut segs);
                segs.push((false, Seg { a: y0, b: y1, pos: gx[j], w: s.weight, gap: s.gap, gap_op: s.gap_overprint, inset: (0.0, 0.0), paint: s.paint, op: s.overprint, kind: s.stroke_type }));
                continue;
            }
            match run.as_mut() {
                Some(r) if r.w == s.weight && r.paint == s.paint && r.op == s.overprint && (r.b - y0).abs() < 1e-9 => r.b = y1,
                _ => {
                    flush(&mut run, false, &mut segs);
                    run = Some(Seg { a: y0, b: y1, pos: gx[j], w: s.weight, gap: Paint::None, gap_op: false, inset: (0.0, 0.0), paint: s.paint, op: s.overprint, kind: s.stroke_type });
                }
            }
        }
        flush(&mut run, false, &mut segs);
    }
    // Heavier strokes on top; a patterned stroke under the solid ones (the grid line crosses over a dashed column stroke:
    // oracle alt-column-stroke-dotted).
    segs.sort_by(|x, y| (strokes::pattern(&y.1.kind, y.1.w).is_some()).cmp(&strokes::pattern(&x.1.kind, x.1.w).is_some()).then(x.1.w.total_cmp(&y.1.w)));
    for (horizontal, s) in segs {
        let half = s.w / 2.0;
        let (from, to) = if horizontal { ((s.a, s.pos), (s.b, s.pos)) } else { ((s.pos, s.a), (s.pos, s.b)) };
        // Dashes sit on every corner. Dots on a horizontal edge too, but half a dot in from the table's outer edge; on a vertical edge they
        // keep inside it like an open rule's (oracle alt-row-stroke-dotted, alt-column-stroke-dotted)
        let dotted = matches!(strokes::pattern(&s.kind, s.w), Some(folio_model::geom::StrokePattern::Dotted { .. }));
        let (from, to) = if dotted && horizontal { ((from.0 + s.inset.0, from.1), (to.0 - s.inset.1, to.1)) } else { (from, to) };
        if let Some(shapes) = strokes::line_shapes(from, to, s.w, &s.kind, if dotted && !horizontal { Ends::Free } else { Ends::Corners }, &s.paint, s.op) {
            // the gap colour under the dashes, the whole edge
            if s.gap != Paint::None && !shapes.is_empty() {
                out.extend(if horizontal { TextShape::rect(s.a, s.pos - half, s.b, s.pos + half, s.gap.clone(), s.gap_op) } else { TextShape::rect(s.pos - half, s.a, s.pos + half, s.b, s.gap.clone(), s.gap_op) });
            }
            out.extend(shapes);
            continue;
        }
        let shape = if horizontal {
            TextShape::rect(s.a, s.pos - half, s.b, s.pos + half, s.paint, s.op)
        } else {
            TextShape::rect(s.pos - half, s.a, s.pos + half, s.b, s.paint, s.op)
        };
        out.extend(shape);
    }
    diagonals(true, &mut out);
    out
}
