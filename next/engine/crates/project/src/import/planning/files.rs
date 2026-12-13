//! File references shared by graphic placements and other IDML parts.

use crate::format::RefKind;
use crate::import::names::{Names, file_name, recorded_name};
use crate::import::{Item, Renamed, Src};
use crate::paths::{self, RelPath};
use std::collections::HashMap;
use std::path::Path;

/// The first occurrence determines the item and reserves its destination name.
pub(super) struct PlannedFiles<'a> {
    root: &'a Path,
    assets: &'a RelPath,
    by_source: HashMap<String, usize>,
    by_hint: HashMap<String, usize>,
    names: Names,
    pub(super) items: Vec<Item>,
    pub(super) renamed: Vec<Renamed>,
}

impl<'a> PlannedFiles<'a> {
    pub(super) fn new(root: &'a Path, assets: &'a RelPath) -> Self {
        Self {
            root, assets, by_source: HashMap::new(), by_hint: HashMap::new(),
            names: Names::default(), items: Vec::new(), renamed: Vec::new(),
        }
    }

    /// Reserve the destination and record the original name before content deduplication.
    pub(super) fn reserve_destination(&mut self, dir: &RelPath, wanted: &str) -> (RelPath, Option<String>) {
        let (name, changed) = self.names.unique(self.root, dir, wanted);
        let dest = dir.join(&name).unwrap();
        if changed {
            self.renamed.push(Renamed { from: wanted.to_owned(), to: name });
            (dest, Some(recorded_name(wanted)))
        } else {
            (dest, None)
        }
    }

    /// Returns the item index and whether this call added it.
    pub(super) fn source(&mut self, key: String, build: impl FnOnce(&mut Self) -> Item) -> (usize, bool) {
        if let Some(&idx) = self.by_source.get(&key) {
            return (idx, false);
        }
        let item = build(self);
        let idx = add_item(&mut self.items, item);
        self.by_source.insert(key, idx);
        (idx, true)
    }

    pub(super) fn found(&mut self, path: &Path, kind: RefKind, recorded_size: Option<u64>) -> (usize, bool) {
        self.source(paths::collision_key(&path.to_string_lossy()), |files| {
            let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
            let (src, dest, original_name) = match paths::relative_to_root(files.root, path) {
                Ok(rel) => (Src::Keep(rel.clone()), rel, None),
                Err(_) => {
                    let disk = file_name(path);
                    let (dest, original) = files.reserve_destination(files.assets, &disk);
                    (Src::Copy(path.to_owned()), dest, original)
                }
            };
            let status = if recorded_size.is_some_and(|size| size != bytes) { "modified" } else { "found" };
            Item {
                kind, src, dest: Some(dest), hash_named: false, bytes, original_name,
                status: Some(status), hint: None, font: None, hash_only: None,
            }
        })
    }

    pub(super) fn unresolved(&mut self, hint: &str, kind: RefKind, status: &'static str) -> usize {
        *self.by_hint.entry(hint.to_owned()).or_insert_with(|| {
            add_item(&mut self.items, Item {
                kind, src: Src::None, dest: None, hash_named: false, bytes: 0, original_name: None,
                status: Some(status), hint: Some(hint.to_owned()), font: None, hash_only: None,
            })
        })
    }
}

fn add_item(items: &mut Vec<Item>, item: Item) -> usize {
    let index = items.len();
    items.push(item);
    index
}
