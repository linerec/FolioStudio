use crate::Session;
use folio_history::Change;
use folio_model::PageItem;
use folio_preflight::{ItemPages, PageUse};
use std::collections::{BTreeMap, BTreeSet};

/// Resolve only changes whose package XML omitted ParentPage. A story may flow through several frames.
pub(super) fn fill<'a>(session: &Session, changes: impl IntoIterator<Item = &'a mut Change>) {
    let missing: Vec<_> = changes.into_iter().filter(|c| {
        c.pages.is_empty() && c.kind != "PackagePart" && !c.kind.ends_with("Style")
    }).collect();
    if missing.is_empty() { return; }
    let placement = ItemPages::new(&session.doc, &session.layout);
    let pages: BTreeMap<_, _> = session.doc.spreads.iter().flat_map(|s| &s.pages)
        .map(|p| (p.index, &p.id)).collect();
    let page_of = |id: &str| placement.document_page(id, PageUse::ParentPage).and_then(|i| pages.get(&i).copied());
    let mut stories: BTreeMap<String, BTreeSet<String>> = missing.iter().filter(|c| c.kind == "Story")
        .map(|c| (c.id.clone(), BTreeSet::new())).collect();
    if !stories.is_empty() {
        let mut visit = |item: &PageItem| {
            if let Some(frame) = item.text_frame()
                && let Some(set) = stories.get_mut(&frame.story)
                && let Some(page) = page_of(&item.id)
            { set.insert(page.clone()); }
        };
        for item in session.doc.spreads.iter().flat_map(|s| &s.items) { item.walk(&mut visit); }
        for item in session.doc.stories.values().flat_map(|s| s.all_runs()).flat_map(|r| &r.inline) {
            item.walk(&mut visit);
        }
    }
    for c in missing {
        if let Some(ids) = stories.get(&c.id) { c.pages.extend(ids.iter().cloned()); }
        else if let Some(page) = page_of(&c.id) { c.pages.push(page.clone()); }
    }
}
