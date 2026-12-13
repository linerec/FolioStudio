use super::{Job, Shared, field, missing, submit_job};
use crate::{
    model::{catalog::Catalog, space::Space, thread, working_copy},
    net::{connection::Channel, working_copy as wire},
    store::{
        blobs::{BlobStore, Digest},
        journal::child,
    },
};
use folio_collab_proto::transport::Transport;
use folio_edit::Editor;
use folio_project::{
    format::{self, Reference},
    paths::checked_project_path,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

pub(super) struct Source {
    decided: BTreeSet<Digest>,
    refresh: BTreeSet<String>,
    revision: u64,
    editor: Editor,
    catalog: Catalog,
    space: Space,
    person: String,
    file: PathBuf,
    /// Live asset records of the open document (saved manifest plus unsaved placements).
    references: Vec<Reference>,
}
impl Job {
    pub fn is_working_copy(&self) -> bool {
        self.copy.is_some()
    }
    pub fn working_copy(&self, editor: Editor, catalog: Catalog, file: &Path, references: Vec<Reference>) -> io::Result<Value> {
        let mut store = self.shared.storage()?;
        store.usable()?;
        if store.record.closing {
            return Err(missing());
        }
        let space = &store.record.state.space;
        let device = space
            .devices
            .get(&self.device)
            .filter(|d| d.allowed)
            .ok_or_else(missing)?;
        if field(&self.request, "document")? != catalog.document
            || space.visible(&device.person, &catalog.document).is_empty()
        {
            return Err(missing());
        }
        let person = device.person.clone();
        follow_kept(&mut store, &editor, &catalog)?;
        let space = store.record.state.space.clone();
        let index =
            folio_edit::object_index::ObjectIndex::new(&editor, folio_project::hash::sha256_bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
        let pages = space.visible(&person, &catalog.document);
        let mut blobs = store.journal.blobs()?;
        let mut heads = std::collections::BTreeMap::new();
        for row in index.entries().filter(|r| catalog.shown_to(&r.id, &pages, &space, &person)) {
            let xml = editor
                .part(&row.part)
                .and_then(|s| s.get(row.bytes.clone()))
                .ok_or_else(missing)?;
            let shown = thread::project(&space, &catalog.document, &person, &row.id, xml).map_err(io::Error::other)?;
            // The version is of the bytes the working copy holds (collab-c16).
            let held = crate::model::working_copy::shown_object(shown.as_deref().unwrap_or(xml))?;
            heads.insert(row.id.clone(), blobs.put(held.as_bytes())?);
        }
        if !store
            .record
            .state
            .issued_heads(&self.device, &catalog.document, &heads)
        {
            store.update(|r| r.state.issue(&self.device, &catalog, &heads))?;
        }
        // Answer only receipts issued to this device, from the same snapshot as the parts.
        // Keeping the host version can require a refresh even when the host part never changed.
        let mut decided = BTreeSet::new();
        let mut refresh = BTreeSet::new();
        if let Some(requested) = self.request["refresh"].as_array() {
            let objects: BTreeSet<_> = requested.iter().filter_map(Value::as_str).collect();
            for row in index.entries() {
                if objects.contains(row.id.as_str()) && heads.contains_key(&row.id) {
                    refresh.insert(row.part.clone());
                }
            }
        }
        if let Some(requested) = self.request["reviews"].as_array() {
            let state = &store.record.state;
            for value in requested {
                let key: Digest = serde_json::from_value(value.clone())?;
                if !state.decisions.entries.contains_key(&key) {
                    continue;
                }
                let Some(c) = state.ledger.conflicts.get(&key) else { continue };
                if c.device == self.device && c.document == catalog.document && heads.contains_key(&c.object) {
                    if let Some(row) = index.entries().find(|row| row.id == c.object) {
                        refresh.insert(row.part.clone());
                        decided.insert(key);
                    }
                }
            }
        }
        self.copy
            .as_ref()
            .ok_or_else(missing)?
            .send(Source {
                decided,
                refresh,
                revision: store.record.revision,
                editor,
                catalog,
                space,
                person,
                file: file.into(),
                references,
            })
            .map_err(|_| missing())?;
        Ok(Value::Null)
    }
}

/// Moves kept-thread ranges (16-23) to the host's text now and records the overflow the
/// host composition measures, before anything is projected from them.
pub(in crate::net::host) fn follow_kept(store: &mut crate::net::host::state::Storage, editor: &Editor, catalog: &Catalog) -> io::Result<()> {
    if let Some(kept) = thread::followed(&store.record.state.space, editor, catalog) {
        let document = catalog.document.clone();
        store.update(|r| {
            r.state.space.kept.insert(document.clone(), kept.clone());
            Ok(())
        })?;
    }
    Ok(())
}

struct ProjectBlobs<'a> {
    root: &'a Path,
    refs: Vec<Reference>,
}
impl BlobStore for ProjectBlobs<'_> {
    fn put(&mut self, _: &[u8]) -> io::Result<Digest> {
        Err(missing())
    }
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>> {
        for r in self
            .refs
            .iter()
            .filter(|r| r.sha256.as_deref() == Some(key.as_str()))
        {
            let Some(rel) = &r.path else { continue };
            let path = checked_project_path(self.root, rel.as_str()).map_err(io::Error::other)?;
            let m = fs::metadata(&path)?;
            if !m.is_file() || m.len() > wire::MAX_FILE || super::super::files::online_only(&m) {
                return Err(missing());
            }
            let bytes = fs::read(path)?;
            if Digest::of(&bytes) == *key {
                return Ok(bytes);
            }
        }
        Err(missing())
    }
}
fn source(service: &Arc<Shared>, id: &str, request: &Value) -> io::Result<Source> {
    let (copy, rx) = mpsc::sync_channel(1);
    submit_job(service, id, request, Some(copy))?;
    rx.recv().map_err(|_| missing())
}
pub(in crate::net::host) async fn update<T: Transport>(
    channel: &mut Channel<T>,
    shared: Arc<Shared>,
    device: &str,
    req: &Value,
) -> io::Result<()> {
    let id = device.to_owned();
    let service = shared.clone();
    let req = req.clone();
    let (bytes, person, document, pages) = tokio::task::spawn_blocking(move || -> io::Result<_> {
        let source = source(&service, &id, &req)?;
        let mut known: std::collections::BTreeMap<String, Digest> = serde_json::from_value(req["parts"].clone())?;
        let filtered = working_copy::projection(
            &source.editor,
            &source.space,
            &source.person,
            &source.catalog,
        )?;
        let pages = source
            .space
            .visible(&source.person, &source.catalog.document);
        let bytes = if let Some(copy) = req["recoverCopy"].as_str() {
            let mut basis = service.storage()?.journal.copy_basis(&id, &source.catalog.document, copy)?;
            basis.base.retain(|object, _| source.catalog.shown_to(object, &pages, &source.space, &source.person));
            basis.part_heads.retain(|name, _| filtered.parts.contains_key(name));
            serde_json::to_vec(&basis)?
        } else {
            known.retain(|name, _| !source.refresh.contains(name));
            let mut delta = filtered.delta_with_assets(&known, &source.references);
            delta.decided = source.decided;
            serde_json::to_vec(&delta)?
        };
        Ok((
            bytes,
            source.person,
            source.catalog.document,
            pages,
        ))
    })
    .await??;
    crate::net::participant::projection::send(channel, &bytes, || {
        permitted(&shared, device, &person, &document, &pages)
    })
    .await
}
fn permitted(
    shared: &Shared,
    device: &str,
    person: &str,
    document: &str,
    pages: &BTreeSet<String>,
) -> io::Result<()> {
    let store = shared.storage()?;
    store.usable()?;
    let space = &store.record.state.space;
    if store.record.closing
        || !space
            .devices
            .get(device)
            .is_some_and(|d| d.allowed && d.person == person)
        || !pages.is_subset(&space.visible(person, document))
    {
        return Err(missing());
    }
    Ok(())
}
pub(in crate::net::host) async fn transfer<T: Transport>(
    channel: &mut Channel<T>,
    shared: Arc<Shared>,
    device: &str,
    req: &Value,
) -> io::Result<()> {
    let service = shared.clone();
    let id = device.to_owned();
    let request = req.clone();
    let prepared = tokio::task::spawn_blocking(move || -> io::Result<_> {
        let source = source(&service, &id, &request)?;
        let folder = child(&service.settings, "collab-transfers", true)?;
        let stage = wire::Stage::new(&folder)?;
        let target = stage.0.join("copy");
        let (manifest, _) = format::read_manifest(&source.file).map_err(io::Error::other)?;
        let conditional = request["ifReadOnly"] == true;
        if conditional {
            let hash: Digest = serde_json::from_value(request["assetHash"].clone())?;
            if !working_copy::asset_access::read_only(&source.editor, &source.catalog, &source.space, &source.person, &manifest, &hash)? {
                return Ok(None);
            }
        }
        let blobs = ProjectBlobs {
            root: &service.root,
            refs: manifest.references,
        };
        working_copy::create(
            &source.file,
            &target,
            &source.editor,
            &source.space,
            &source.person,
            &source.catalog,
            &blobs,
        )?;
        let pages = source
            .space
            .visible(&source.person, &source.catalog.document);
        let mut entries = wire::inventory(&target, &source.space.id)?;
        if request.get("assetHash").is_none() {
            let copy = folio_project::manifest::load(&target).map_err(io::Error::other)?;
            let basis = crate::store::participant::ParticipantStore::open(&target)?.load()?;
            service.storage()?.journal.remember_copy(&id, &source.catalog.document, copy.id(), &basis.replica)?;
        }
        if let Some(value) = request.get("assetHash") {
            let hash: Digest = serde_json::from_value(value.clone())?;
            entries.retain(|e| e.is_asset(&hash));
            if entries.len() != 1 { return Err(missing()) }
        }
        Ok(Some((
            conditional.then_some(source.revision),
            stage,
            target,
            entries,
            pages,
            source.person,
            source.catalog.document,
        )))
    })
    .await?;
    if matches!(prepared, Ok(None)) {
        return channel.send(br#"{"ok":true,"keepLocal":true}"#).await;
    }
    let Ok(Some((revision, _stage, target, entries, pages, person, document))) = prepared else {
        channel
            .send(&serde_json::to_vec(&json!({"ok":false}))?)
            .await?;
        return Err(missing());
    };
    let permitted = || {
        if let Some(revision) = revision && shared.storage()?.record.revision != revision { return Err(missing()); }
        permitted(&shared, device, &person, &document, &pages)
    };
    permitted()?;
    if entries.iter().any(wire::Entry::is_font) {
        let mut store = shared.storage()?;
        if !store.record.font_devices.contains(device) {
            store.update(|r| {
                if r.closing {
                    return Err(missing());
                }
                r.font_devices.insert(device.to_owned());
                Ok(())
            })?;
        }
    }
    let reuse = req["reuseChunks"] == true && req.get("assetHash").is_none();
    wire::send(channel, &target, &entries, revision.is_some(), reuse, permitted).await
}
