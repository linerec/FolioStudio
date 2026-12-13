//! Retain the scope of withdrawn assignments so a disconnected editor can recover local work.
use super::{field, missing};
use crate::{
    net::working_copy,
    store::{journal::child, participant::ParticipantStore},
};
use folio_edit::{Editor, object_index::ObjectIndex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
pub struct Scope {
    pub pages: BTreeSet<String>,
    pub objects: BTreeSet<String>,
}
type Scopes = BTreeMap<String, Scope>;

fn assigned(view: &Value) -> Scopes {
    let mut scopes = Scopes::new();
    for assignment in view["assignments"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, a)| a)
    {
        if matches!(assignment["phase"].as_str(), Some("Revoked" | "Complete")) {
            continue;
        }
        if let Some(doc) = assignment["document"].as_str() {
            scopes.entry(doc.into()).or_default().pages.extend(
                assignment["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    for (doc, scope) in &mut scopes {
        scope.objects.extend(
            view["ownership"][doc]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, _)| id.clone()),
        );
    }
    scopes
}

pub(super) fn retain(previous: &Value, next: &mut Value) -> io::Result<()> {
    let mut lost: Scopes =
        serde_json::from_value(previous.get("withdrawn").cloned().unwrap_or(json!({})))?;
    for (doc, old) in assigned(previous) {
        let stored = lost.entry(doc).or_default();
        stored.pages.extend(old.pages);
        stored.objects.extend(old.objects);
    }
    for (doc, active) in assigned(next) {
        if let Some(stored) = lost.get_mut(&doc) {
            stored.pages.retain(|p| !active.pages.contains(p));
            stored.objects.retain(|p| !active.objects.contains(p));
        }
    }
    lost.retain(|_, s| !s.pages.is_empty());
    next["withdrawn"] = json!(lost);
    Ok(())
}

pub(super) fn removed(previous: &Value) -> io::Result<Value> {
    let mut next = json!({"revision":previous["revision"],"checkpoint":previous["checkpoint"],
        "region":previous["region"],"accessRemoved":true,"connected":false,"assignments":{},"ownership":{}});
    retain(previous, &mut next)?;
    Ok(next)
}

pub fn snapshot_path(root: &Path, settings: &Path, info: &Value) -> io::Result<PathBuf> {
    let space = field(info, "space")?;
    let person = field(info, "person")?;
    let enrollment = working_copy::enrollment(root, space, person).ok_or_else(missing)?;
    let parent = folio_project::manifest::load(&enrollment).map_err(io::Error::other)?;
    let digest = folio_project::hash::sha256_bytes(parent.id().as_bytes());
    let dir = child(settings, "collab-participants", true)?;
    let location = child(&dir, &format!("{}-{space}-{person}", &digest[..32]), true)?;
    child(&location, "last-sync.json", false)
}

pub fn read(path: &Path) -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn partial_stories(view: &Value, doc: &str) -> BTreeSet<String> {
    let mut stories = BTreeSet::new();
    if let Some(assignments) = view["keptThreads"].as_object() {
        for (id, rows) in assignments {
            if view["assignments"][id]["document"] == doc {
                stories.extend(rows.as_array().into_iter().flatten()
                    .filter_map(|r| r["story"].as_str()).map(str::to_owned));
            }
        }
    }
    stories
}

pub fn writable(view: &Value, doc: &str) -> bool {
    view["closed"] != true
        && view["accessRemoved"] != true
        && view["hostChanged"].is_null()
        && view["assignments"].as_object().is_some_and(|rows| {
            rows.values().any(|a| {
                a["document"] == doc
                    && matches!(a["phase"].as_str(), Some("Ready" | "Editing" | "Submitted"))
            })
        })
}

/// Only return changed objects formerly owned by this participant. Reference pages and shared resources are excluded.
pub fn local_edits(
    root: &Path,
    settings: &Path,
    doc: &str,
    editor: &Editor,
    catalog: &crate::model::catalog::Catalog,
) -> io::Result<Value> {
    let project = folio_project::manifest::load(root).map_err(io::Error::other)?;
    let info = &project.file.extra.get("collab").ok_or_else(missing)?;
    if info["document"] != doc {
        return Err(missing());
    }
    let view = read(&snapshot_path(root, settings, info)?)?;
    let scope: Scope = serde_json::from_value(view["withdrawn"][doc].clone())?;
    let replica = ParticipantStore::open(root)?.load()?;
    let index = ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut result = Vec::new();
    let mut absent = scope.objects.clone();
    for row in index.entries() {
        absent.remove(&row.id);
        let base = replica.replica.base.get(&row.id);
        let action = match base {
            Some(h) if scope.objects.contains(&row.id) && h.as_str() != row.sha256 => "modified",
            None if !scope.objects.contains(&row.id) && catalog.visible(&row.id, &scope.pages) => {
                "created"
            }
            _ => continue,
        };
        let xml = editor
            .part(&row.part)
            .and_then(|p| p.get(row.bytes.clone()))
            .ok_or_else(missing)?;
        result.push(json!({"object":row.id,"action":action,"base":base,"xml":xml}));
    }
    for id in absent {
        if let Some(base) = replica.replica.base.get(&id) {
            result.push(json!({"object":id,"action":"deleted","base":base}));
        }
    }
    Ok(json!({"changes":result}))
}
