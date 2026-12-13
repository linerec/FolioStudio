//! Version checkpoints use the exact document parts prepared by the save operation.
use crate::project::{FolioSession, PreparedPackage};
use folio_history::{Hash, Metadata, Part, Snapshot, Store, VersionKind};
use folio_project::format;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::{self, BufReader, Read}, sync::Arc};

pub(crate) const COMMANDS: &[&str] = &[
    "history.list",
    "history.get",
    "history.objectHistory",
    "history.pageHistory",
    "history.compare",
    "history.activity",
    "history.cleanup",
    "history.verify",
    "history.preview",
    "history.closePreview",
    "history.name",
    "history.restore",
    "history.release",
    "history.saveAsCopy",
    "history.exportActivity",
    "history.recoverAssets",
    "history.reexport",
];

mod activity_report;
mod commands;
mod restore;
mod selection;
pub(crate) use selection::restore_deleted;
mod placement;
mod sources;
pub(crate) use restore::dispatch_restore;
pub(crate) use sources::{RestoreSource, SourceHistory};
mod copy;
mod release;
pub(crate) use release::{close_release, dispatch_release};
mod assets;
pub(crate) use assets::{archive_managed, archive_reference};
mod preview;
pub(crate) use preview::{dispatch_preview, Previews, PrivateProject};

#[derive(Default)]
pub struct CaptureCache {
    // The working package is immutable for the lifetime of a document session.
    original: BTreeMap<String, Hash>,
    pub(crate) last_saved: Option<String>,
    pub(crate) changed: BTreeMap<String, (u64, Hash)>,
}

fn store(f: &FolioSession) -> io::Result<Store> {
    Store::open(&f.opened.project.root, &crate::recovery::user_dir()?)
}

fn meta(f: &FolioSession, kind: VersionKind, name: &str, note: &str) -> Metadata {
    Metadata {
        release: None, document: f.opened.manifest.id.clone(), utc_seconds: folio_project::util::now_secs(),
        offset_minutes: 0, authors: vec![folio_project::lock::user_name()], kind,
        name: name.into(), note: note.into(), changes: vec![],
    }
}

fn snapshot(f: &FolioSession, store: &Store, cache: &mut CaptureCache, p: &PreparedPackage, kind: VersionKind, name: &str, note: &str) -> io::Result<(Snapshot, BTreeMap<String,u64>)> {
    if cache.original.is_empty() {
        let mut zip = zip::ZipArchive::new(BufReader::new(File::open(f.package())?))?;
        let mut original = BTreeMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let path = entry.name()?.into_owned();
            if format::is_document_entry(&path) {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                original.insert(path, store.archive_blob(&bytes)?);
            }
        }
        original.insert("mimetype".into(), store.archive_blob(format::MIMETYPE.as_bytes())?);
        cache.original = original;
    }
    let mut parts: BTreeMap<_, _> = cache.original.iter().map(|(k,h)| (k.clone(), Part::Stored(h.clone()))).collect();
    let mut changed = BTreeMap::new();
    for (path, hash) in &p.known {
        parts.insert(path.clone(), Part::Stored(hash.clone()));
        if let Some(r) = p.revisions.get(path) { changed.insert(path.clone(), *r); }
    }
    for (path, value) in &p.changes {
        if !format::is_document_entry(path) { continue; }
        let Some(xml) = value else { parts.remove(path); continue; };
        // Copied graphics can receive labels from outside the editor's part revision.
        let revision = p.revisions.get(path);
        let part = match revision.and_then(|r| cache.changed.get(path).filter(|(old, _)| old == r)) {
            Some((_, h)) => Part::Stored(h.clone()),
            None => Part::Bytes(Arc::from(xml.as_bytes())),
        };
        if let Some(r) = revision { changed.insert(path.clone(), *r); }
        parts.insert(path.clone(), part);
    }
    for (path, bytes) in format::folio_entries(&p.manifest, p.saved_lines.as_deref(), p.report.as_deref()).map_err(io::Error::other)? {
        parts.insert(path.into(), Part::Bytes(Arc::from(bytes.as_ref())));
    }
    let parents = store.referenced_versions(&p.manifest.id)?.pop().map(|(_, h)| h).into_iter().collect();
    let (assets, fonts) = store.capture_references(&f.opened.project.root, &p.manifest)?;
    Ok((Snapshot { parts, assets, fonts, parents, meta: meta(f, kind, name, note) }, changed))
}

fn capture(session: &crate::Session, f: &FolioSession, p: &PreparedPackage, kind: VersionKind, name: &str, note: &str) -> io::Result<Hash> {
    let mut cache = f.history.lock().unwrap_or_else(|e| e.into_inner());
    let store = store(f)?;
    let (snapshot, revisions) = snapshot(f, &store, &mut cache, p, kind, name, note)?;
    let id = store.save_with_pages(&snapshot, |changes| placement::fill(session, changes))?;
    let tree = store.tree(&store.version(&id)?.revision.tree)?;
    cache.changed = revisions.into_iter().filter_map(|(path,rev)| {
        let digest = tree.parts.get(&path)?.clone();
        Some((path,(rev,digest)))
    }).collect();
    Ok(id)
}

pub fn record(session: &crate::Session, f: &FolioSession, p: &PreparedPackage, kind: VersionKind, name: &str, note: &str) -> Value {
    match capture(session, f, p, kind, name, note) {
        Ok(id) => json!({"ok":true,"version":id,"editLockUs":p.edit_lock_us,"reusedEdits":p.known.len()}),
        Err(e) => json!({"ok":false,"error":e.to_string(),"code":"historyWrite"}),
    }
}

pub use commands::dispatch;
