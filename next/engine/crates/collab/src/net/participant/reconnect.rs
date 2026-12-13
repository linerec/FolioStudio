//! Compare a deliberately selected older working copy with its own acknowledged
//! objects. The newly enrolled device submits through the ordinary host ACL.
use super::{Running, child, field, missing};
use crate::store::participant::ParticipantStore;
use folio_edit::{Editor, object_index::ObjectIndex};
use folio_project::{format, hash::sha256_bytes, manifest};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, fs, io, path::Path};

impl Running {
    pub(super) fn reconnect(&self, fresh: &Path, document: &str, previous: &Path) -> io::Result<Value> {
        let old = manifest::load(previous).map_err(io::Error::other)?;
        let origin = old.file.extra.get("collab").ok_or_else(missing)?;
        let space = crate::net::host::space_name(&self.route.invite.space);
        if origin["role"] != "participant" || origin["document"] != document || origin["space"] == space {
            return Err(io::Error::other("같은 문서의 이전 협업 공간에서 받은 작업 사본을 선택하십시오."));
        }
        let file = child(previous, "document.folio", false)?;
        let (manifest, names) = format::read_manifest(&file).map_err(io::Error::other)?;
        if manifest.id != document || manifest.project != old.id() { return Err(missing()); }
        let store = ParticipantStore::open(previous)?;
        let baseline = store.load().or_else(|e| if e.kind() == io::ErrorKind::NotFound { store.checkpoint() } else { Err(e) })?;
        let mut parts = BTreeMap::new();
        for name in names.iter().filter(|n| n.ends_with(".xml") && (n.starts_with("Stories/") || n.starts_with("Spreads/"))) {
            let bytes = format::read_part(&file, name).map_err(io::Error::other)?.ok_or_else(missing)?;
            if parts.insert(name.clone(), String::from_utf8(bytes).map_err(io::Error::other)?).is_some() { return Err(missing()); }
        }
        let editor = Editor::new(parts);
        let index = ObjectIndex::new(&editor, sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let mut objects = BTreeSet::new();
        for row in index.entries() {
            if !objects.insert(&row.id) { return Err(missing()); }
        }
        let heads = self.command_at(fresh, None, "collab.changes.fetch", &json!({"cmd":"collab.changes.fetch","document":document}))?;
        let folder = child(&child(fresh, ".folio", true)?, "reconnect", true)?;
        let mut held = baseline.replica.base.keys().filter(|id| !objects.contains(id)).count();
        let (mut applied, mut conflicts, mut queued) = (0, 0, 0);
        for row in index.entries() {
            let Some(base) = baseline.replica.base.get(&row.id) else { held += 1; continue };
            if base.as_str() == row.sha256 { continue; }
            let identity = sha256_bytes(&serde_json::to_vec(&(space.as_str(), old.id(), document, &row.id, base, &row.sha256))?);
            let path = child(&folder, &identity, false)?;
            let xml = editor.part(&row.part).and_then(|s| s.get(row.bytes.clone())).ok_or_else(missing)?;
            let body: Value = match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let Some(current) = heads["versions"][&row.id].as_str() else { held += 1; continue };
                    if current == row.sha256 { continue; }
                    let Some(assignment) = heads["assignments"][&row.id].as_str() else { held += 1; continue };
                    let body = json!({"cmd":"collab.changes.send","request":&identity[..32],
                        "reviewOverlap":current != base.as_str(),"change":{"document":document,"object":row.id,"assignment":assignment,"base":current,"xml":xml}});
                    folio_project::atomic::write_bytes(&path, &serde_json::to_vec(&body)?)?;
                    body
                }
                Err(e) => return Err(e),
            };
            if field(&body,"request")? != &identity[..32] || body["cmd"] != "collab.changes.send"
                || body["change"]["document"] != document || body["change"]["object"] != row.id
                || body["change"]["xml"] != xml || body.get("layout").is_some() { return Err(missing()); }
            let response = self.command_at(fresh, None, "collab.changes.send", &body)?;
            if response["queued"] == true { queued += 1; }
            else if response["receipt"].get("Pending").is_some() { conflicts += 1; }
            else if response["receipt"].get("Accepted").is_some() || response["receipt"].get("Already").is_some() { applied += 1; }
            else { held += 1; }
        }
        Ok(json!({"applied":applied,"conflicts":conflicts,"queued":queued,"held":held}))
    }
}
