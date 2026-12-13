use crate::{
    edit,
    requests::{Context, Request},
    send,
};
use folio_project::assets::{self, AssetLease, merge::Receipt};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

static HISTORY: Mutex<BTreeMap<PathBuf, Vec<Receipt>>> = Mutex::new(BTreeMap::new());
static LEASES: Mutex<BTreeMap<String, AssetLease>> = Mutex::new(BTreeMap::new());
pub(super) fn can_undo(root: &Path) -> bool {
    root.canonicalize().ok().is_some_and(|p| {
        HISTORY
            .lock()
            .unwrap()
            .get(&p)
            .is_some_and(|v| !v.is_empty())
    })
}
fn run(context: &Context<'_>, req: &Value, mcp: bool) -> Result<Value, String> {
    if req["cmd"] == "projectAssetTrashCheck" {
        if mcp {
            return Err("requires native confirmation".into());
        }
        if let Some(key) = req["release"].as_str() {
            LEASES.lock().unwrap().remove(key).ok_or("unknown lease")?;
            return Ok(json!({}));
        }
    }
    let root = Path::new(req["path"].as_str().ok_or("project required")?)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if req["cmd"] == "projectAssetTrashCheck" {
        let session = context.session.lock().unwrap().clone();
        let mut owned = None;
        if let Some(s) = session.as_ref()
            && let Some(f) = s.folio.as_ref()
            && f.opened.project.root.canonicalize().ok().as_ref() == Some(&root)
        {
            if edit::state(s)["dirty"] == true {
                return Err("save changes before managing assets".into());
            }
            if f.lock.lock().unwrap().is_some() {
                owned = s.source_path.canonicalize().ok();
            }
        }
        let lease = assets::trash_lease_before(
            &root,
            req["file"].as_str().ok_or("file required")?,
            owned.as_deref(),
            |row,path| crate::version_history::archive_managed(&root, row, path),
        )?;
        let key = folio_project::util::uuid_v4();
        LEASES.lock().unwrap().insert(key.clone(), lease);
        return Ok(json!({"lease":key}));
    }
    let mut history = HISTORY.lock().unwrap();
    let entries = history.entry(root.clone()).or_default();
    // Keep the current session and its document lock until the refreshed session is ready.
    let mut slot = context.session.lock().unwrap();
    let active = slot.clone();
    let owned = active.as_ref().and_then(|s| {
        let f = s.folio.as_ref()?;
        let state = edit::state(s);
        if f.opened.project.root.canonicalize().ok().as_ref() != Some(&root)
            || state["dirty"] == true
            || !state["undo"].is_null()
            || !state["redo"].is_null()
        {
            return None;
        }
        let holder = folio_project::lock::holder(&root, &f.opened.manifest.id)?;
        let guard = f.lock.lock().unwrap();
        (guard.as_ref()?.info.session == holder.session).then(|| f.opened.rel.to_string())
    });
    let refresh = || -> Result<(), String> {
        let old = active.as_ref().ok_or("no session")?;
        let path = old.source_path.to_str().ok_or("invalid path")?;
        let mut new =
            crate::load_session(path, true, context.font_pool, context.profiles, &|_, _| {})?;
        let f = new.folio.as_ref().ok_or("not a Folio document")?;
        let old_f = old.folio.as_ref().ok_or("no Folio session")?;
        *f.lock.lock().unwrap() = old_f.lock.lock().unwrap().take();
        *f.holder.lock().unwrap() = None;
        new.summary["folio"] = f.summary();
        new.summary["editable"] = true.into();
        let summary = new.summary.clone();
        *slot = Some(std::sync::Arc::new(new));
        send(
            context.out,
            json!({"event":"project-assets-reloaded", "path":path, "detail":{"document":summary}}),
            &[],
        );
        Ok(())
    };
    let changed;
    if req["undo"] == true {
        let receipt = entries.last().ok_or("no merge to undo")?;
        receipt.undo(owned.as_deref(), refresh)?;
        changed = receipt.changed();
        entries.pop();
    } else {
        let receipt = assets::merge::consolidate_before(
            &root,
            req["keep"].as_str().ok_or("asset required")?,
            owned.as_deref(),
            |row,path| crate::version_history::archive_managed(&root, row, path),
            refresh,
        )?;
        changed = receipt.changed();
        entries.push(receipt);
    }
    Ok(json!({"changed":changed,"canUndo":!entries.is_empty()}))
}
pub(super) fn handle(context: &Context<'_>, request: Request) {
    let mut h = match run(context, &request.req, request.mcp) {
        Ok(mut h) => {
            h["ok"] = true.into();
            h
        }
        Err(e) => json!({"ok":false,"error":e}),
    };
    h["id"] = request.id;
    send(context.out, h, &[]);
}
