//! Orient cell lines, glyphs and decorations inside the measured text box.

use super::super::{EPS, FlowLine, Rect, VerticalJustification};

pub(super) fn cell_rotation(cell: &folio_model::TableCell) -> f64 {
    let direction = if cell.perpendicular { 90.0 } else { 0.0 };
    (cell.rotation + direction).rem_euclid(360.0)
}

pub(super) fn quarter_turn(rotation: f64) -> bool {
    let r = rotation.rem_euclid(360.0);
    (r - 90.0).abs() < 1.0 || (r - 270.0).abs() < 1.0
}

/// Lines of a rotated cell turned into its text box `b`: InDesign turns the cell's text frame
/// clockwise by the cell's rotation (90°: lines run down from the box's top, the first line at
/// its right edge; 270°: up from its bottom, the first line at the left; 180°: upside down).
/// Vertical justification works across the lines; underlines and strikethroughs become
/// shapes.
pub(super) fn turned_lines(cell: &folio_model::TableCell, lines: &[FlowLine], depth: f64, b: &Rect) -> Vec<FlowLine> {
    let r = cell_rotation(cell);
    let across = if quarter_turn(r) { b.width() } else { b.height() };
    let free = (across - depth).max(0.0);
    let shift = match cell.vertical_justification {
        VerticalJustification::Center => free / 2.0,
        VerticalJustification::Bottom => free,
        _ => 0.0,
    };
    // (u along the line, v down the turned frame) → frame coordinates.
    let map = |u: f64, v: f64| -> (f64, f64) {
        let v = v + shift;
        if (r - 90.0).abs() < 1.0 {
            (b.right - v, b.top + u)
        } else if (r - 270.0).abs() < 1.0 {
            (b.left + v, b.bottom - u)
        } else {
            (b.right - u, b.bottom - v)
        }
    };
    let mut out = Vec::new();
    for l in lines {
        if l.line.baseline > across + EPS {
            continue;
        }
        let mut n = l.clone();
        let line = &mut n.line;
        for g in &mut line.glyphs {
            (g.x, g.y) = map(g.x, g.y);
        }
        for o in &mut line.objects {
            (o.x, o.y) = map(o.x, o.y);
        }
        let mut shapes = std::mem::take(&mut line.shapes);
        for d in std::mem::take(&mut line.decorations) {
            for mut shape in d.shapes {
                for sp in &mut shape.paths { for p in &mut sp.points {
                    for q in [&mut p.anchor, &mut p.left, &mut p.right] { q.x += d.x0; q.y += d.y; }
                }}
                shapes.push(shape);
            }
        }
        for s in &mut shapes {
            for sp in &mut s.paths {
                for pt in &mut sp.points {
                    for q in [&mut pt.anchor, &mut pt.left, &mut pt.right] {
                        (q.x, q.y) = map(q.x, q.y);
                    }
                }
            }
        }
        line.shapes = shapes;
        let (p0, p1) = (map(line.left, line.baseline), map(line.right, line.baseline));
        line.left = p0.0.min(p1.0);
        line.right = p0.0.max(p1.0);
        line.baseline = p0.1.max(p1.1);
        line.rotation = r;
        n.text = (line.left, line.right);
        out.push(n);
    }
    out
}
