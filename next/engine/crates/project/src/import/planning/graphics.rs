//! Graphic traversal, link placements and their report counts.

use super::{files::PlannedFiles, reader::ReaderFiles};
use crate::format::RefKind;
use crate::import::{GraphicPlan, LinkCounts, Prepared, Src};
use folio_links::LinkStatus;
use folio_model::{Document, ItemKind, LinkInfo, PageItem};
use serde_json::json;
use std::collections::HashSet;

/// Every graphic of the document with its frame's owner chain walked (spreads, masters,
/// anchored items, movie and sound posters), plus movie / sound items with a link.
pub(in crate::import) fn graphics_of(doc: &Document) -> Vec<(String, Option<folio_model::LinkInfo>)> {
    let mut out = Vec::new();
    let mut visit = |item: &PageItem| {
        item.walk(&mut |i| match &i.kind {
            ItemKind::Rectangle { content: Some(g) } | ItemKind::Oval { content: Some(g) } | ItemKind::Polygon { content: Some(g) } => out.push((g.id.clone(), g.link.clone())),
            ItemKind::Other { .. } => {
                if let Some(l) = &i.print.media_link {
                    out.push((i.id.clone(), Some(l.clone())));
                }
                if let Some(g) = &i.print.poster {
                    out.push((g.id.clone(), g.link.clone()));
                }
            }
            _ => {}
        });
    };
    for s in doc.master_spreads.iter().chain(&doc.spreads) {
        for i in &s.items {
            visit(i);
        }
    }
    for story in doc.stories.values() {
        story.for_each_run(&mut |run| {
            for item in &run.inline {
                visit(item);
            }
        });
    }
    let mut seen = HashSet::new();
    out.retain(|(id, _)| seen.insert(id.clone()));
    out
}

pub(super) fn plan(p: &Prepared<'_>, reader: &ReaderFiles, files: &mut PlannedFiles<'_>, returned: &std::collections::HashMap<String, super::returned::Asset>) -> (Vec<GraphicPlan>, LinkCounts) {
    let entries = p.links.by_owner();
    let mut counts = LinkCounts::default();
    let mut graphics = Vec::new();
    for (self_id, link) in graphics_of(p.doc) {
        let status = entries.get(self_id.as_str()).and_then(|entry| entry.status.as_ref());
        let mut gp = GraphicPlan {
            link_self: link.as_ref().map(|l| l.id.clone()).filter(|s| !s.is_empty()),
            link: link.as_ref().and_then(|l| plan_link(&self_id, l, status, files, &mut counts, returned.get(&self_id))),
            self_id, preview: None, embedded: None,
        };
        reader.attach(&mut gp, link.as_ref(), files);
        graphics.push(gp);
    }
    (graphics, counts)
}

fn plan_link(owner: &str, link: &LinkInfo, status: Option<&LinkStatus>, files: &mut PlannedFiles<'_>, counts: &mut LinkCounts, returned: Option<&super::returned::Asset>) -> Option<usize> {
    counts.placements += 1;
    if link.embedded() {
        counts.embedded += 1;
        return None;
    }
    if let Some(asset) = returned {
        let r = &asset.reference;
        let (index, added) = if let Some(path) = crate::named_locations::portable(r) {
            files.source(format!("named:{path}"), |_| crate::import::Item { kind: RefKind::Link, src: Src::None,
                dest: None, hash_named: false, bytes: r.bytes.unwrap_or(0), original_name: None, status: Some("named"),
                hint: Some(path.to_owned()), font: None, hash_only: Some(asset.file.clone()) })
        } else { files.found(&asset.file, RefKind::Link, r.bytes) };
        counts.reconnected += 1;
        if added { counts.files += 1; if r.path.is_some() { counts.inside.count += 1; counts.inside.bytes += r.bytes.unwrap_or(0); } }
        return Some(index);
    }
    let name = folio_links::parse_uri(&link.uri).and_then(|uri| uri.file_name().map(str::to_owned)).unwrap_or_else(|| owner.to_owned());
    let idx = match status {
        Some(LinkStatus::Found { path, .. }) => {
            let (idx, added) = files.found(path, RefKind::Link, link.size);
            if added {
                let item = &files.items[idx];
                counts.files += 1;
                let location = if matches!(item.src, Src::Keep(_)) { &mut counts.inside } else { &mut counts.outside };
                location.count += 1;
                location.bytes += item.bytes;
                if item.status == Some("modified") {
                    counts.modified += 1;
                    if counts.modified_names.len() < 50 {
                        counts.modified_names.push(name);
                    }
                }
            }
            idx
        }
        Some(LinkStatus::Ambiguous(candidates)) => {
            counts.ambiguous += 1;
            if counts.ambiguous_rows.len() < 50 {
                counts.ambiguous_rows.push(json!({"name": name, "candidates": candidates.len()}));
            }
            files.unresolved(&link.uri, RefKind::Link, "ambiguous")
        }
        _ => {
            counts.missing += 1;
            if counts.missing_names.len() < 50 && !counts.missing_names.contains(&name) {
                counts.missing_names.push(name);
            }
            files.unresolved(&link.uri, RefKind::Link, "missing")
        }
    };
    Some(idx)
}
