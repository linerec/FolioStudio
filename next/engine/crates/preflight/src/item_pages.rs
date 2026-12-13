use crate::geom::{Doc, PageBox, Placed};
use folio_model::{Document, layout::DocumentLayout};

/// ParentPage uses geometric overlap. A PDF comment on a page item belongs to
/// the first page of its document spread, including items on its pasteboard.
#[derive(Clone, Copy)]
pub enum PageUse { ParentPage, PdfComment }

pub struct ItemPages<'d>(pub(crate) Doc<'d>);

impl<'d> ItemPages<'d> {
    pub fn new(doc: &'d Document, layout: &DocumentLayout) -> Self { Self(Doc::new(doc, layout)) }

    pub(crate) fn page(&self, placed: &Placed<'_>, usage: PageUse) -> Option<&PageBox> {
        let spread = &self.0.spreads[placed.spread];
        match usage {
            PageUse::ParentPage => {
                let page = placed.page?;
                spread.pages.iter().find(|p| p.index == page)
            }
            PageUse::PdfComment if !spread.master && !placed.clipped && !placed.anchored => spread.pages.first(),
            PageUse::PdfComment => None,
        }
    }

    /// Bounds in the containing spread, including the visible stroke.
    pub fn spread_bounds(&self, id: &str) -> Option<folio_model::Rect> {
        self.0.items[*self.0.by_id.get(id)?].page_bounds()
    }

    /// Pages whose area intersects the item, using the same bounds as ParentPage.
    pub fn overlapping_pages(&self, id: &str) -> Vec<usize> {
        let Some(item) = self.0.by_id.get(id).map(|i| &self.0.items[*i]) else { return Vec::new() };
        if self.0.master(item) { return Vec::new() }
        let Some(bounds) = item.page_bounds() else { return Vec::new() };
        self.0.spreads[item.spread].pages.iter()
            .filter(|page| crate::geom::intersection(&bounds, &page.rect).is_some())
            .map(|page| page.index).collect()
    }

    /// Document page index. Master pages do not have document page indices.
    pub fn document_page(&self, id: &str, usage: PageUse) -> Option<usize> {
        let item = &self.0.items[*self.0.by_id.get(id)?];
        if self.0.master(item) { return None; }
        self.page(item, usage).map(|p| p.index)
    }

    /// The pasteboard area that belongs to a document page (collaboration design 16-21), in
    /// spread coordinates: the page's horizontal extent stretched up and down to the
    /// pasteboard edges, plus the outer pasteboard when the page is an outer edge of its
    /// spread. It never reaches toward a neighbouring page.
    pub fn assigned_area(&self, page: usize, pasteboard: &folio_model::Pasteboard) -> Option<folio_model::Rect> {
        let &(si, pi) = self.0.page_at.get(&page)?;
        let pages = &self.0.spreads[si].pages;
        let spread = pages.iter().map(|p| p.rect).reduce(|a, b| a.union(&b))?;
        let width = pages.iter().map(|p| p.rect.width()).fold(0.0, f64::max);
        let board = pasteboard.around(spread, width);
        let rect = pages[pi].rect;
        Some(folio_model::Rect {
            left: if rect.left <= spread.left + 0.5 { board.left } else { rect.left },
            top: board.top,
            right: if rect.right >= spread.right - 0.5 { board.right } else { rect.right },
            bottom: board.bottom,
        })
    }

    /// Document pages whose assigned areas the item reaches, when the item lies entirely
    /// inside them. `None` for master items, items without bounds and items that reach past
    /// the pasteboard.
    pub fn area_pages(&self, id: &str, pasteboard: &folio_model::Pasteboard) -> Option<Vec<usize>> {
        let item = &self.0.items[*self.0.by_id.get(id)?];
        if self.0.master(item) { return None; }
        let bounds = item.page_bounds()?;
        let mut pages = Vec::new();
        let mut reach: Option<folio_model::Rect> = None;
        for page in &self.0.spreads[item.spread].pages {
            let area = self.assigned_area(page.index, pasteboard)?;
            if crate::geom::intersection(&bounds, &area).is_some() {
                pages.push(page.index);
                reach = Some(reach.map_or(area, |r| r.union(&area)));
            }
        }
        let r = reach?;
        let eps = 0.01;
        (bounds.left >= r.left - eps && bounds.top >= r.top - eps
            && bounds.right <= r.right + eps && bounds.bottom <= r.bottom + eps)
            .then_some(pages)
    }
}
