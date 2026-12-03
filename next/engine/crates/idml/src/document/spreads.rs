//! Master and document spreads, their items, and page sections.

use crate::Error;
use crate::items::{self, ItemReader};
use crate::par;
use crate::warn::Warnings;
use crate::xml::Element;
use folio_model::{PageItem, Spread};

pub(super) fn read<'a>(
    reader: &ItemReader<'a, '_>,
    master_parts: Vec<&'a Element<'a>>,
    spread_parts: Vec<&'a Element<'a>>,
    ruler_origin: &str,
    dm: &Element<'_>,
    w: &mut Warnings,
) -> Result<(Vec<Spread>, Vec<Spread>), Error> {
    // Spread shells (pages) in order, then every top-level item of every spread read in
    // parallel; warnings merge back in document order.
    let mut shells: Vec<(bool, Spread)> = Vec::new();
    let mut work: Vec<(usize, &Element<'_>)> = Vec::new();
    let mut unused = folio_model::MASTER_PAGE_BASE;
    let mut next_page = 0;
    for (master, p) in master_parts.into_iter().map(|p| (true, p)).chain(spread_parts.into_iter().map(|p| (false, p))) {
        let counter = if master { &mut unused } else { &mut next_page };
        if let Some((shell, items)) = reader.spread(p, master, counter, w) {
            work.extend(items.into_iter().map(|e| (shells.len(), e)));
            shells.push((master, shell));
        }
    }
    for (s, item) in read_items(reader, &work, w)? {
        shells[s].1.items.push(item);
    }
    let mut master_spreads = Vec::new();
    let mut spreads = Vec::new();
    for (master, mut s) in shells {
        items::place_guides(&mut s, ruler_origin);
        if master { master_spreads.push(s) } else { spreads.push(s) }
    }
    assign_sections(&mut spreads, dm);
    Ok((master_spreads, spreads))
}

/// Reads the top-level items of spreads in parallel, in chunks: `work` holds (spread number, item element); the items come back in
/// the same order. The warnings merge into `w` in order.
pub(crate) fn read_items<'a>(reader: &ItemReader<'a, '_>, work: &[(usize, &'a Element<'a>)], w: &mut Warnings) -> Result<Vec<(usize, PageItem)>, Error> {
    const CHUNK: usize = 16;
    let chunks = work.len().div_ceil(CHUNK);
    let read = par::parallel(chunks, || (), |_, c| {
        let mut cw = Warnings::default();
        let items: Vec<(usize, folio_model::PageItem)> =
            work[c * CHUNK..((c + 1) * CHUNK).min(work.len())].iter().map(|&(s, e)| (s, reader.item(e, &mut cw, 0))).collect();
        (items, cw)
    });
    if read.len() != chunks {
        return Err(Error::Package("an item reading thread failed".into()));
    }
    let mut out = Vec::with_capacity(work.len());
    for (items, cw) in read {
        w.merge(cw);
        out.extend(items);
    }
    Ok(out)
}

/// Each page's section marker (the marker of the section starting at it or before it) and the first and last page of each section.
pub(crate) fn assign_sections(spreads: &mut [folio_model::Spread], dm: &Element<'_>) {
    let section_starts: std::collections::HashMap<&str, String> = dm
        .children_named("Section")
        .filter_map(|s| Some((s.attr("PageStart")?, s.attr("Marker").unwrap_or_default().to_owned())))
        .collect();
    let mut doc_pages: Vec<&mut folio_model::Page> = spreads.iter_mut().flat_map(|s: &mut folio_model::Spread| s.pages.iter_mut()).collect();
    doc_pages.sort_by_key(|p| p.index);
    let mut marker = String::new();
    // the first and last page of each section: a section runs to the page before the next one starts
    for page in &mut doc_pages {
        if let Some(m) = section_starts.get(page.id.as_str()) {
            marker = m.clone();
        }
        page.section_marker = marker.clone();
    }
    let names: Vec<String> = doc_pages.iter().map(|p| p.name.clone()).collect();
    let mut k = 0;
    while k < doc_pages.len() {
        let mut end = k + 1;
        while end < doc_pages.len() && !section_starts.contains_key(doc_pages[end].id.as_str()) {
            end += 1;
        }
        for p in &mut doc_pages[k..end] {
            p.section_last = names[end - 1].clone();
            p.section_start = k;
        }
        k = end;
    }
}
