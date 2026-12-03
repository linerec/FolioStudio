//! Group body rows that travel together and choose the rows for each column.

use super::super::{EPS, Paint};
use folio_model::{Table, TableCell};
use std::ops::Range;

pub(super) struct Rows<'a> {
    table: &'a Table,
    pub(super) heights: &'a [f64],
    pub(super) header: usize,
    pub(super) body_end: usize,
    blocks: Vec<(usize, usize)>,
    header_height: f64,
    footer_height: f64,
    pub(super) borders: [f64; 4],
}

fn edge_weight(t: &Table, side: usize, on_edge: impl Fn(&TableCell) -> bool) -> Option<f64> {
    t.cells
        .iter()
        .filter(|c| on_edge(c))
        .map(|c| &c.edges[side])
        .filter(|s| s.weight > 0.0 && s.paint != Paint::None)
        .map(|s| s.weight)
        .fold(None, |m: Option<f64>, w| Some(m.map_or(w, |m| m.max(w))))
}

impl<'a> Rows<'a> {
    pub(super) fn new(t: &'a Table, h: &'a [f64], starts: &[Vec<usize>]) -> Self {
        let (nrows, ncols) = (t.rows.len(), t.columns.len());
        // Unbreakable runs of body rows.
        let (hr, fr) = (t.header_rows.min(nrows), t.footer_rows.min(nrows.saturating_sub(t.header_rows)));
        let body_end = nrows - fr;
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        let mut r = hr;
        while r < body_end {
            let mut end = r + 1;
            let mut k = r;
            while k < end {
                for &ci in &starts[k] {
                    end = end.max((t.cells[ci].row + t.cells[ci].row_span).min(body_end));
                }
                if t.rows[k].keep_with_next && k + 1 < body_end {
                    end = end.max(k + 2);
                }
                k += 1;
            }
            blocks.push((r, end));
            r = end;
        }
        let header_h: f64 = h[..hr].iter().sum();
        let footer_h: f64 = h[body_end..].iter().sum();
        // The visible outer cell strokes determine the inset from the frame.
        let [bt, bl, bb, br] = t.border_weights;
        let bt = edge_weight(t, 0, |c| c.row == 0).unwrap_or(bt);
        let bl = edge_weight(t, 1, |c| c.column == 0).unwrap_or(bl);
        let bb = edge_weight(t, 2, |c| c.row + c.row_span.max(1) >= nrows).unwrap_or(bb);
        let br = edge_weight(t, 3, |c| c.column + c.column_span.max(1) >= ncols).unwrap_or(br);
        Self {
            table: t, heights: h, header: hr, body_end, blocks,
            header_height: header_h, footer_height: footer_h, borders: [bt, bl, bb, br],
        }
    }

    pub(super) fn first_row(&self, block: usize) -> usize {
        if block == 0 { 0 } else { self.blocks.get(block).map_or(0, |b| b.0) }
    }

    pub(super) fn done(&self, block: usize) -> bool {
        block == self.blocks.len()
    }

    pub(super) fn show_header(&self, first_piece: bool) -> bool {
        self.header > 0 && !(first_piece && self.table.skip_first_header)
    }

    fn show_footer(&self, last_piece: bool) -> bool {
        self.body_end < self.table.rows.len() && !(last_piece && self.table.skip_last_footer)
    }

    // The two strokes at a section boundary meet at their inner edges.
    fn head_join(&self, first: usize) -> f64 {
        let above = edge_weight(self.table, 2, |c| c.row + c.row_span.max(1) == self.header);
        let below = edge_weight(self.table, 0, |c| c.row == first);
        (above.unwrap_or(0.0) - below.unwrap_or(0.0)) / 2.0
    }

    // The footer mirrors the header join.
    fn foot_join(&self, last: usize) -> f64 {
        let below = edge_weight(self.table, 0, |c| c.row == self.body_end);
        let above = edge_weight(self.table, 2, |c| c.row + c.row_span.max(1) == last + 1);
        (below.unwrap_or(0.0) - above.unwrap_or(0.0)) / 2.0
    }

    /// Exclusive end of the blocks that fit, plus the requested start of the next piece.
    pub(super) fn fit(&self, start: usize, top: f64, limit: f64, show_header: bool, held: impl Fn(usize) -> bool) -> (usize, Option<&'a str>) {
        let mut y = top;
        if show_header {
            let join = self.blocks.get(start).map_or(0.0, |&(first, _)| self.head_join(first));
            y += self.header_height + join;
        }
        let mut end = start;
        while let Some(&(first, past)) = self.blocks.get(end) {
            let start_row = self.table.rows[first..past].iter().map(|row| row.start.as_str())
                .find(|s| !s.is_empty() && *s != "Anywhere");
            if end > start && start_row.is_some() {
                return (end, start_row);
            }
            if (first..past).any(&held) {
                break;
            }
            let height: f64 = self.heights[first..past].iter().sum();
            let footer = if self.show_footer(self.done(end + 1)) {
                self.footer_height + self.foot_join(past - 1)
            } else {
                0.0
            };
            if y + height + footer + self.borders[2] / 2.0 > limit + EPS {
                break;
            }
            y += height;
            end += 1;
        }
        (end, None)
    }

    pub(super) fn positions(&self, blocks: Range<usize>, show_header: bool, top: f64) -> (Vec<(usize, f64)>, f64) {
        let show_footer = self.show_footer(self.done(blocks.end));
        let body = &self.blocks[blocks];
        let mut seq = Vec::new();
        let mut y = top;
        let append = |rows: Range<usize>, seq: &mut Vec<_>, y: &mut f64| {
            for row in rows {
                seq.push((row, *y));
                *y += self.heights[row];
            }
        };
        if show_header {
            append(0..self.header, &mut seq, &mut y);
            if let Some(&(first, _)) = body.first() {
                y += self.head_join(first);
            }
        }
        for &(first, past) in body {
            append(first..past, &mut seq, &mut y);
        }
        if show_footer {
            if let Some(&(_, end)) = body.last() {
                y += self.foot_join(end - 1);
            }
            append(self.body_end..self.table.rows.len(), &mut seq, &mut y);
        }
        (seq, y + self.borders[2] / 2.0)
    }
}

/// Indices of the first and last row of a cell wholly present in this table piece.
pub(super) fn cell_row_indices(c: &folio_model::TableCell, seq: &[(usize, f64)]) -> Option<(usize, usize)> {
    let span = c.row_span.max(1);
    let pos = seq.iter().position(|s| s.0 == c.row)?;
    if pos + span > seq.len() || (0..span).any(|d| seq[pos + d].0 != c.row + d) {
        return None;
    }
    Some((pos, pos + span - 1))
}

pub(super) fn row_bottom(seq: &[(usize, f64)], h: &[f64], i: usize) -> f64 {
    let (row, top) = seq[i];
    top + h[row]
}
