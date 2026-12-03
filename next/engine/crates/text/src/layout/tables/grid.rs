//! Column positions and cell ownership including merged cells.

use super::super::{Column, Justification, ParagraphAttrs};
use folio_model::Table;

pub(super) struct Grid {
    pub(super) columns: Vec<f64>,
    pub(super) owner: Vec<Vec<usize>>,
    pub(super) starts: Vec<Vec<usize>>,
}

impl Grid {
    pub(super) fn new(t: &Table) -> Self {
        let (nrows, ncols) = (t.rows.len(), t.columns.len());
        let mut xs = vec![0.0; ncols + 1];
        for c in 0..ncols {
            xs[c + 1] = xs[c] + t.columns[c];
        }
        let mut owner = vec![vec![usize::MAX; ncols]; nrows];
        let mut starts: Vec<Vec<usize>> = vec![Vec::new(); nrows];
        for (k, c) in t.cells.iter().enumerate() {
            if c.row >= nrows || c.column >= ncols {
                continue;
            }
            starts[c.row].push(k);
            for row in owner.iter_mut().take((c.row + c.row_span.max(1)).min(nrows)).skip(c.row) {
                for o in row.iter_mut().take((c.column + c.column_span.max(1)).min(ncols)).skip(c.column) {
                    *o = k;
                }
            }
        }
        Self { columns: xs, owner, starts }
    }

    pub(super) fn columns_at(&self, c: &Column, a: &ParagraphAttrs, verso: bool, bl: f64, br: f64) -> Vec<f64> {
        let align = match a.justification {
            Justification::CenterAlign | Justification::CenterJustified => 0.5,
            Justification::RightAlign | Justification::RightJustified => 1.0,
            Justification::ToBindingSide => if verso { 1.0 } else { 0.0 },
            Justification::AwayFromBindingSide => if verso { 0.0 } else { 1.0 },
            _ => 0.0,
        };
        let outer_w = self.columns[self.columns.len() - 1] + (bl + br) / 2.0;
        let room = (c.width() - a.left_indent - a.right_indent - outer_w).max(0.0);
        let x_left = c.left + a.left_indent + room * align + bl / 2.0;
        self.columns.iter().map(|x| x + x_left).collect()
    }
}
