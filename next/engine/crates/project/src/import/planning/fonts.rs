//! Font faces, packaging permissions and per-file planning.

use super::files::PlannedFiles;
use crate::format::{FontFacts, RefKind};
use crate::import::names::{file_name, recorded_name};
use crate::import::{FontRow, Item, Prepared, Src};
use crate::manifest::Project;
use crate::paths::{self, RelPath};
use folio_package::fonts;
use folio_text::{FontSource, FontStore};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

fn font_version(store: &FontStore, family: &str, style: &str, table: &[folio_model::FontInfo]) -> Option<String> {
    let r = store.resolve(family, style, table);
    store
        .with_face(r.font, |f| {
            f.names()
                .into_iter()
                .filter(|n| n.name_id == 5)
                .find_map(|n| n.to_string())
        })
        .flatten()
}

struct FontUse {
    row: usize,
    facts: FontFacts,
}

struct FontFile {
    path: PathBuf,
    source: FontSource,
    faces: Vec<(u32, bool)>,
    uses: Vec<FontUse>,
}

/// Rows follow document order. Files follow the first use of each source path.
fn collect_faces(p: &Prepared<'_>, items: &mut Vec<Item>) -> (Vec<FontRow>, Vec<FontFile>) {
    let store = p.fonts;
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    let mut by_file: HashMap<PathBuf, usize> = HashMap::new();
    for (family, style) in &p.doc.fonts_used {
        let version = font_version(store, family, style, &p.doc.font_table);
        let Some((face, cjk)) = fonts::exact_face(store, family, style, &p.doc.font_table) else {
            let installed = store.faces().iter().any(|i| i.family.eq_ignore_ascii_case(family));
            let action = if installed { "substituted" } else { "missing" };
            rows.push(FontRow {
                family: family.clone(), style: style.clone(), action,
                code: None, reason: None, file: None, version: None,
            });
            let facts = FontFacts {
                family: family.clone(), style: style.clone(), status: action.into(),
                ..Default::default()
            };
            items.push(Item {
                kind: RefKind::Font, src: Src::None, dest: None, hash_named: false, bytes: 0,
                original_name: None, status: Some(action), hint: None, font: Some(facts), hash_only: None,
            });
            continue;
        };
        let cjk_script = cjk || p.doc.font_table.iter().any(|f| {
            &f.family == family && &f.style == style && f.writing_script.is_some_and(fonts::is_cjk_script)
        });
        let path = (*face.path).clone();
        let index = *by_file.entry(path.clone()).or_insert_with(|| {
            groups.push(FontFile { path, source: face.source, faces: Vec::new(), uses: Vec::new() });
            groups.len() - 1
        });
        let group = &mut groups[index];
        match group.faces.iter_mut().find(|f| f.0 == face.index) {
            Some(f) => f.1 |= cjk_script,
            None => group.faces.push((face.index, cjk_script)),
        }
        group.uses.push(FontUse {
            row: rows.len(),
            facts: FontFacts {
                family: family.clone(), style: style.clone(), postscript: face.postscript,
                version: version.clone().unwrap_or_default(), ..Default::default()
            },
        });
        rows.push(FontRow {
            family: family.clone(), style: style.clone(), action: "copy",
            code: None, reason: None, file: Some(file_name(&face.path)), version,
        });
    }
    (rows, groups)
}

impl FontFile {
    fn plan_copy(&self, project: &Project, fonts_dir: &RelPath, rows: &mut [FontRow], files: &mut PlannedFiles<'_>, bytes: u64) {
        let (src, dest, original_name) = match paths::relative_to_root(&project.root, &self.path) {
            Ok(rel) => (Src::Keep(rel.clone()), rel, None),
            Err(_) => {
                let disk = file_name(&self.path);
                let name = files.unique_name(fonts_dir, &disk);
                let dest = fonts_dir.join(&name).unwrap();
                (Src::Copy(self.path.clone()), dest, (name != disk).then(|| recorded_name(&disk)))
            }
        };
        for usage in &self.uses {
            rows[usage.row].file = Some(dest.to_string());
        }
        // One reference per file, with metadata from the first face it serves.
        let mut facts = self.uses[0].facts.clone();
        facts.status = "copied".into();
        files.items.push(Item {
            kind: RefKind::Font, src, dest: Some(dest), hash_named: false, bytes, original_name,
            status: Some("copied"), hint: None, font: Some(facts), hash_only: None,
        });
    }

    fn record_only(self, skip: fonts::Skip, rows: &mut [FontRow], items: &mut Vec<Item>, bytes: u64) {
        for FontUse { row, mut facts } in self.uses {
            let row = &mut rows[row];
            row.action = "record";
            row.code = Some(skip.code);
            row.reason = Some(skip.reason.clone());
            facts.status = skip.code.into();
            facts.reason = Some(skip.reason.clone());
            items.push(Item {
                kind: RefKind::Font, src: Src::None, dest: None, hash_named: false, bytes,
                original_name: None, status: Some("notCopied"), hint: None,
                font: Some(facts), hash_only: Some(self.path.clone()),
            });
        }
    }
}

pub(super) fn plan(project: &Project, p: &Prepared<'_>, fonts_dir: &RelPath, files: &mut PlannedFiles<'_>) -> (Vec<FontRow>, Value) {
    let (mut rows, groups) = collect_faces(p, &mut files.items);
    let (mut copy, mut record) = (0, 0);
    for group in groups {
        let bytes = std::fs::metadata(&group.path).map_or(0, |m| m.len());
        match fonts::decide(&group.path, group.source, &group.faces, false) {
            Ok(_) => {
                copy += group.uses.len();
                group.plan_copy(project, fonts_dir, &mut rows, files, bytes);
            }
            Err(skip) => {
                record += group.uses.len();
                group.record_only(skip, &mut rows, &mut files.items, bytes);
            }
        }
    }
    let missing = rows.iter().filter(|r| r.action == "missing").count();
    let substituted = rows.iter().filter(|r| r.action == "substituted").count();
    (rows, json!({"used": p.doc.fonts_used.len(), "copy": copy, "record": record, "missing": missing, "substituted": substituted}))
}
