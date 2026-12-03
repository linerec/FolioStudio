//! File URIs and compatibility findings from the IDML parts.

use super::files::PlannedFiles;
use crate::format::RefKind;
use crate::idmlparts::{self, Edits};
use crate::import::{GraphicPlan, Prepared, for_each_part, messages::Warnings};
use crate::limits::Hit;
use folio_links::LinkStatus;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub(super) struct Parts {
    pub(super) uris: BTreeMap<String, usize>,
    pub(super) other_files: Vec<Value>,
    pub(super) differences: Vec<Hit>,
}

pub(super) fn plan(p: &Prepared<'_>, gplans: &[GraphicPlan], files: &mut PlannedFiles<'_>, warnings: &mut Warnings) -> Parts {
    let mut uris: BTreeMap<String, usize> = BTreeMap::new();
    let mut other_files = Vec::new();
    let mut found_uris: Vec<String> = Vec::new();
    // Links of the graphics table are rewritten by Link Self; any other `file:` URI
    // (including Link elements Folio does not model) is collected here.
    let known_links: HashMap<String, String> = gplans.iter().filter_map(|g| g.link_self.clone()).map(|s| (s, String::new())).collect();
    let mut collect = |u: &str| {
        found_uris.push(u.to_string());
        None
    };
    let mut edits = Edits { link_uris: known_links, other_uri: Some(&mut collect), native_paths: true, ..Default::default() };
    let mut limits = crate::limits::Scanner::new();
    if let Err(e) = for_each_part(p.idml, &mut |name, text| {
        limits.feed(name, text);
        if idmlparts::worth_scanning(name, text) {
            let _ = idmlparts::rewrite(name, text, &mut edits);
        }
    }) {
        warnings.push("import.idml.parts", format!("IDML 부분을 읽지 못했습니다: {e}"), json!({"error":e}));
    }
    drop(edits);
    for u in found_uris {
        if uris.contains_key(&u) {
            continue;
        }
        let status = (p.resolve_uri)(&u);
        let idx = match &status {
            // a document another one links to (a content link) is the project's own document or not here: no copy of it, only its address as a hint
            LinkStatus::Found { path, .. } if !is_document_path(&u) => files.found(path, RefKind::File, None).0,
            _ => files.unresolved(&u, RefKind::File, "missing"),
        };
        // names only: absolute paths stay in the reference's hint, nowhere else
        let shown = folio_links::parse_uri(&u).and_then(|l| l.file_name().map(str::to_string)).unwrap_or_default();
        other_files.push(json!({"name": shown, "found": matches!(status, LinkStatus::Found { .. }) && !is_document_path(&u)}));
        uris.insert(u, idx);
    }
    Parts { uris, other_files, differences: limits.hits() }
}

/// Whether a path names an InDesign (or Folio) document: what a content link to another document points at.
fn is_document_path(u: &str) -> bool {
    let lower = u.to_lowercase();
    [".indd", ".indt", ".indb", ".idml", ".inx", ".folio"].iter().any(|e| lower.ends_with(e))
}
