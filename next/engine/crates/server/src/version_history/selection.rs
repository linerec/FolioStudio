//! Apply a scope using stable document IDs and the package's original XML siblings.
use crate::Session;
use folio_edit::{Editor, object_index::ObjectIndex, xml::Index};
use folio_preflight::ItemPages;
use folio_project::hash::sha256_bytes;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub(super) type Parts = BTreeMap<String, String>;
pub(super) type Ids = BTreeSet<String>;

pub(super) fn units(editor: &Editor, s: &Session, pages: &Ids) -> io::Result<Ids> {
    let indices: Vec<_> = s
        .doc
        .spreads
        .iter()
        .flat_map(|s| &s.pages)
        .filter(|p| pages.contains(&p.id))
        .map(|p| p.index)
        .collect();
    let index = ObjectIndex::new(editor, sha256_bytes).map_err(|e| io::Error::other(e.message))?;
    Ok(index
        .for_pages(&indices, &ItemPages::new(&s.doc, &s.layout))
        .iter()
        .map(|r| r.id.clone())
        .collect())
}

fn index(text: &str) -> io::Result<Index> {
    Index::scan(text).map_err(io::Error::other)
}

fn children(
    text: &str,
    design: bool,
) -> io::Result<(usize, Vec<(String, std::ops::Range<usize>)>)> {
    let ix = index(text)?;
    let parent = ix
        .nodes
        .iter()
        .enumerate()
        .position(|(i, _)| {
            if design {
                ix.local(text, i) == "Document"
            } else {
                ix.local(text, i) == "Spread" && ix.attr(text, i, "Self").is_some()
            }
        })
        .ok_or_else(|| io::Error::other("문서의 페이지 구조를 읽을 수 없습니다."))?;
    let rows = ix
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent == Some(parent))
        .filter_map(|(i, n)| {
            Some((
                ix.value(text, i, if design { "src" } else { "Self" })?,
                n.start..n.end,
            ))
        })
        .collect();
    Ok((ix.nodes[parent].close_start, rows))
}

