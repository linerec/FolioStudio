//! 8.9 new picture version. A participant who edited a placed picture outside Folio sends
//! the file as a new version. The bytes always travel under a new reference id from this
//! device's range (the host never rewrites what an existing id points to), and only after
//! the host has accepted the upload do the participant's own
//! frames switch to the new id. That switch is an ordinary local edit: the change queue
//! sends it after the upload, and the host checks it like any other object change.
use super::{Running, field, missing, projection};
use crate::{
    model::working_copy::reference_ids,
    net::{host::space_name, working_copy},
    store::blobs::{Digest, publish_verified},
};
use folio_edit::{Editor, ExternalChange, object_index::ObjectIndex, xml::Index};
use folio_project::{
    format::{self, RefKind, Reference},
    hash::sha256_file,
    paths::checked_project_path,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};
use tokio::sync::oneshot;

const NO_PLACEMENT: &str = "이 그림을 사용하는 할당된 프레임이 없습니다.";
/// The undo label of the participant's frame switch.
const LABEL: &str = "새 그림 버전 보내기";

/// The participant's frames that switch from `from` to the new reference.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Relink {
    from: String,
    reference: Reference,
    frames: BTreeSet<String>,
    #[serde(skip)]
    pub(super) deferred: bool,
}

/// Kept with the upload until the host's decision has also reached the working copy.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct PendingVersion {
    pub document: String,
    pub original_hash: Digest,
    pub observed: Digest,
    pub relink: Relink,
}

impl Relink {
    pub(super) fn original(&self) -> &str { &self.from }
    pub fn reference(&self) -> &Reference {
        &self.reference
    }
    /// One local undo step over the live editor. Only `Link/@LinkResourceURI` values that
    /// still name the old reference inside the listed frames change.
    pub(super) fn apply(&self, root: &Path, editor: &mut Editor) -> io::Result<()> {
        let path = self.reference.path.as_ref().ok_or_else(missing)?.to_native(root);
        if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && Some(m.len()) == self.reference.bytes) {
            return Err(missing());
        }
        let old = format!("folio:ref/{}", self.from);
        let new = format!("folio:ref/{}", self.reference.id);
        let index = ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut edits = Vec::new();
        for row in index.entries().filter(|r| self.frames.contains(&r.id)) {
            let xml = editor.part(&row.part).and_then(|p| p.get(row.bytes.clone())).ok_or_else(missing)?;
            let ix = Index::scan(xml).map_err(|e| io::Error::other(e.to_string()))?;
            for i in 0..ix.nodes.len() {
                if ix.local(xml, i) != "Link" {
                    continue;
                }
                for a in ix.attrs(xml, i) {
                    if &xml[a.name.0..a.name.1] == "LinkResourceURI" && xml[a.value.0..a.value.1] == old {
                        edits.push((row.part.clone(), row.bytes.start + a.value.0));
                    }
                }
            }
        }
        if edits.is_empty() {
            // A saved queue decision can be replayed after the editor already saved it.
            // Frames removed or independently relinked while offline need no change either.
            if self.deferred { return Ok(()); }
            return Err(io::Error::other(NO_PLACEMENT));
        }
        // Later positions first, so earlier offsets in the same part stay valid.
        edits.sort_by(|a, b| b.cmp(a));
        let changes = edits
            .into_iter()
            .map(|(part, at)| ExternalChange::Text { part, at, removed: old.clone(), inserted: new.clone() })
            .collect();
        editor
            .apply_restore(LABEL, changes, false)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(())
    }
}

/// A file name for the host: the shown name of the old version when there is one, with the
/// extension of the new content.
fn upload_name(old: &Reference, path: &Path) -> io::Result<String> {
    use std::io::Read;
    let mut head = [0u8; 16];
    let n = std::fs::File::open(path)?.read(&mut head)?;
    let shown = old.original_name.as_deref().unwrap_or("image");
    let stem = shown.rsplit_once('.').map_or(shown, |(s, _)| s);
    let stem: String = if stem.is_empty() { "image".into() } else { stem.chars().take(200).collect() };
    let ext = folio_project::import::sniff_ext(&head[..n]);
    let ext = if ext == ".raw" { shown.rsplit_once('.').map_or(String::new(), |(_, e)| format!(".{e}")) } else { ext.to_owned() };
    Ok(format!("{stem}{ext}"))
}

/// The next reference id of this device that neither the working copy nor an earlier
/// upload of this device has used.
fn next_reference(state: &Value, used: impl IntoIterator<Item = String>) -> io::Result<String> {
    let start = state["ids"]["start"].as_u64().ok_or_else(missing)?;
    let end = state["ids"]["end"].as_u64().ok_or_else(missing)?;
    let last = used
        .into_iter()
        .filter_map(|id| u64::from_str_radix(id.strip_prefix('r')?, 16).ok())
        .filter(|n| (start..=end).contains(n))
        .max();
    let n = match last {
        Some(n) => n.checked_add(1).filter(|n| *n <= end).ok_or_else(|| io::Error::other("idRangeExhausted"))?,
        None => start,
    };
    Ok(format!("r{n:x}"))
}

