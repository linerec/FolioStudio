use super::*;
use crate::{Session, requests::Context};

const READS: &[&str] = &[
    "history.list",
    "history.get",
    "history.objectHistory",
    "history.pageHistory",
    "history.compare",
    "history.activity",
    "history.verify",
    "history.cleanup",
];
const WRITES: &[&str] = &[
    "history.name",
    "history.saveAsCopy",
    "history.recoverAssets",
    "history.exportActivity",
];

fn field<'a>(req: &'a Value, key: &str) -> io::Result<&'a str> {
    req[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| io::Error::other(format!("필수 항목을 입력해 주세요 ({key}).")))
}

pub(super) fn version(store: &Store, doc: &str, req: &Value, key: &str) -> io::Result<Hash> {
    let hash = Hash::try_from(field(req, key)?.to_string()).map_err(io::Error::other)?;
    if !store
        .referenced_versions(doc)?
        .iter()
        .any(|(_, h)| h == &hash)
    {
        return Err(io::Error::other("이 문서에서 버전을 찾을 수 없습니다."));
    }
    Ok(hash)
}

pub(super) fn read_version(
    f: &FolioSession, store: &Store, req: &Value, key: &str,
) -> io::Result<Hash> {
    let doc = &f.opened.manifest.id;
    let id = Hash::try_from(field(req, key)?.to_owned()).map_err(io::Error::other)?;
    if store.referenced_versions(doc)?.iter().any(|(_, h)| h == &id) {
        return Ok(id);
    }
    if f.opened.project.file.extra.get("collab").is_some_and(|v| v["role"] == "participant") {
        return folio_collab::net::participant::archive::resolve(
            &f.opened.project.root, &crate::recovery::user_dir()?, doc, &id, store,
        );
    }
    Err(io::Error::other("이 문서에서 버전을 찾을 수 없습니다."))
}
fn run(s: &Session, req: &Value, mcp: bool) -> io::Result<Value> {
    let f = s
        .folio
        .as_ref()
        .ok_or_else(|| io::Error::other("프로젝트 문서를 열어 주세요."))?;
    let store = store(f)?;
    let doc = &f.opened.manifest.id;
    let cmd = field(req, "cmd")?;
    let participant = f
        .opened
        .project
        .file
        .extra
        .get("collab")
        .and_then(|c| c.get("role"))
        .and_then(Value::as_str)
        == Some("participant");
    if participant
        && matches!(
            cmd,
            "history.cleanup" | "history.verify" | "history.activity" | "history.exportActivity"
        )
    {
        return Err(io::Error::other("호스트에서 사용할 수 있습니다."));
    }
    let reply = match cmd {
        "history.list" => {
            let mut rows = store.index(doc)?.versions;
            let assigned = if let Some(id) = req["assignment"].as_str() {
                let space = folio_collab::net::host::history_space(
                    &f.opened.project.root,
                    &crate::recovery::user_dir()?,
                )?;
                Some(
                    space
                        .and_then(|(_, s)| {
                            s.assignments
                                .get(id)
                                .filter(|a| a.document == *doc)
                                .map(|a| a.pages.clone())
                        })
                        .unwrap_or_default(),
                )
            } else {
                None
            };
            rows.retain(|r| {
                req["from"].as_i64().is_none_or(|t| r.utc_seconds >= t)
                    && req["to"].as_i64().is_none_or(|t| r.utc_seconds <= t)
                    && req["page"]
                        .as_str()
                        .is_none_or(|p| r.pages.iter().any(|s| s == p))
                    && assigned
                        .as_ref()
                        .is_none_or(|pages| r.pages.iter().any(|p| pages.contains(p)))
                    && req["kind"].as_str().is_none_or(|k| {
                        serde_json::to_value(r.kind)
                            .ok()
                            .as_ref()
                            .and_then(Value::as_str)
                            == Some(k)
                    })
                    && req["author"]
                        .as_str()
                        .is_none_or(|a| r.authors.iter().any(|s| s == a))
            });
            let mut result = json!({"versions":rows,"participant":participant});
            for (index, row) in rows.iter().enumerate() {
                if crate::disk_change::shared::archive_reference(&row.kind, &row.note).is_some() {
                    let public = &mut result["versions"][index];
                    public["externalArchive"] = json!(!participant);
                    public["note"] = json!("");
                }
            }
            if participant && req["scopeObjects"] == true {
                let mut units = serde_json::Map::new();
                for row in &rows {
                    let changes = store.version(&row.id)?.revision.meta.changes;
                    units.insert(row.id.to_string(), json!(changes.into_iter()
                        .filter(|c| c.kind != "PackagePart")
                        .map(|c| json!({"id":c.id,"pages":c.pages}))
                        .collect::<Vec<_>>()));
                }
                result["scopeObjects"] = units.into();
            }
            if req["details"] == true {
                result["details"] = json!(store.events(folio_history::Stream::Journal, doc)?);
            }
            result
        }
        "history.get" => {
            let id = read_version(f, &store, req, "version")?;
            let v = store.version(&id)?;
            json!({"version":req["version"],"parts":store.tree(&v.revision.tree)?.parts,"info":v})
        }
        "history.objectHistory" => {
            json!({"entries":store.index(doc)?.objects.remove(field(req,"object")?).unwrap_or_default()})
        }
        "history.pageHistory" => {
            json!({"entries":store.index(doc)?.pages.remove(field(req,"page")?).unwrap_or_default()})
        }
        "history.compare" => {
            let before = read_version(f, &store, req, "before")?;
            let attribution = folio_history::Attribution {
                host: folio_project::lock::user_name(),
                ..Default::default()
            };
            let changes = if req["after"].is_null() || req["after"] == "current" {
                let p = match crate::project::prepare_history(s, f) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                let mut cache = f.history.lock().unwrap_or_else(|e| e.into_inner());
                let (working, _) = snapshot(f, &store, &mut cache, &p, VersionKind::Save, "", "")?;
                let mut changes = store.compare_snapshot(&before, &working, &attribution)?;
                placement::fill(s, changes.iter_mut().map(|d| &mut d.change));
                changes
            } else {
                let after = read_version(f, &store, req, "after")?;
                let target = store.version(&after)?.revision;
                let mut attribution = attribution;
                for c in &target.meta.changes {
                    if !c.pages.is_empty() { attribution.pages.insert(c.id.clone(), c.pages.clone()); }
                    if target.parents.first() == Some(&before) { attribution.contributors.insert(c.id.clone(), c.authors.clone()); }
                }
                store.compare(&before, &after, &attribution)?
            };
            json!({"changes":changes})
        }
        "history.saveAsCopy" | "history.recoverAssets" => {
            if let Err(e) = crate::project::writable(f) {
                return Ok(e);
            }
            if participant {
                return Err(io::Error::other("호스트에서 사용할 수 있습니다."));
            }
            let id = version(&store, doc, req, "version")?;
            if cmd == "history.recoverAssets" {
                let prepared =
                    match crate::project::prepare_package(s, f, &f.opened.file, None, None) {
                        Ok(p) => p,
                        Err(e) => return Ok(e),
                    };
                let checkpoint = capture(s, f, &prepared, VersionKind::RecoverAssets, "", "")?;
                let tree = store.tree(&store.version(&id)?.revision.tree)?;
                let manifest_hash = tree
                    .parts
                    .get(format::MANIFEST_PART)
                    .ok_or_else(|| io::Error::other("버전에 문서 정보가 없습니다."))?;
                let mut manifest = serde_json::from_slice(&store.read_blob(manifest_hash)?)?;
                let paths = copy::restore_assets(f, &store, &tree, &mut manifest)?;
                json!({"version":checkpoint,"paths":paths})
            } else {
                copy::save(f, &store, &id, req)?
            }
        }
        "history.name" => {
            if let Err(e) = crate::project::writable(f) {
                return Ok(e);
            }
            let name = field(req, "name")?;
            let note = req["note"].as_str().unwrap_or("");
            if req.get("version").is_some() {
                let _guard = f.history.lock().unwrap_or_else(|e| e.into_inner());
                let id = version(&store, doc, req, "version")?;
                let tree = store.tree(&store.version(&id)?.revision.tree)?;
                let snapshot = Snapshot {
                    parts: tree
                        .parts
                        .into_iter()
                        .map(|(k, h)| (k, Part::Stored(h)))
                        .collect(),
                    assets: tree.assets,
                    fonts: tree.fonts,
                    parents: vec![id],
                    meta: meta(f, VersionKind::Named, name, note),
                };
                json!({"version":store.save(&snapshot,None)?})
            } else {
                let p = match crate::project::prepare_history(s, f) {
                    Ok(p) => p,
                    Err(e) => return Ok(e),
                };
                return Ok(record(s, f, &p, VersionKind::Named, name, note));
            }
        }
        "history.activity" | "history.exportActivity" => {
            super::activity_report::run(s, &store, req)?
        }
        "history.verify" => {
            let v = if req["repair"] == true {
                if let Err(e) = crate::project::writable(f) {
                    return Ok(e);
                }
                store.repair_from_backups()?
            } else {
                store.verify()?
            };
            json!({"diverged":v.heads.iter().filter(|(_,heads)| heads.len()>1).collect::<std::collections::BTreeMap<_,_>>(),"objects":v.objects,"versions":v.versions,"damaged":v.damaged_versions,"incomplete":v.incomplete_versions,"issues":v.issues.into_iter().map(|i|i.message).collect::<Vec<_>>()})
        }
        "history.cleanup" => {
            let now = folio_project::util::now_secs();
            let c = if req["execute"] == true {
                if mcp {
                    return Err(io::Error::other(
                        "프로젝트 기록 정리는 앱에서 실행해 주세요.",
                    ));
                }
                if let Err(e) = crate::project::writable(f) {
                    return Ok(e);
                }
                store.cleanup(&Default::default(), now)?
            } else {
                store.preview_cleanup(&Default::default(), now)?
            };
            json!({"retired":c.retired_versions,"removed":c.removed_objects.len(),"bytes":c.net_reclaimed_bytes(),"objectBytes":c.object_bytes})
        }
        _ => unreachable!(),
    };
    Ok(reply)
}

pub fn dispatch(req: &Value, mcp: bool, context: &Context<'_>) -> bool {
    let cmd = req["cmd"].as_str().unwrap_or("");
    if !READS.contains(&cmd) && !WRITES.contains(&cmd) {
        return false;
    }
    let started = std::time::Instant::now();
    let (timing, elapsed) = std::sync::mpsc::sync_channel(1);
    let session = context.session.lock().unwrap().clone();
    let out = context.out.clone();
    let req = req.clone();
    std::thread::spawn(move || {
        let mut reply = match session
            .as_deref()
            .ok_or_else(|| io::Error::other("문서를 열어 주세요."))
            .and_then(|s| run(s, &req, mcp))
        {
            Ok(mut v) => {
                if v.get("ok").is_none() {
                    v["ok"] = true.into();
                }
                v
            }
            Err(e) => json!({"ok":false,"code":"history","error":e.to_string()}),
        };
        if let Ok(us) = elapsed.recv() {
            reply["dispatchUs"] = json!(us);
        }
        reply["id"] = req["id"].clone();
        reply["type"] = req["cmd"].clone();
        crate::send(&out, reply, &[]);
    });
    let _ = timing.send(started.elapsed().as_micros());
    true
}