/// Reinsert selected siblings at their historical position among the surviving siblings.
fn merge(live: &str, old: &str, ids: &Ids, design: bool) -> io::Result<String> {
    if live == old {
        return Ok(live.into());
    }
    let (end, current) = children(live, design)?;
    let (_, historic) = children(old, design)?;
    let mut edits: Vec<(usize, usize, String)> = current
        .iter()
        .filter(|(id, _)| ids.contains(id))
        .map(|(_, r)| (r.start, r.end, String::new()))
        .collect();
    let positions: BTreeMap<_, _> = current
        .iter()
        .filter(|(id, _)| !ids.contains(id))
        .map(|(id, r)| (id, r.start))
        .collect();
    let mut insert = BTreeMap::<usize, Vec<&str>>::new();
    let mut at = end;
    for (id, span) in historic.iter().rev() {
        if ids.contains(id) {
            insert.entry(at).or_default().push(&old[span.clone()]);
        } else if let Some(pos) = positions.get(id) {
            at = *pos;
        }
    }
    for (at, group) in insert {
        edits.push((at, at, group.into_iter().rev().collect()));
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut result = live.to_owned();
    for (start, end, s) in edits.into_iter().rev() {
        result.replace_range(start..end, &s);
    }
    Ok(result)
}

pub(super) fn subset(current: &Editor, old: &Editor, ids: &Ids, pages: &Ids) -> io::Result<Parts> {
    let mut target = current.parts().clone();
    let mut selected = ids.clone();
    selected.extend(pages.iter().cloned());
    let previous =
        ObjectIndex::new(old, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let current_index =
        ObjectIndex::new(current, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let existing: Ids = current_index.entries().map(|row| row.id.clone()).collect();
    let rows: BTreeMap<_, _> = previous.entries().map(|row| (&row.id, row)).collect();
    let mut pending: Vec<_> = selected.iter().cloned().collect();
    while let Some(id) = pending.pop() {
        if let Some(row) = rows.get(&id) {
            for story in row.linked_stories().difference(&existing) {
                if selected.insert(story.clone()) {
                    pending.push(story.clone());
                }
            }
        }
    }
    let mut registered = Ids::new();
    let names: Ids = current
        .parts()
        .keys()
        .chain(old.parts().keys())
        .cloned()
        .collect();
    for name in names {
        let live = current.part(&name);
        let historical = old.part(&name);
        if live == historical {
            continue;
        }
        if name.starts_with("Spreads/") {
            if let (Some(a), Some(b)) = (live, historical) {
                target.insert(name, merge(a, b, &selected, false)?);
                continue;
            }
            let text = live.or(historical).unwrap();
            let ix = index(text)?;
            let spread_pages: Ids = ix
                .nodes
                .iter()
                .enumerate()
                .filter(|(i, _)| ix.local(text, *i) == "Page")
                .filter_map(|(i, _)| ix.value(text, i, "Self"))
                .collect();
            if !spread_pages.is_empty() && spread_pages.is_subset(pages) {
                registered.insert(name.clone());
            } else if children(text, false)?
                .1
                .iter()
                .any(|(id, _)| selected.contains(id))
            {
                return Err(io::Error::other(
                    "대상 스프레드가 변경되었습니다. 스프레드의 페이지를 함께 선택해 주세요.",
                ));
            } else {
                continue;
            }
        } else if name.starts_with("Stories/") {
            let text = live.or(historical).unwrap();
            let ix = index(text)?;
            if !ix.nodes.iter().enumerate().any(|(i, _)| {
                ix.local(text, i) == "Story"
                    && ix
                        .attr(text, i, "Self")
                        .is_some_and(|s| selected.contains(s))
            }) {
                continue;
            }
            registered.insert(name.clone());
        } else {
            continue;
        }
        if let Some(text) = historical {
            target.insert(name, text.into());
        } else {
            target.remove(&name);
        }
    }
    if !registered.is_empty() {
        target.insert(
            "designmap.xml".into(),
            merge(
                &target["designmap.xml"],
                &old.parts()["designmap.xml"],
                &registered,
                true,
            )?,
        );
    }
    Ok(target)
}

pub(super) fn locked(live: &Editor, target: &Parts, ids: &Ids, document: bool) -> io::Result<Ids> {
    let mut out = Ids::new();
    let mut layers = Ids::new();
    if let Some(design) = live.part("designmap.xml") {
        let ix = index(design)?;
        layers.extend(
            ix.nodes
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    ix.local(design, *i) == "Layer" && ix.attr(design, *i, "Locked") == Some("true")
                })
                .filter_map(|(i, _)| ix.value(design, i, "Self")),
        );
    }
    let old = ObjectIndex::new(live, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let changed_stories: Ids = old
        .entries()
        .filter(|r| {
            r.kind == folio_edit::object_index::ObjectKind::Story
                && target.get(&r.part) != live.parts().get(&r.part)
        })
        .map(|r| r.id.clone())
        .collect();
    for (path, text) in live
        .parts()
        .iter()
        .filter(|(p, _)| p.starts_with("Spreads/") || p.starts_with("MasterSpreads/"))
    {
        let spread_changed = target.get(path) != Some(text);
        if !spread_changed && changed_stories.is_empty() {
            continue;
        }
        let ix = index(text)?;
        for (i, _) in ix.nodes.iter().enumerate() {
            if (ix.attr(text, i, "Locked") == Some("true")
                || ix
                    .attr(text, i, "ItemLayer")
                    .is_some_and(|l| layers.contains(l)))
                && let Some(id) = ix.value(text, i, "Self")
                && ((spread_changed && (document || ids.contains(&id)))
                    || ix
                        .attr(text, i, "ParentStory")
                        .is_some_and(|s| changed_stories.contains(s)))
            {
                out.insert(id);
            }
        }
    }
    Ok(out)
}

/// Restore the missing object at its historic position, including the missing frames of a deleted story.
pub(crate) fn restore_deleted(live: &Editor, old: &Editor, id: &str, pages: &Ids, historical: &Session) -> io::Result<Editor> {
    let current = ObjectIndex::new(live, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let historic = ObjectIndex::new(old, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let existing: Ids = current.entries().map(|r| r.id.clone()).collect();
    if pages.is_empty() && existing.contains(id) { return Err(io::Error::other("개체가 이미 문서에 있습니다.")); }
    let historic_pages: Ids = historical.doc.spreads.iter().flat_map(|s| &s.pages).map(|p| p.id.clone()).collect();
    if !pages.is_subset(&historic_pages) {
        return Err(io::Error::other("삭제된 페이지의 원본 버전을 찾을 수 없습니다."));
    }
    let mut ids = units(old, historical, pages)?;
    ids.retain(|object| !existing.contains(object));
    if !existing.contains(id) { ids.insert(id.to_owned()); }
    for frame in historic.entries().filter(|row| row.linked_stories().contains(id)) {
        if existing.contains(&frame.id) {
            if !current.entries().any(|r| r.id == frame.id && r.linked_stories().contains(id)) {
                return Err(io::Error::other("텍스트 프레임의 연결이 변경되었습니다."));
            }
        } else { ids.insert(frame.id.clone()); }
    }
    let mut parts = subset(live, old, &ids, pages)?;
    let names: Ids = live.parts().keys().chain(parts.keys()).cloned().collect();
    let changes = names.into_iter().filter_map(|part| {
        let before = live.part(&part).map(str::to_owned);
        let after = parts.remove(&part);
        (before != after).then_some(folio_edit::ExternalChange::Part {part, before, after})
    }).collect();
    let mut restored = live.clone();
    restored.apply_restore("협업 개체 복원", changes, false).map_err(|e| io::Error::other(e.to_string()))?;
    if !pages.is_empty() {
        let rebuilt = ObjectIndex::new(&restored, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let mut unique = BTreeMap::new();
        for row in rebuilt.entries() {
            if unique.insert(&row.id, &row.sha256).is_some() {
                return Err(io::Error::other("복원할 개체의 식별자가 현재 문서와 겹칩니다."));
            }
        }
        if current.entries().any(|row| unique.get(&row.id) != Some(&&row.sha256)) {
            return Err(io::Error::other("복원하면 다른 페이지의 개체도 바뀝니다."));
        }
    }
    Ok(restored)
}
