//! The device signs the immutable host snapshot. Only its digest leaves the host.
use super::{missing, state::Record};
use crate::model::versions::Submission;
use folio_collab_proto::device::DeviceKeys;
use folio_edit::Editor;
use folio_history::{
    Hash, Metadata, Part, Revision, Signature, Snapshot, Store, VERSION_DOMAIN, Version,
    VersionKind, signing_bytes,
};
use folio_project::{format, hash::sha256_file, paths::checked_project_path};
use crate::store::history::Milestones;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, path::Path};

impl Milestones {
    pub fn flush(&self, store: &Store) -> io::Result<()> {
        for version in &self.pending {
            store.publish_collaboration(version)?;
        }
        Ok(())
    }
    pub fn check(&self, store: &Store) -> io::Result<()> {
        for (doc, head) in &self.heads {
            if !store.referenced_versions(doc)?.contains(head) {
                return Err(super::super::rollback());
            }
        }
        Ok(())
    }
    fn stage(&mut self, version: Version) -> io::Result<Hash> {
        let id = Store::signed_version_id(&version)?;
        let pair = (version.revision.sequence, id.clone());
        let head = self
            .heads
            .entry(version.revision.meta.document.clone())
            .or_insert_with(|| pair.clone());
        // Two devices can sign sibling revisions before either receives a reply.
        if pair.0 > head.0 {
            *head = pair;
        }
        self.pending.push(version);
        Ok(id)
    }
}
fn metadata(doc: &str, kind: VersionKind, name: &str, actor: &str, note: &str) -> Metadata {
    Metadata {
        release: None,
        document: doc.into(),
        utc_seconds: super::now() as i64,
        offset_minutes: 0,
        authors: vec![actor.into()],
        kind,
        name: name.into(),
        note: note.into(),
        changes: Vec::new(),
    }
}
fn snapshot(
    store: &Store,
    root: &Path,
    file: &Path,
    editor: &Editor,
    meta: Metadata,
) -> io::Result<Revision> {
    let checked = checked_project_path(
        root,
        folio_project::paths::relative_to_root(root, file)
            .map_err(io::Error::other)?
            .as_str(),
    )
    .map_err(io::Error::other)?;
    let file = checked.as_path();
    let digest = sha256_file(file)?;
    let (manifest, names) = format::read_manifest(file).map_err(io::Error::other)?;
    if manifest.id != meta.document {
        return Err(missing());
    }
    let mut parts = BTreeMap::new();
    for name in names.into_iter().filter(|n| !n.ends_with('/')) {
        if !editor.parts().contains_key(&name) {
            let data = format::read_part(file, &name)
                .map_err(io::Error::other)?
                .ok_or_else(missing)?;
            parts.insert(name, Part::Bytes(data.into()));
        }
    }
    for (name, xml) in editor.parts() {
        parts.insert(name.clone(), Part::Bytes(xml.as_bytes().into()));
    }
    let (assets, fonts) = store.capture_references(root, &manifest)?;
    if sha256_file(file)? != digest {
        return Err(io::Error::other(
            "문서가 변경되었습니다. 다시 시도하십시오.",
        ));
    }
    let parents = store
        .referenced_versions(&meta.document)?
        .pop()
        .map(|(_, id)| id)
        .into_iter()
        .collect();
    store.prepare_collaboration(&Snapshot {
        parts,
        assets,
        fonts,
        parents,
        meta,
    })
}
pub(super) fn submit(
    record: &mut Record,
    store: &Store,
    root: &Path,
    file: &Path,
    editor: &Editor,
    doc: &str,
    sub: &Submission,
    key: &str,
    number: u64,
    new: bool,
) -> io::Result<Value> {
    let mut response = json!({"version":key,"number":number});
    if new {
        let meta = metadata(doc, VersionKind::Submit, key, &sub.device, &sub.memo);
        let revision = snapshot(store, root, file, editor, meta)?;
        record.milestones.waiting.insert(key.into(), revision);
    }
    if let Some(revision) = record.milestones.waiting.get(key) {
        response["challenge"] = json!(revision);
    }
    Ok(response)
}
pub(super) fn finish(
    record: &mut Record,
    id: &str,
    public: &[u8; 32],
    req: &Value,
) -> io::Result<Value> {
    let key = super::field(req, "version")?;
    let submitted = record
        .state
        .submissions
        .entries
        .get(&serde_json::from_value(req["version"].clone())?)
        .ok_or_else(missing)?;
    if submitted.device != id {
        return Err(missing());
    }
    let reply = json!({"version":key,"number":submitted.number});
    if record.milestones.sealed.contains_key(key) {
        return Ok(reply);
    }
    let revision = record.milestones.waiting.remove(key).ok_or_else(missing)?;
    let signature = Signature {
        public_key: public.to_vec(),
        bytes: serde_json::from_value(req["signature"].clone())?,
    };
    let hash = record.milestones.stage(Version {
        revision,
        signature: Some(signature),
    })?;
    record.milestones.sealed.insert(key.into(), hash);
    Ok(reply)
}
pub(super) fn event(
    record: &mut Record,
    store: &Store,
    root: &Path,
    file: &Path,
    editor: &Editor,
    doc: &str,
    kind: VersionKind,
    name: &str,
    close_release: Option<&super::CloseRelease>,
) -> io::Result<()> {
    let meta = metadata(doc, kind, name, &record.state.space.host, "");
    let revision = snapshot(store, root, file, editor, meta)?;
    let closing = revision.meta.kind == VersionKind::Close;
    if closing {
        let mut release = revision.clone();
        release.meta.release = Some(close_release.ok_or_else(missing)?(store, &revision)?);
        let parent = record.milestones.stage(Version { revision, signature: None })?;
        release.parents = vec![parent];
        release.sequence = release.sequence.checked_add(1).ok_or_else(missing)?;
        release.meta.kind = VersionKind::Release;
        record.milestones.stage(Version { revision: release, signature: None })?;
    } else {
        record.milestones.stage(Version { revision, signature: None })?;
    }
    Ok(())
}
pub(super) fn lock(
    record: &mut Record,
    store: &Store,
    keys: &DeviceKeys,
    root: &Path,
    source: Option<(&Path, &Editor)>,
    doc: &str,
    kind: VersionKind,
    name: &str,
    submission: Option<&str>,
) -> io::Result<()> {
    let meta = metadata(doc, kind, name, &record.state.space.host, "");
    let mut revision = if let Some(key) = submission {
        if record.milestones.waiting.contains_key(key) {
            return Err(io::Error::other(
                "참여자 기기의 제출 서명을 기다리고 있습니다.",
            ));
        }
        if let Some(hash) = record.milestones.sealed.get(key) {
            let submitted = store.version(hash)?.revision;
            let mut parents = vec![hash.clone()];
            let mut seq = submitted.sequence;
            if let Some((n, head)) = store.referenced_versions(doc)?.pop()
                && head != *hash
            {
                parents.push(head);
                seq = seq.max(n);
            }
            Revision {
                format: 1,
                tree: submitted.tree,
                parents,
                sequence: seq.checked_add(1).ok_or_else(missing)?,
                meta,
            }
        } else {
            let (file, editor) = source.ok_or_else(missing)?;
            snapshot(store, root, file, editor, meta)?
        }
    } else {
        let (file, editor) = source.ok_or_else(missing)?;
        snapshot(store, root, file, editor, meta)?
    };
    if let Some(prev) = record
        .milestones
        .pending
        .last()
        .filter(|v| v.revision.meta.document == doc)
    {
        let parent = Store::signed_version_id(prev)?;
        if !revision.parents.contains(&parent) {
            revision.parents.push(parent);
        }
        revision.sequence = revision
            .sequence
            .max(prev.revision.sequence.checked_add(1).ok_or_else(missing)?);
    }
    let bytes = keys
        .sign(&signing_bytes(VERSION_DOMAIN, &revision)?)
        .to_vec();
    record.milestones.stage(Version {
        revision,
        signature: Some(Signature {
            public_key: keys.pin().signing().to_vec(),
            bytes,
        }),
    })?;
    Ok(())
}
