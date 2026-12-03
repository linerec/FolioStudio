//! Row and column placement for MathML tables.

use super::{attr_bool, length, Boxx, Layout, Style};
use crate::xml::Node;

fn column_alignments(node: &Node) -> Vec<&str> {
    node.attr("columnalign").unwrap_or_default().split_whitespace().collect()
}

fn cell_alignment<'a>(cell: &'a Node, column: usize, row: &[&'a str], table: &[&'a str]) -> &'a str {
    if let Some(value) = cell.attr("columnalign") {
        return value;
    }
    for values in [row, table] {
        if let Some(value) = values.get(column).or_else(|| values.last()) {
            return value;
        }
    }
    "center"
}

impl Layout<'_> {
    pub(super) fn table(&mut self, n: &Node, style: Style) -> Boxx {
        let sc = self.scale(style);
        let mut style = style;
        if let Some(d) = attr_bool(n, "displaystyle") {
            style.level = if d { 0 } else { style.level.max(1) };
        } else if style.level == 0 {
            style.level = 1;
        }
        let table_align = column_alignments(n);
        let rows: Vec<&Node> = n.elems().filter(|r| r.name == "mtr" || r.name == "mlabeledtr").collect();
        let mut grid: Vec<Vec<(Boxx, &str)>> = Vec::new();
        for r in rows {
            let mut cells = Vec::new();
            let row_align = column_alignments(r);
            let skip = usize::from(r.name == "mlabeledtr");
            for (ci, c) in r.elems().skip(skip).enumerate() {
                let b = if c.name == "mtd" {
                    let kids = self.children_of(c);
                    self.row(&kids, style)
                } else {
                    self.element(c, style, None)
                };
                cells.push((b, cell_alignment(c, ci, &row_align, &table_align)));
            }
            grid.push(cells);
        }
        if grid.is_empty() {
            return Boxx::default();
        }
        let ncols = grid.iter().map(Vec::len).max().unwrap_or(0);
        let mut col_w = vec![0.0f64; ncols];
        for row in &grid {
            for (i, (b, _)) in row.iter().enumerate() {
                col_w[i] = col_w[i].max(b.w);
            }
        }
        let col_gap = length(n.attr("columnspacing").and_then(|s| s.split_whitespace().next()).unwrap_or("0.8em")).unwrap_or(0.8) * sc;
        let row_gap = length(n.attr("rowspacing").and_then(|s| s.split_whitespace().next()).unwrap_or("1ex")).unwrap_or(0.45) * sc;
        let (strut_h, strut_d) = (0.7 * sc, 0.25 * sc);
        let heights: Vec<(f64, f64)> = grid
            .iter()
            .map(|row| row.iter().fold((strut_h, strut_d), |(h, d), (b, _)| (h.max(b.h), d.max(b.d))))
            .collect();
        let total_h: f64 = heights.iter().map(|(h, d)| h + d).sum::<f64>() + row_gap * (grid.len() - 1) as f64;
        let total_w: f64 = col_w.iter().sum::<f64>() + col_gap * ncols.saturating_sub(1) as f64;
        let axis = self.k.axis * sc;
        let mut out = Boxx::blank(total_w, total_h / 2.0 + axis, total_h / 2.0 - axis);
        let mut y = total_h / 2.0 + axis;
        for (ri, row) in grid.iter().enumerate() {
            let (h, d) = heights[ri];
            y -= h;
            let mut x = 0.0;
            for (ci, (b, alignment)) in row.iter().enumerate() {
                let dx = match *alignment {
                    "left" => 0.0,
                    "right" => col_w[ci] - b.w,
                    _ => (col_w[ci] - b.w) / 2.0,
                };
                out.put(b, x + dx, y);
                x += col_w[ci] + col_gap;
            }
            y -= d + row_gap;
        }
        out
    }
}
