use crate::{
    requests::{Context, Request},
    send,
};
use folio_project::{assets, manifest, named_locations};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

fn run(req: &Value) -> Result<Value, String> {
    let root = Path::new(req["path"].as_str().ok_or("project required")?);
    let project = manifest::load(root).map_err(|e| e.to_string())?;
    let settings =
        if req.get("folder").is_some() || req.get("remove").is_some() || req.get("backgroundVerify").is_some() {
            let folder = req
                .get("folder")
                .map(|v| v.as_str().ok_or("folder must be a string"))
                .transpose()?
                .map(Path::new);
            let background = req
                .get("backgroundVerify")
                .map(|v| v.as_bool().ok_or("expected boolean"))
                .transpose()?;
            let name = if folder.is_some() || req.get("remove").is_some() {
                if folder.is_none() && req["remove"] != true {
                    return Err("expected remove=true".into());
                }
                Some(req["name"].as_str().ok_or("location name required")?)
            } else {
                None
            };
            named_locations::update(&project, name, folder, background)?
        } else {
            named_locations::load(&project).map_err(|e| e.to_string())?
        };
    if let Some(file) = req["file"].as_str() {
        let file = Path::new(file);
        let inside = file
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_some_and(|(f, p)| f.starts_with(p));
        let candidates: Vec<_> = settings
            .folders
            .keys()
            .filter(|_| !inside)
            .filter_map(|name| {
                settings
                    .candidate(name, file)
                    .map(|reference| json!({"name":name,"reference":reference}))
            })
            .collect();
        return Ok(json!({"candidates":candidates}));
    }
    let mut required: BTreeSet<String> = project.file.locations.iter().map(|loc| loc.name.clone()).collect();
    for asset in assets::inspect(root, false, false, None)?.assets {
        if asset.uses.iter().any(|u| u.named)
            && let Some((name, _)) = asset.path.as_deref().and_then(named_locations::split)
        {
            required.insert(name.to_owned());
        }
    }
    required.retain(|name| !settings.has_folder(name));
    Ok(json!({"settings":settings,"missing":required}))
}

pub(super) fn preflight(report: &mut Value, session: &crate::Session) {
    let Some(edit) = &session.edit else { return };
    let editor = crate::edit::lock_for_read(edit);
    let Some(graphics) = &editor.graphics else { return };
    let used: BTreeSet<_> = graphics.synced.iter().filter_map(|g| g.link.as_ref()).collect();
    let refs = graphics.references.iter().filter(|r| used.contains(&r.id));
    let mut added = 0;
    for path in refs.filter_map(named_locations::portable) {
        if let Some(rows) = report["findings"].as_array_mut() {
            rows.push(json!({"rule":"namedLocation","severity":"warning","page":null,"pageName":null,"item":null,"bounds":null,
                "message":format!("프로젝트 밖의 이름 붙인 위치를 참조합니다. {path}"),
                "messageId":"preflight.namedLocation","messageArgs":{"path":path}}));
            added += 1;
        }
    }
    if added > 0 {
        report["summary"]["warnings"] = json!(report["summary"]["warnings"].as_u64().unwrap_or(0) + added);
        report["summary"]["byRule"]["namedLocation"] = json!(added);
    }
}

pub(super) fn handle(context: &Context<'_>, request: Request) {
    let result = if request.mcp {
        Err("external-data".into())
    } else {
        run(&request.req)
    };
    if result.is_ok()
        && ["backgroundVerify", "folder", "remove"]
            .iter()
            .any(|k| request.req.get(k).is_some())
    {
        if let Some(root) = request.req["path"].as_str() {
            crate::asset_verification::restart_active(Path::new(root), context.out);
        }
    }
    let mut header = match result {
        Ok(mut value) => {
            value["ok"] = true.into();
            value
        }
        Err(error) => json!({"ok":false,"error":error}),
    };
    header["id"] = request.id;
    send(context.out, header, &[]);
}
