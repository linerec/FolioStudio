//! Measure cell text and row heights, then place the visible cell lines in each piece.

use super::super::structures::{TextState, translate_line};
use super::super::{Ctx, EPS, FlowLine, LaidLine, Rect, TextFrame, VerticalJustification};
use super::rotation::{cell_rotation, quarter_turn, turned_lines};
use super::rows::{cell_row_indices, row_bottom};
use folio_model::{Table, TableCell};

type CellText = (Vec<FlowLine>, f64);

pub(super) struct MeasuredCells {
    texts: Vec<CellText>,
    turned: Vec<Option<CellText>>,
    pub(super) heights: Vec<f64>,
    pub(super) needs: Vec<f64>,
}

impl MeasuredCells {
    pub(super) fn measure(ctx: &Ctx<'_, '_>, t: &Table, xs: &[f64], st: &mut TextState, index: usize) -> Self {
        let ncols = t.columns.len();
        let nrows = t.rows.len();
        let compose = |c: &TableCell, width, st: &mut TextState| {
            let frame = TextFrame {
                first_baseline: c.first_baseline,
                min_first_baseline_offset: c.min_first_baseline_offset,
                columns: 1,
                ..TextFrame::default()
            };
            ctx.lay_nested(&c.paragraphs, width, &frame, st, index, &c.id)
        };
        // Cell text at the cell's width.
        let texts: Vec<CellText> = t
            .cells
            .iter()
            .map(|c| {
                let span_end = (c.column + c.column_span.max(1)).min(ncols);
                let w = xs[span_end] - xs[c.column.min(ncols)] - c.insets[1] - c.insets[3];
                compose(c, w, st)
            })
            .collect();
        let h = row_heights(t, &texts);
        let needs = row_needs(t, &texts);
        st.table_rows.insert(t.id.clone(), h.clone());
        // Rotated cells (90°, 270°) set their lines along the cell's height, once the rows are
        // known; a turned cell does not size its row.
        let turned: Vec<Option<CellText>> = t
            .cells
            .iter()
            .map(|c| {
                if !quarter_turn(cell_rotation(c)) {
                    return None;
                }
                let last = (c.row + c.row_span.max(1)).min(nrows);
                let room = h[c.row.min(nrows)..last].iter().sum::<f64>() - c.insets[0] - c.insets[2];
                Some(compose(c, room, st))
            })
            .collect();
        Self { texts, turned, heights: h, needs }
    }

    pub(super) fn place(&self, t: &Table, seq: &[(usize, f64)], gx: &[f64], index: usize, ci: usize, out: &mut Vec<FlowLine>) {
        let ncols = t.columns.len();
        for (k, cell) in t.cells.iter().enumerate() {
            let Some((y0, y1)) = cell_rows(cell, seq, &self.heights) else { continue };
            if cell_rotation(cell) != 0.0 {
                let x1 = gx[(cell.column + cell.column_span.max(1)).min(ncols)];
                let b = Rect { left: gx[cell.column] + cell.insets[1], top: y0 + cell.insets[0], right: x1 - cell.insets[3], bottom: y1 - cell.insets[2] };
                let (lines, depth) = self.turned[k].as_ref().unwrap_or(&self.texts[k]);
                for l in turned_lines(cell, lines, *depth, &b) {
                    let mut l = FlowLine { col: ci, para: None, ..l };
                    // turned text is not picked by clicks yet: its lines carry no clusters
                    l.line.text_clusters.clear();
                    own_cell_line(&mut l.line, cell, index);
                    out.push(l);
                }
                continue;
            }
            let (lines, depth) = (&self.texts[k].0, self.texts[k].1);
            let box_h = y1 - y0 - cell.insets[0] - cell.insets[2];
            let free = (box_h - depth).max(0.0);
            let shift = match cell.vertical_justification {
                VerticalJustification::Center => free / 2.0,
                VerticalJustification::Bottom => free,
                _ => 0.0,
            };
            let (dx, dy) = (gx[cell.column] + cell.insets[1], y0 + cell.insets[0] + shift);
            for l in lines {
                // Text below the cell's room is overset in the cell (not drawn).
                if l.line.baseline > box_h + EPS {
                    continue;
                }
                let mut l = l.clone();
                translate_line(&mut l.line, dx, dy);
                l.text = (l.text.0 + dx, l.text.1 + dx);
                l.col = ci;
                l.para = None;
                own_cell_line(&mut l.line, cell, index);
                out.push(l);
            }
        }
    }
}

/// A line of cell text in the story: it keeps the cell's own character range and clusters for
/// editing the cell, and shows as the table's character `index` to the story.
fn own_cell_line(line: &mut LaidLine, cell: &folio_model::TableCell, index: usize) {
    line.cell = Some(folio_model::layout::CellText {
        id: cell.id.clone(),
        start: line.start,
        end: line.end,
        clusters: std::mem::take(&mut line.text_clusters),
    });
    line.start = index;
    line.end = index;
}

/// Row heights: "exactly" rows keep their height; "at least" rows fit their cells (insets
/// plus text depth) and their minimum, up to their maximum; a cell spanning rows grows the
/// last of them.
fn row_heights(t: &Table, texts: &[(Vec<FlowLine>, f64)]) -> Vec<f64> {
    let n = t.rows.len();
    let mut h: Vec<f64> = t.rows.iter().map(|r| if r.auto_grow { r.min_height.max(0.0) } else { r.height.max(0.0) }).collect();
    let need = |k: usize| t.cells[k].insets[0] + texts[k].1 + t.cells[k].insets[2];
    for (k, c) in t.cells.iter().enumerate() {
        if c.row < n && c.row_span <= 1 && t.rows[c.row].auto_grow && !quarter_turn(cell_rotation(c)) {
            h[c.row] = h[c.row].max(need(k));
        }
    }
    for (k, c) in t.cells.iter().enumerate() {
        if c.row_span > 1 && c.row < n && !quarter_turn(cell_rotation(c)) {
            let last = (c.row + c.row_span - 1).min(n - 1);
            let have: f64 = h[c.row..=last].iter().sum();
            if need(k) > have && t.rows[last].auto_grow {
                h[last] += need(k) - have;
            }
        }
    }
    for (hh, r) in h.iter_mut().zip(&t.rows) {
        if r.auto_grow && r.max_height > 0.0 {
            *hh = hh.min(r.max_height.max(r.min_height));
        }
    }
    h
}

/// What the cells of each row need at least (insets plus text depth; cells over one row, rows that grow with their text): a row line dragged with
/// Shift stops when the row that gives up height is down to this (InDesign 2025, docdrag-c1: a row of three text lines stopped at its 41.52 pt).
fn row_needs(t: &Table, texts: &[(Vec<FlowLine>, f64)]) -> Vec<f64> {
    let n = t.rows.len();
    let mut h = vec![0.0_f64; n];
    for (k, c) in t.cells.iter().enumerate() {
        if c.row < n && c.row_span <= 1 && t.rows[c.row].auto_grow && !quarter_turn(cell_rotation(c)) {
            h[c.row] = h[c.row].max(c.insets[0] + texts[k].1 + c.insets[2]);
        }
    }
    h
}

/// Top and bottom grid lines of a cell in a piece (all its rows there, in order).
fn cell_rows(c: &folio_model::TableCell, seq: &[(usize, f64)], h: &[f64]) -> Option<(f64, f64)> {
    let (first, last) = cell_row_indices(c, seq)?;
    Some((seq[first].1, row_bottom(seq, h, last)))
}
