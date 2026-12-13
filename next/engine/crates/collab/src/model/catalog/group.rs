use folio_model::{Document, ItemKind, PageItem, Rect};
use folio_preflight::{ItemPages, PageUse};
use std::collections::BTreeSet;

/// A group has no path of its own. Its drag bounds and assignment must cover every
/// member, including members of nested groups. An unplaced member excludes the group.
pub struct GroupPlacement {
    pub bounds: Rect,
    pub areas: BTreeSet<usize>,
    pub on_pages: bool,
}

pub fn placement(item: &PageItem, doc: &Document, pages: &ItemPages<'_>) -> Option<GroupPlacement> {
    let mut members = Vec::new();
    item.walk(&mut |child| {
        if !matches!(child.kind, ItemKind::Group { .. }) {
            members.push(&child.id);
        }
    });
    let mut bounds: Option<Rect> = None;
    let mut areas = BTreeSet::new();
    let mut on_pages = true;
    for id in members {
        let r = pages.spread_bounds(id)?;
        bounds = Some(bounds.map_or(r, |b| b.union(&r)));
        areas.extend(pages.area_pages(id, &doc.pasteboard)?);
        on_pages &= pages.document_page(id, PageUse::ParentPage).is_some();
    }
    Some(GroupPlacement { bounds: bounds?, areas, on_pages })
}
