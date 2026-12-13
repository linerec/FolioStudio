//! Byte-exact units of a document. The caller supplies its existing SHA-256 function.
use crate::{EditError, Editor, Outcome, xml::Index};
use folio_preflight::{ItemPages, PageUse};
use std::{collections::{BTreeMap, BTreeSet}, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind { PageItem, Story }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub kind: ObjectKind,
    pub id: String,
    pub part: String,
    pub bytes: Range<usize>,
    pub sha256: String,
    stories: BTreeSet<String>,
}

impl Fingerprint {
    pub fn linked_stories(&self) -> &BTreeSet<String> { &self.stories }
}

pub struct ObjectIndex {
    doc: u64,
    tick: u64,
    parts: BTreeMap<String, Vec<Fingerprint>>,
    hash: fn(&[u8]) -> String,
}

fn indexed(part: &str) -> bool {
    part.ends_with(".xml") && (part.starts_with("Spreads/") || part.starts_with("Stories/"))
}

fn scan(part: &str, text: &str, hash: fn(&[u8]) -> String) -> Result<Vec<Fingerprint>, EditError> {
    let ix = Index::scan(text).map_err(|e| EditError::new("xml", format!("{part}: {e}")))?;
    let mut rows = Vec::new();
    let story = part.starts_with("Stories/");
    for (i, node) in ix.nodes.iter().enumerate() {
        let tag = ix.local(text, i);
        let span = if story {
            if tag != "Story" || ix.attr(text, i, "Self").is_none() ||
                node.parent.is_some_and(|p| ix.nodes[p].parent.is_some()) { continue; }
            0..text.len()
        } else {
            let Some(parent) = node.parent else { continue };
            if ix.local(text, parent) != "Spread" || ix.attr(text, parent, "Self").is_none() { continue; }
            if !crate::ops::is_item(&ix, text, i) && !matches!(tag, "EndnoteTextFrame" | "CheckBox" | "ComboBox" |
                "ListBox" | "RadioButton" | "TextBox" | "SignatureField" | "HtmlItem" | "Movie" | "Sound") { continue; }
            node.start..node.end
        };
        let Some(id) = ix.value(text, i, "Self") else { continue };
        let end = ix.nodes.partition_point(|n| n.start < node.end);
        let stories = (i..end).filter_map(|j| ix.value(text, j, "ParentStory")).collect();
        rows.push(Fingerprint { kind: if story { ObjectKind::Story } else { ObjectKind::PageItem }, id,
            part: part.into(), sha256: hash(text[span.clone()].as_bytes()), bytes: span, stories });
    }
    Ok(rows)
}

impl ObjectIndex {
    /// Use the project's SHA-256 implementation (folio_project::hash::sha256_bytes).
    pub fn new(editor: &Editor, sha256: fn(&[u8]) -> String) -> Result<Self, EditError> {
        let mut parts = BTreeMap::new();
        for (name, text) in editor.parts().iter().filter(|(n, _)| indexed(n)) {
            parts.insert(name.clone(), scan(name, text, sha256)?);
        }
        Ok(Self { parts, hash: sha256, doc: editor.doc, tick: editor.part_tick })
    }

    /// Accepts consecutive outcomes, including undo/redo and external edits. A missed changed
    /// part is reported before any records are replaced. Removed parts drop all their ranges.
    pub fn refresh(&mut self, editor: &Editor, outcome: &Outcome) -> Result<(), EditError> {
        let changed: BTreeSet<_> = outcome.parts.iter().filter(|p| indexed(p)).collect();
        if self.doc != editor.doc || editor.part_tick < self.tick || outcome.rev != editor.rev ||
            editor.part_revs.iter().any(|(p, tick)| *tick > self.tick && indexed(p) && !changed.contains(p)) {
            return Err(EditError::new("stale", "object index needs the current editor outcome"));
        }
        let mut updates = Vec::new();
        for p in changed {
            let rows = editor.part(p).map(|t| scan(p, t, self.hash)).transpose()?;
            updates.push((p, rows));
        }
        for (p, rows) in updates {
            match rows {
                Some(rows) => { self.parts.insert(p.clone(), rows); }
                None => { self.parts.remove(p); }
            }
        }
        self.tick = editor.part_tick;
        Ok(())
    }

    pub fn entries(&self) -> impl Iterator<Item = &Fingerprint> { self.parts.values().flatten() }

    /// Finds page items and the complete stories reachable from them, including stories of
    /// nested frames and text paths. A thread spanning two selected pages appears only once.
    pub fn for_pages(&self, pages: &[usize], placement: &ItemPages<'_>) -> Vec<&Fingerprint> {
        let selected: BTreeSet<_> = pages.iter().copied().collect();
        let mut found = Vec::new();
        let mut stories = BTreeMap::new();
        let mut pending = Vec::new();
        for row in self.entries() {
            if row.kind == ObjectKind::Story {
                stories.insert(row.id.as_str(), row);
            } else if placement.document_page(&row.id, PageUse::ParentPage).is_some_and(|p| selected.contains(&p)) {
                found.push(row);
                pending.extend(row.stories.iter());
            }
        }
        while let Some(id) = pending.pop() {
            if let Some(row) = stories.remove(id.as_str()) {
                found.push(row);
                pending.extend(row.stories.iter());
            }
        }
        found
    }
}