impl Running {
    /// `collab.assets.sendVersion`: document, reference (the host version's id) and
    /// observedHash (the edited file the participant reviewed).
    pub(super) fn send_version(&self, source: &Path, req: &Value, state: &Value) -> io::Result<Value> {
        let document = field(req, "document")?;
        let reference = field(req, "reference")?;
        let observed: Digest = serde_json::from_value(req["observedHash"].clone())?;
        let space = space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        if !working_copy::installed(&self.root, source, &space, &person) {
            return Err(io::Error::other("새 버전을 보낼 작업 사본을 여십시오."));
        }
        let file = source.join("document.folio");
        let (manifest, names) = format::read_manifest(&file).map_err(io::Error::other)?;
        if manifest.id != document {
            return Err(missing());
        }
        let old = manifest
            .references
            .iter()
            .find(|r| r.id == reference && r.kind == RefKind::Link)
            .ok_or_else(missing)?;
        let host_hash = Digest::try_from(old.sha256.clone().ok_or_else(missing)?).map_err(io::Error::other)?;
        let path = checked_project_path(source, old.path.as_ref().ok_or_else(missing)?.as_str())
            .map_err(io::Error::other)?;
        let (hash, bytes) = sha256_file(&path)?;
        if hash != observed.as_str() {
            return Err(io::Error::other("확인한 뒤 파일이 변경되었습니다. 다시 검사하십시오."));
        }
        if observed == host_hash {
            return Err(io::Error::other("그림이 호스트 버전과 같습니다."));
        }
        // Frames of this participant's active assignments that place the old version. The
        // live editor checks again before switching them.
        let owners = &state["ownership"][document];
        let mut frames = BTreeMap::new();
        for g in manifest.graphics.iter().filter(|g| g.link.as_deref() == Some(reference)) {
            let Some(frame) = g.frame.as_ref() else { continue };
            let Some(assignment) = owners[frame].as_str() else { continue };
            let a = &state["assignments"][assignment];
            if a["document"] != document || !matches!(a["phase"].as_str(), Some("Ready" | "Editing")) {
                continue;
            }
            if a["permission"] == "Text" {
                return Err(io::Error::other("텍스트 편집 할당에서는 그림의 새 버전을 보낼 수 없습니다."));
            }
            frames.insert(frame.clone(), assignment.to_owned());
        }
        let (object, assignment) = frames.iter().next().ok_or_else(|| io::Error::other(NO_PLACEMENT))?;
        let mut used: BTreeSet<String> = manifest.references.iter().map(|r| r.id.clone()).collect();
        for g in &manifest.graphics {
            used.extend([&g.link, &g.preview, &g.embedded].into_iter().flatten().cloned());
        }
        used.extend(self.files.uploaded_references()?);
        for name in names.iter().filter(|n| n.starts_with("Spreads/")) {
            if let Some(bytes) = format::read_part(&file, name).map_err(io::Error::other)? {
                used.extend(reference_ids(&String::from_utf8_lossy(&bytes)));
            }
        }
        let id = next_reference(state, used)?;
        // The new version is stored by content beside the other working copy files.
        let stored = format!("assets/{hash}");
        let target = checked_project_path(source, &stored).map_err(io::Error::other)?;
        publish_verified(&path, &target, &observed, bytes)?;
        let name = upload_name(old, &target)?;
        let mut record: Reference = serde_json::from_value(json!({"id":id,"kind":"link","path":stored,
            "sha256":hash,"bytes":bytes,"status":"found"}))?;
        record.original_name = Some(name.clone());
        let relink = Relink { from: reference.to_owned(), reference: record,
            frames: frames.keys().cloned().collect(), deferred: false };
        let queue = self
            .replica_queue
            .clone()
            .ok_or_else(|| io::Error::other("새 버전을 보낼 작업 사본을 여십시오."))?;
        let upload = json!({"document":document,"assignment":assignment,"object":object,
            "reference":id,"path":stored,"expectedHash":hash,"replaces":reference});
        let sent = self.upload_asset(source, None, &upload, state["connected"] == true, Some(&name), None,
            Some(PendingVersion { document:document.to_owned(), original_hash:host_hash.clone(),
                observed:observed.clone(), relink:relink.clone() }))?;
        let queued = sent["queued"] == true;
        if !queued {
            let _ = self.runtime.block_on(self.files.revert(document, reference, &host_hash, &observed));
            let (answer, rx) = oneshot::channel();
            queue(projection::Job::relink(source.to_owned(), document.to_owned(), relink, self.outgoing.clone(), answer))?;
            self.runtime.block_on(rx).map_err(|_| missing())??;
        }
        Ok(json!({"reference":id,"hash":hash,"bytes":bytes,"frames":frames.keys().collect::<Vec<_>>(),"queued":queued}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_come_after_every_used_id_of_this_device() {
        let start = 3u64 << 40;
        let state = json!({"ids":{"start":start,"end":start + 9}});
        assert_eq!(next_reference(&state, ["r1".to_owned(), "r5".into()]).unwrap(), format!("r{start:x}"));
        let used = [format!("r{:x}", start + 4), "r7".into(), format!("r{:x}", (4u64 << 40) + 1)];
        assert_eq!(next_reference(&state, used).unwrap(), format!("r{:x}", start + 5));
        assert!(next_reference(&state, [format!("r{:x}", start + 9)]).is_err());
    }
}
