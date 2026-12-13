//! Builds an import plan in reference order: graphics, other IDML URIs, then fonts.

mod files;
mod fonts;
mod graphics;
mod parts;
mod reader;
mod returned;

pub(super) use graphics::graphics_of;

use self::files::PlannedFiles;
use super::messages::Warnings;
use super::names::{file_name, free_document_name};
use super::{Count, Item, Plan, Prepared, Src};
use crate::format::RefKind;
use crate::manifest::Project;
use crate::paths::{RelPath, fix_name, split_ext};
use serde_json::json;
use std::time::Instant;

/// Plans importing `p` into `project` as `document` (root-relative `.folio` path).
pub fn plan(project: &Project, document: &RelPath, p: &Prepared<'_>) -> Plan {
    let started = Instant::now();
    let root = &project.root;
    let mut warnings = Warnings::default();
    let stem = split_ext(document.file_name()).0.to_string();
    let assets_root = RelPath::parse(&fix_name(&project.file.settings.assets_folder)).unwrap_or_else(|_| RelPath::parse("assets").expect("assets is a valid fixed project folder"));
    let assets = assets_root.join(&fix_name(&stem)).unwrap_or_else(|_| assets_root.clone());
    let fonts_dir = RelPath::parse(&fix_name(&project.file.settings.fonts_folder)).unwrap_or_else(|_| RelPath::parse("fonts").expect("fonts is a valid fixed project folder"));

    let mut files = PlannedFiles::new(root, &assets);
    let reader = reader::ReaderFiles::new(p, &assets, &mut warnings);
    let (gplans, counts) = graphics::plan(p, &reader, &mut files, &returned::read(project, p));
    let parts::Parts { other_files, uris, differences } = parts::plan(p, &gplans, &mut files, &mut warnings);
    let (font_rows, font_counts) = fonts::plan(project, p, &fonts_dir, &mut files);
    let PlannedFiles { items, renamed, .. } = files;

    let mut long_paths = Vec::new();
    let mut copy = Count::default();
    for it in &items {
        if matches!(it.src, Src::Copy(_) | Src::Move(_)) {
            copy.count += 1;
            copy.bytes += it.bytes;
        }
        if let Some(d) = &it.dest
            && !it.hash_named
            && d.is_long()
        {
            long_paths.push(d.to_string());
        }
    }
    let preview_count = Count { count: items.iter().filter(|i| i.kind == RefKind::Preview).count(), bytes: items.iter().filter(|i| i.kind == RefKind::Preview).map(|i| i.bytes).sum() };
    let emb: Vec<&Item> = items.iter().filter(|i| i.kind == RefKind::Embedded).collect();
    let embedded_counts = json!({"files": emb.len(), "bytes": emb.iter().map(|i| i.bytes).sum::<u64>(), "graphics": gplans.iter().filter(|g| g.embedded.is_some()).count()});
    let document_exists = document.on_disk(root).exists();
    let suggestion = document_exists.then(|| free_document_name(root, document)).flatten();
    if document.is_long() {
        long_paths.push(document.to_string());
    }
    let source = json!({"name": file_name(p.source), "kind": p.kind, "bytes": p.source_bytes, "sha256": p.source_sha256,
                        "pages": p.doc.spreads.iter().map(|s| s.pages.len()).sum::<usize>(), "stories": p.doc.stories.len()});
    Plan {
        source,
        document: document.clone(),
        document_exists,
        suggestion,
        assets,
        links: counts,
        previews: preview_count,
        embedded: embedded_counts,
        fonts: font_rows,
        font_counts,
        other_files,
        renamed,
        long_paths,
        copy,
        warnings: warnings.text,
        warning_messages: warnings.messages,
        differences,
        ms: started.elapsed().as_secs_f64() * 1000.0,
        items,
        graphics: gplans,
        uris,
    }
}
