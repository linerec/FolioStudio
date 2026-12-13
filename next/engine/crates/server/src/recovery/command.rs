use super::*;
use crate::requests::{Context, Request};

fn field<'a>(req: &'a Value, key: &str) -> io::Result<&'a str> {
    req[key]
        .as_str()
        .ok_or_else(|| io::Error::other(format!("{key} 값이 필요합니다")))
}
fn metadata(dir: &Path, generation: u64) -> io::Result<Meta> {
    Ok(serde_json::from_slice(&fs::read(
        dir.join(generation.to_string()).join("meta.json"),
    )?)?)
}
fn folders(dir: &Path) -> io::Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    fs::read_dir(dir)?
        .filter_map(|entry| match entry {
            Ok(e) => match e.file_type() {
                Ok(t) if t.is_dir() => Some(Ok(e.path())),
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            },
            Err(e) => Some(Err(e)),
        })
        .collect()
}
fn available(meta: &Meta, current: Option<&FolioSession>) -> bool {
    let owner = lock::holder(&meta.root, &meta.document);
    owner.is_none_or(|owner| {
        lock::is_stale(&owner)
            || current.is_some_and(|f| {
                f.opened.project.root == meta.root
                    && f.lock
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|g| g.info.session == owner.session)
            })
    })
}
fn list(root: &Path, project: Option<&str>, current: Option<&Session>) -> io::Result<Value> {
    let mut docs = Vec::new();
    for p in folders(&root.join("recovery"))? {
        if project.is_some_and(|id| p.file_name().and_then(|x| x.to_str()) != Some(id)) {
            continue;
        }
        for d in folders(&p)? {
            let Some(n) = generations(&d)?.first().copied() else {
                continue;
            };
            let Ok(meta) = metadata(&d, n) else { continue };
            if directory(root, &meta.project, &meta.document)? != d
                || !available(&meta, current.and_then(|s| s.folio.as_deref()))
            {
                continue;
            }
            if current.is_some_and(|s| {
                s.folio.as_ref().is_some_and(|f| {
                    f.opened.manifest.id == meta.document && f.opened.project.id() == meta.project
                }) && dirty(s).is_some()
            }) {
                continue;
            }
            let changed = meta.original().map_or(true, |path| meta.changed(&path));
            docs.push(json!({"project": meta.project, "document": meta.document, "path": meta.path, "root": meta.root,
                "time": meta.time, "generation": n, "revision": meta.revision, "changed": changed}));
        }
    }
    Ok(json!({"documents": docs}))
}

fn execute(ctx: &Context<'_>, req: &Value) -> Result<Value, String> {
    let root = user_dir().map_err(|e| e.to_string())?;
    let io = |e: io::Error| e.to_string();
    let current = ctx.session.lock().unwrap().clone();
    let old = current.as_ref().and_then(|s| s.folio.as_deref());
    let cmd = req["cmd"].as_str().unwrap_or("");
    if cmd == "recovery.interval" {
        return Ok(json!({"seconds": seconds(&root)}));
    }
    if cmd == "recovery.setInterval" {
        let n = req["seconds"]
            .as_u64()
            .ok_or("0 이상의 정수를 입력하세요")?;
        let _lock = store_lock(&root).map_err(io)?;
        atomic::write_bytes(
            &root.join("recovery-interval.json"),
            n.to_string().as_bytes(),
        )
        .map_err(io)?;
        return Ok(json!({"seconds": n}));
    }
    if cmd == "recovery.list" {
        return list(&root, req["project"].as_str(), current.as_deref()).map_err(io);
    }
    let p = field(req, "project").map_err(io)?;
    let d = field(req, "document").map_err(io)?;
    let dir = directory(&root, p, d).map_err(io)?;
    let same = old.filter(|f| f.opened.project.id() == p && f.opened.manifest.id == d);
    if cmd == "recovery.discard" && req["current"] == true {
        let f = same.ok_or("열린 문서가 바뀌었습니다")?;
        discard_current(current.as_deref().ok_or("열린 문서가 없습니다")?, f)?;
        return Ok(json!({}));
    }
    // Keep the exact generation the dialog showed. Another window may have resolved it.
    let _lock = store_lock(&root).map_err(io)?;
    let n = req["generation"]
        .as_u64()
        .ok_or("복구 판 번호가 필요합니다")?;
    if generations(&dir).map_err(io)?.first() != Some(&n) {
        return Err("복구본이 바뀌었습니다. 목록을 다시 여세요.".into());
    }
    let meta = metadata(&dir, n).map_err(io)?;
    if meta.project != p || meta.document != d || !available(&meta, old) {
        return Err("다른 창에서 사용하는 문서입니다".into());
    }
    if cmd == "recovery.discard" {
        prune(&dir, 0).map_err(io)?;
        return Ok(json!({}));
    }
    if current.as_ref().is_some_and(|s| dirty(s).is_some()) {
        return Err("열린 문서를 먼저 저장하거나 닫으세요".into());
    }
    let path = meta.original().map_err(io)?;
    let work = Working::copy(&root, &dir.join(n.to_string()).join("document.folio")).map_err(io)?;
    let opened = folio_project::open::resolve_from(&path, &work.path).map_err(|e| e.to_string())?;
    if opened.manifest.id != d || opened.project.id() != p {
        return Err("복구본의 문서 ID가 다릅니다".into());
    }
    let f = crate::project::open_resolved(opened, work, meta.open_hash, None, same)?;
    if f.read_only() {
        return Err("읽기 전용 문서입니다".into());
    }
    let s = crate::load_with_folio(
        path.to_str().ok_or("잘못된 문서 경로")?,
        true,
        ctx.font_pool,
        ctx.profiles,
        &|_, _| {},
        Some((f, true)),
    )?;
    let response = json!({"document": s.summary, "dirty": true});
    *ctx.session.lock().unwrap() = Some(Arc::new(s));
    prune(&dir, 0).map_err(io)?;
    Ok(response)
}
pub(crate) fn discard_current(session: &Session, f: &FolioSession) -> Result<(), String> {
    let io = |e: io::Error| e.to_string();
    if !owns(f) { return Err("읽기 전용 문서입니다".into()); }
    let root = user_dir().map_err(io)?;
    let dir = directory(&root, f.opened.project.id(), &f.opened.manifest.id).map_err(io)?;
    let mut state = f.recovery.lock().unwrap();
    state.epoch += 1;
    state.skipped = dirty(session);
    let _lock = store_lock(&root).map_err(io)?;
    prune(&dir, 0).map_err(io)
}

pub(crate) fn request(ctx: &Context<'_>, call: Request) {
    let result = if call.mcp {
        Err("사용자 전용 명령입니다".into())
    } else {
        execute(ctx, &call.req)
    };
    let mut reply = match result {
        Ok(mut value) => {
            value["ok"] = json!(true);
            value
        }
        Err(e) => json!({"ok": false, "error": e}),
    };
    reply["id"] = call.id;
    crate::send(ctx.out, reply, &[]);
}
