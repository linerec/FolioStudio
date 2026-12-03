//! Tables in the text flow.
//!
//! InDesign sets a table on a line of its own (InDesign 2025, scratch experiments exp1/exp2,
//! Feature Atlas p. 30–31):
//! - The table's outer edge (grid lines plus half the border weight) starts at the column
//!   top in a new column (space before ignored there), else `space before` below the previous
//!   baseline (plus the paragraphs' space after / before). The text after it has its first
//!   baseline `space after` + its leading below the outer bottom; a following table starts
//!   `space before` below it (the first table's space after does not apply).
//! - Horizontally the outer edge sits at the paragraph's left indent, centred or flush right
//!   by the paragraph's alignment.
//! - A row is its cells' top inset + depth of their text to the last baseline + bottom
//!   inset ("at least" rows: no less than the minimum height; "exactly" rows: the stored
//!   height). A cell spanning rows grows its last row. Cell text sits at the insets, shifted
//!   down for centre / bottom alignment over that depth.
//! - Rows that do not fit move to the next column or frame, which repeats the header rows;
//!   each piece ends with the footer rows. Rows tied by a merged cell or "keep with next"
//!   move together.
//! - Fills cover the grid boxes; then the edge strokes centred on the grid lines (a shared
//!   edge takes the higher stroke priority), horizontal strokes extended over the vertical
//!   ones, heavier strokes on top; then the cell text.

mod cells;
mod grid;
mod rotation;
mod rows;
mod shapes;

use super::structures::TextState;
use super::*;
use cells::MeasuredCells;
use folio_model::Table;
use grid::Grid;
use rows::Rows;

/// Characters `[from, to)` of a paragraph as a paragraph of their own; with `last` the
/// empty run carrying the paragraph return's attributes is kept.
pub(super) fn slice_paragraph(p: &Paragraph, from: usize, to: usize, last: bool) -> Paragraph {
    let mut out = Paragraph { style: p.style.clone(), attrs: p.attrs.clone(), runs: Vec::new() };
    let mut at = 0usize;
    for r in &p.runs {
        let n = r.text.chars().count();
        let (a, b) = (at, at + n);
        at = b;
        let (lo, hi) = (from.max(a), to.min(b));
        let keep_empty = n == 0 && last && a >= from;
        if lo >= hi && !keep_empty {
            continue;
        }
        let mut run = TextRun { attrs: r.attrs.clone(), variable: r.variable, ..TextRun::default() };
        if lo < hi {
            let chars: Vec<char> = r.text.chars().collect();
            let skip = chars[..lo - a].iter().filter(|&&c| c == '\u{FFFC}').count();
            run.text = chars[lo - a..hi - a].iter().collect();
            let k = run.text.chars().filter(|&c| c == '\u{FFFC}').count();
            run.inline = r.inline.iter().skip(skip).take(k).cloned().collect();
            run.note = r.note.clone();
            run.named = r.named.clone();
        }
        out.runs.push(run);
    }
    out
}

