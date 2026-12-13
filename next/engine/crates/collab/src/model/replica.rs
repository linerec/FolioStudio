use super::{catalog::Catalog, space::Space};
use crate::store::blobs::Digest;
use folio_edit::{
    Editor, ExternalChange, Outcome,
    object_index::{Fingerprint, ObjectIndex},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Fingerprints = BTreeMap<String, Digest>;

/// Only the host can construct the authoritative object list. IDs supplied by a
/// reconnecting peer cannot enlarge the response.
pub fn visible_versions(
    space: &Space,
    person: &str,
    catalog: &Catalog,
    current: &Fingerprints,
) -> Fingerprints {
    let pages = space.visible(person, &catalog.document);
    current
        .iter()
        .filter(|(id, _)| catalog.shown_to(id, &pages, space, person))
        .map(|(id, d)| (id.clone(), d.clone()))
        .collect()
}
pub fn differences(current: &Fingerprints, known: &Fingerprints) -> Fingerprints {
    current
        .iter()
        .filter(|(id, d)| known.get(*id) != Some(*d))
        .map(|(id, d)| (id.clone(), d.clone()))
        .collect()
}

pub fn replace(
    editor: &mut Editor,
    row: &Fingerprint,
    expected: &Digest,
    xml: &str,
) -> Result<Outcome, String> {
    replace_with(editor, row, expected, xml, None)
}

/// The same replacement as one local undo step named `label` (a received new picture
/// version: undo returns the frame to the previous reference).
pub fn replace_as_step(
    editor: &mut Editor,
    row: &Fingerprint,
    expected: &Digest,
    xml: &str,
    label: &str,
) -> Result<Outcome, String> {
    replace_with(editor, row, expected, xml, Some(label))
}

fn replace_with(
    editor: &mut Editor,
    row: &Fingerprint,
    expected: &Digest,
    xml: &str,
    step: Option<&str>,
) -> Result<Outcome, String> {
    let old = editor
        .part(&row.part)
        .and_then(|s| s.get(row.bytes.clone()))
        .ok_or("staleObject")?;
    if Digest::of(old.as_bytes()) != *expected {
        return Err("staleObject".into());
    }
    let change = ExternalChange::Text {
        part: row.part.clone(),
        at: row.bytes.start,
        removed: old.into(),
        inserted: xml.into(),
    };
    match step {
        Some(label) => editor.apply_restore(label, vec![change], false),
        None => editor.apply_external("collaboration", vec![change]),
    }
    .map_err(|e| e.to_string())
}

#[derive(Default, Serialize, Deserialize)]
pub struct Replica {
    pub base: Fingerprints,
    #[serde(default)]
    pub part_heads: Fingerprints,
    pub waiting: BTreeSet<String>,
}
#[derive(Debug, Eq, PartialEq)]
pub enum Update {
    Applied,
    Unchanged,
    Waiting,
    Stale,
}

impl Replica {
    /// Clear a pending edit only if the working bytes still match the version
    /// reviewed by the host. Later local edits keep their pending status.
    pub fn decided(
        &mut self,
        editor: &mut Editor,
        row: &Fingerprint,
        reviewed: &Digest,
        authoritative: &str,
    ) -> Result<Update, String> {
        if !self.waiting.contains(&row.id) {
            return Ok(Update::Stale);
        }
        let local = editor
            .part(&row.part)
            .and_then(|s| s.get(row.bytes.clone()))
            .ok_or("staleObject")?;
        if Digest::of(local.as_bytes()) != *reviewed {
            return Ok(Update::Waiting);
        }
        replace(editor, row, reviewed, authoritative)?;
        self.base
            .insert(row.id.clone(), Digest::of(authoritative.as_bytes()));
        self.waiting.remove(&row.id);
        Ok(Update::Applied)
    }
    /// A missing local file is never a delete operation. Created and deleted
    /// layout objects require a separate, explicit operation.
    pub fn outgoing(&self, working: &Fingerprints, owned: &BTreeSet<String>) -> Fingerprints {
        differences(working, &self.base)
            .into_iter()
            .filter(|(id, _)| owned.contains(id) && !self.waiting.contains(id))
            .collect()
    }
    /// An ACK only advances the version actually sent. Subsequent local edits
    /// remain in outgoing even when the ACK arrives after those edits.
    pub fn acknowledge(&mut self, id: &str, old: &Digest, accepted: Digest) -> bool {
        if self.base.get(id) != Some(old) {
            return false;
        }
        self.base.insert(id.into(), accepted);
        true
    }
    pub fn incoming(
        &mut self,
        editor: &mut Editor,
        row: &Fingerprint,
        old: &Digest,
        xml: &str,
    ) -> Result<Update, String> {
        let incoming = Digest::of(xml.as_bytes());
        let local = editor
            .part(&row.part)
            .and_then(|s| s.get(row.bytes.clone()))
            .ok_or("staleObject")?;
        let current = Digest::of(local.as_bytes());
        if self.base.get(&row.id) == Some(&incoming) {
            return Ok(Update::Unchanged);
        }
        if self.base.get(&row.id) != Some(old) {
            return Ok(Update::Stale);
        }
        if current != *old && current != incoming {
            self.waiting.insert(row.id.clone());
            return Ok(Update::Waiting);
        }
        if current != incoming {
            replace(editor, row, old, xml)?;
        }
        self.base.insert(row.id.clone(), incoming);
        self.waiting.remove(&row.id);
        Ok(Update::Applied)
    }
}

pub fn conflict_preview(
    editor: &Editor,
    object: &str,
    host: &Digest,
    incoming: &str,
    page: usize,
    budget: usize,
    render: impl FnOnce(&Editor, usize) -> Result<folio_render::Raster, String>,
) -> Result<(Vec<u8>, u32, u32), String> {
    let mut copy = editor.clone();
    let index =
        ObjectIndex::new(&copy, folio_project::hash::sha256_bytes).map_err(|e| e.to_string())?;
    let mut rows = index.entries().filter(|r| r.id == object);
    let row = rows.next().ok_or("unknownObject")?;
    if rows.next().is_some() {
        return Err("duplicateObjectId".into());
    }
    replace(&mut copy, row, host, incoming)?;
    folio_render::bounded_png(render(&copy, page)?, budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_updates_and_preview_preserve_local_edits() {
        let original = r#"<Story Self="u1"><ParagraphStyleRange><CharacterStyleRange><Content>one</Content></CharacterStyleRange></ParagraphStyleRange></Story>"#;
        let path = "Stories/Story_u1.xml";
        let mut ed = Editor::new([(path.into(), original.into())].into());
        let hash = Digest::of(original.as_bytes());
        let next = original.replace("one", "two");
        let png = conflict_preview(&ed, "u1", &hash, &next, 2, 4096, |copy, page| {
            assert_eq!(page, 2);
            assert_eq!(copy.part(path), Some(next.as_str()));
            Ok(folio_render::Raster {
                width: 2,
                height: 2,
                rgba: vec![200; 16],
                stats: Default::default(),
            })
        })
        .unwrap();
        assert_eq!(&png.0[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(ed.part(path), Some(original));
        let mut peer = Replica {
            base: [("u1".into(), hash.clone())].into(),
            ..Default::default()
        };
        let ix = ObjectIndex::new(&ed, folio_project::hash::sha256_bytes).unwrap();
        let row = ix.entries().next().unwrap();
        replace(&mut ed, row, &hash, &original.replace("one", "red")).unwrap();
        assert_eq!(
            peer.incoming(&mut ed, row, &hash, &next).unwrap(),
            Update::Waiting
        );
        assert_eq!(ed.part(path), Some(original.replace("one", "red").as_str()));
        assert!(peer.waiting.contains("u1"));
    }
}