impl<'c, 'a> Ctx<'c, 'a> {
    /// Lays out a table from the flow's position. `para_gap` is the paragraph's space before
    /// (the table starts its paragraph); `index` the table character's story index; `pi`
    /// the paragraph. False when rows are left over (overset).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_table(
        &self,
        flow: &mut Flow<'_>,
        t: &Table,
        a: &ParagraphAttrs,
        para_gap: f64,
        index: usize,
        pi: usize,
        st: &mut TextState,
    ) -> bool {
        let (nrows, ncols) = (t.rows.len(), t.columns.len());
        if nrows == 0 || ncols == 0 {
            return true;
        }
        let grid = Grid::new(t);
        let cells = MeasuredCells::measure(self, t, &grid.columns, st, index);
        let rows = Rows::new(t, &cells.heights, &grid.starts);
        let [bt, bl, _, br] = rows.borders;
        let mut block = 0;
        let mut first_piece = true;
        // The keep groups see a header row where it first stands; a later piece repeats it (a copy, not another row).
        let mut header_placed = false;
        let keep_start = flow.keep.table(pi, nrows);
        loop {
            // The table's first piece starts with its first row (the header row when there is one).
            if !flow.keep_target((pi, keep_start + rows.first_row(block))) { return false; }
            let Some(c) = flow.column() else { return false };
            let top_outer = match flow.last {
                None => flow.region_top.unwrap_or(c.top),
                Some(prev) => prev + if first_piece { flow.pending_after + para_gap } else { 0.0 } + t.space_before,
            };
            let grid_top = top_outer + bt / 2.0;
            let show_header = rows.show_header(first_piece);
            let (end, start_break) = rows.fit(block, grid_top, flow.text_bottom(&c), show_header, |r| {
                flow.keep.targets.get(&(pi, keep_start + r)).is_some_and(|&target| target > flow.keep_area(flow.fi, flow.ci))
            });
            let done = rows.done(end);
            if end == block && !done {
                // Not one row fits here: the next column or frame.
                if !flow.advance() {
                    return false;
                }
                continue;
            }
            let (seq, outer_bottom) = rows.positions(block..end, show_header, grid_top);
            block = end;
            let verso = flow.frame().is_some_and(|f| f.verso);
            let gx = grid.columns_at(&c, a, verso, bl, br);
            let (fi, ci) = (flow.fi, flow.ci);
            let shapes = shapes::piece_shapes(t, &grid.owner, &seq, &rows, &gx);
            let (left, right) = (gx[0] - bl / 2.0, gx[ncols] + br / 2.0);
            let table_grid = folio_model::layout::TableGrid {
                table: t.id.clone(),
                columns: gx.clone(),
                rows: seq.iter().map(|&(r, y)| (r, y, y + cells.heights[r])).collect(),
                content_min: seq.iter().map(|&(r, _)| cells.needs[r]).collect(),
            };
            let line = LaidLine { baseline: outer_bottom, left, right, start: index, end: index + 1, shapes, table: Some(table_grid),
                text_clusters: vec![folio_model::layout::TextCluster { start: index, end: index + 1,
                    x0: left, x1: right, top: top_outer, bottom: outer_bottom, path_map: None }],
                ..LaidLine::default() };
            let depth = outer_bottom - top_outer;
            let m = LineMetrics { ascent: depth, cap: depth, x_height: depth, embox: depth, leading: depth, descent: 0.0, ..LineMetrics::default() };
            if flow.keep.active {
                let area = flow.keep_area(fi, ci);
                let empty = !flow.frames[fi].lines.iter().any(|l| flow.keep_area(fi, l.col) == area);
                for (i, &(r, _)) in seq.iter().enumerate() {
                    if r < rows.header && header_placed { continue; }
                    flow.keep.placed.push(((pi, keep_start + r), area, empty && i == 0));
                }
                header_placed |= show_header;
            }
            flow.frames[fi].lines.push(FlowLine { col: ci, line, para: Some(pi), m, grid: None, text: (left, right) });
            cells.place(t, &seq, &gx, index, ci, &mut flow.frames[fi].lines);
            first_piece = false;
            if done {
                flow.last = Some(outer_bottom);
                flow.table_after = t.space_after;
                flow.jumped_from = None;
                flow.pending_after = 0.0;
                flow.pending_part = None;
                return true;
            }
            if !self.advance_table_piece(flow, start_break) {
                return false;
            }
        }
    }

    fn advance_table_piece(&self, flow: &mut Flow<'_>, start_break: Option<&str>) -> bool {
        let frame_before = flow.fi;
        let page_key = |id: &str| self.frames.frame(id).map(|f| (f.spread, f.page_in_spread));
        let page_before = flow.frame().and_then(|f| page_key(f.id));
        if !flow.advance() {
            return false;
        }
        // A Start Row of a frame or page kind skips the other columns of this frame; the page kinds go on to the
        // first frame on another page, of the right side for the odd/even kinds (recto = odd, as Start Paragraph)
        if let Some(s) = start_break.filter(|s| *s != "NextColumn") {
            loop {
                let Some(f) = flow.frame() else { return false };
                let other_page = page_key(f.id) != page_before;
                let there = match s {
                    "NextPage" => other_page,
                    "NextOddPage" => other_page && !f.verso,
                    "NextEvenPage" => other_page && f.verso,
                    _ => flow.fi != frame_before,
                };
                if there { break; }
                if !flow.advance() { return false; }
            }
        }
        true
    }
}
