use super::{
    FolioSession, PreparedPackage, capture,
    commands::version,
    preview,
    selection::{self, Ids, Parts},
    sources, store,
};
use crate::{Session, edit, requests::Context};
use folio_collab::{
    model::space::{Lock, Phase, Space},
    net::host::history_space,
};
use folio_edit::{
    Editor, ExternalChange,
    object_index::{ObjectIndex, ObjectKind},
};
use folio_history::{Payload, Stream, VersionKind};
use folio_project::hash::sha256_bytes;
use serde_json::{Value, json};
use std::{
    io,
    sync::{Arc, Mutex},
};

fn error(s: impl ToString) -> io::Error {
    io::Error::other(s.to_string())
}
fn list(req: &Value, key: &str) -> io::Result<Ids> {
    let rows = req[key]
        .as_array()
        .ok_or_else(|| error("복원할 항목을 선택해 주세요."))?;
    if rows.is_empty() {
        return Err(error("복원할 항목을 선택해 주세요."));
    }
    rows.iter()
        .map(|v| {
            v.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| error("항목 ID를 확인해 주세요."))
        })
        .collect()
}

fn selected(
    req: &Value,
    s: &Session,
    historical: Option<&Session>,
    editor: &Editor,
    old: &Editor,
    space: Option<&Space>,
) -> io::Result<(Ids, Ids)> {
    let scope = req["scope"].as_str().unwrap_or("document");
    let mut pages = match scope {
        "pages" => list(req, "pages")?,
        "assignment" => space
            .and_then(|s| s.assignments.get(req["assignment"].as_str()?))
            .filter(|a| {
                s.folio
                    .as_ref()
                    .is_some_and(|f| f.opened.manifest.id == a.document)
            })
            .ok_or_else(|| error("문서의 할당을 찾을 수 없습니다."))?
            .pages
            .clone(),
        _ => Ids::new(),
    };
    let ids = match scope {
        "document" => Ids::new(),
        "objects" | "story" => {
            let ids = if scope == "objects" {
                list(req, "objects")?
            } else {
                Ids::from([req["story"]
                    .as_str()
                    .ok_or_else(|| error("글 흐름을 선택해 주세요."))?
                    .into()])
            };
            let mut found = Ids::new();
            for e in [editor, old] {
                let ix = ObjectIndex::new(e, sha256_bytes).map_err(error)?;
                found.extend(
                    ix.entries()
                        .filter(|r| (r.kind == ObjectKind::Story) == (scope == "story"))
                        .map(|r| r.id.clone()),
                );
            }
            if !ids.is_subset(&found) {
                return Err(error("복원할 개체 또는 글 흐름을 찾을 수 없습니다."));
            }
            ids
        }
        "pages" | "assignment" => {
            let historical =
                historical.ok_or_else(|| error("페이지 복원에는 버전이 필요합니다."))?;
            let available: Ids = [s, historical]
                .into_iter()
                .flat_map(|s| &s.doc.spreads)
                .flat_map(|s| &s.pages)
                .map(|p| p.id.clone())
                .collect();
            if !pages.is_subset(&available) {
                return Err(error("복원할 페이지를 찾을 수 없습니다."));
            }
            let present: Ids = s
                .doc
                .spreads
                .iter()
                .flat_map(|s| &s.pages)
                .map(|p| p.id.clone())
                .collect();
            if !pages.is_subset(&present) {
                match req["missingPages"].as_str() {
                    Some("recreate") => {}
                    Some("skip") => pages.retain(|id| present.contains(id)),
                    _ => {
                        return Err(error(
                            "현재 문서에 없는 페이지를 다시 만들지 선택해 주세요.",
                        ));
                    }
                }
            }
            let mut ids = selection::units(editor, s, &pages)?;
            ids.extend(selection::units(old, historical, &pages)?);
            ids
        }
        _ => return Err(error("복원 범위를 확인해 주세요.")),
    };
    Ok((ids, pages))
}

fn collab_locks(space: &Space, doc: &str, pages: &Ids, ids: &Ids, all: bool, locks: &mut Ids) {
    let owners = space.owners.get(doc);
    for (name, a) in &space.assignments {
        if a.document == doc
            && (a.phase == Phase::Locked || space.locks.contains(&Lock::Assignment(name.clone())))
            && (all
                || !a.pages.is_disjoint(pages)
                || ids
                    .iter()
                    .any(|id| owners.and_then(|o| o.get(id)) == Some(name)))
        {
            locks.insert(name.clone());
        }
    }
    for lock in &space.locks {
        match lock {
            Lock::Page { document, page } if document == doc && (all || pages.contains(page)) => {
                locks.insert(page.clone());
            }
            Lock::Object { document, id } if document == doc && (all || ids.contains(id)) => {
                locks.insert(id.clone());
            }
            _ => {}
        }
    }
}

fn detail(
    req: &Value,
    store: &folio_history::Store,
    doc: &str,
    editor: &Editor,
) -> io::Result<(Parts, Ids)> {
    let id = req["change"]
        .as_str()
        .ok_or_else(|| error("세부 변경을 선택해 주세요."))?;
    let scope = req["scope"].as_str().unwrap_or("");
    let ids = match scope {
        "objects" => list(req, "objects")?,
        "story" => Ids::from([req["story"]
            .as_str()
            .ok_or_else(|| error("글 흐름을 선택해 주세요."))?
            .into()]),
        _ => return Err(error("세부 변경에서는 개체 또는 글 흐름을 선택해 주세요.")),
    };
    let event = store
        .events(Stream::Journal, doc)?
        .into_iter()
        .find(|e| e.id.as_str() == id)
        .ok_or_else(|| error("세부 변경을 찾을 수 없습니다."))?;
    let Payload::Journal { changes, .. } = event.event.payload else {
        return Err(error("세부 변경을 찾을 수 없습니다."));
    };
    let mut target = editor.parts().clone();
    let index = ObjectIndex::new(editor, sha256_bytes).map_err(error)?;
    let mut records: Vec<_> = index
        .entries()
        .filter(|r| ids.contains(&r.id) && (r.kind == ObjectKind::Story) == (scope == "story"))
        .collect();
    if records.len() != ids.len() {
        return Err(error(
            "현재 문서에서 위치를 확인할 수 없습니다. 버전을 선택해 주세요.",
        ));
    }
    records.sort_by_key(|r| std::cmp::Reverse(r.bytes.start));
    let mut expected = Vec::new();
    for r in records {
        let d = changes
            .iter()
            .find(|d| d.change.id == r.id)
            .ok_or_else(|| error("이 세부 변경에 선택한 항목이 없습니다."))?;
        let hash = match req["side"].as_str().unwrap_or("after") {
            "before" => &d.before,
            "after" => &d.after,
            _ => return Err(error("변경 전 또는 변경 후를 선택해 주세요.")),
        };
        let value = hash
            .as_ref()
            .map(|h| store.read_blob(h))
            .transpose()?
            .map(String::from_utf8)
            .transpose()
            .map_err(error)?;
        if r.kind == ObjectKind::Story && value.is_none() {
            return Err(error(
                "글 흐름을 삭제한 시점은 문서 버전에서 복원해 주세요.",
            ));
        }
        expected.push((r.id.clone(), hash.clone()));
        target
            .get_mut(&r.part)
            .unwrap()
            .replace_range(r.bytes.clone(), value.as_deref().unwrap_or(""));
    }
    let checked = ObjectIndex::new(&Editor::new(target.clone()), sha256_bytes).map_err(error)?;
    for (id, hash) in expected {
        let row = checked.entries().find(|r| r.id == id);
        if row.map(|r| r.sha256.as_str()) != hash.as_ref().map(|h| h.as_str()) {
            return Err(error("이 세부 변경은 문서 버전에서 복원해 주세요."));
        }
    }
    Ok((target, ids))
}

fn prepared(s: &Session, f: &FolioSession) -> io::Result<PreparedPackage> {
    crate::project::prepare_package(s, f, &f.opened.file, None, None).map_err(error)
}
type Slot = Arc<Mutex<Option<Arc<Session>>>>;
fn restore(
    req: &Value,
    cur: &Arc<Session>,
    slot: &Slot,
    fonts: &crate::Fonts,
    profiles: &Arc<crate::Profiles>,
    host: Option<folio_collab::net::host::document::RestoreHost>,
) -> io::Result<Value> {
    let f = cur
        .folio
        .as_ref()
        .ok_or_else(|| error("프로젝트 문서를 열어 주세요."))?;
    if let Err(e) = crate::project::writable(f) {
        return Ok(e);
    }
    if f.opened
        .project
        .file
        .extra
        .get("collab")
        .is_some_and(|v| v["role"] == "participant")
    {
        return Err(error("호스트에서 복원해 주세요."));
    }
    let shared = cur
        .edit
        .as_ref()
        .ok_or_else(|| error("읽기 전용 문서입니다."))?;
    let mut editor = edit::lock_for_change(shared).map_err(error)?.editor.clone();
    let rev = editor.version();
    let before = prepared(cur, f)?;
    if before.saved_rev != Some(rev) {
        return Err(error("문서가 변경되었습니다. 다시 시도하십시오."));
    }
    let store = store(f)?;
    let doc = &f.opened.manifest.id;
    let root = &f.opened.project.root;
    let settings = crate::recovery::user_dir()?;
    let collab = history_space(root, &settings)?;
    if collab.is_some() && host.is_none() {
        return Err(error("협업 공간을 호스트로 연 뒤 복원해 주세요."));
    }
    let whole = req["scope"].as_str().unwrap_or("document") == "document";
    let (mut target, ids, pages, historical) = if req.get("change").is_some() {
        let (parts, ids) = detail(req, &store, doc, &editor)?;
        (parts, ids, Ids::new(), None)
    } else {
        let id = version(&store, doc, req, "version")?;
        let parts = store.restore(&id)?;
        if !parts.contains_key(folio_project::format::MANIFEST_PART) || !parts.contains_key("designmap.xml") {
            let meta = store.version(&id)?.revision.meta;
            if crate::disk_change::shared::archive_reference(&meta.kind, &meta.note).is_some() {
                return Err(error("버전에 문서 정보가 없습니다."));
            }
        }
        let old = Editor::new(
            parts
                .iter()
                .filter(|(p, _)| !p.starts_with("folio/"))
                .map(|(p, b)| Ok((p.clone(), String::from_utf8(b.clone()).map_err(error)?)))
                .collect::<io::Result<_>>()?,
        );
        let session = matches!(req["scope"].as_str(), Some("assignment" | "pages"))
            .then(|| preview::load(f, req, fonts, profiles))
            .transpose()?;
        let (ids, pages) = selected(
            req,
            cur,
            session.as_ref(),
            &editor,
            &old,
            collab.as_ref().map(|(_, s)| s),
        )?;
        let target = if whole {
            old.parts().clone()
        } else {
            selection::subset(&editor, &old, &ids, &pages)?
        };
        (
            target,
            ids,
            pages,
            Some((parts, store.tree(&store.version(&id)?.revision.tree)?)),
        )
    };
    let mut locks = selection::locked(&editor, &target, &ids, whole)?;
    if let Some((_, space)) = &collab {
        let mut affected = pages.clone();
        if !whole && !ids.is_empty() {
            let index = ObjectIndex::new(&editor, sha256_bytes).map_err(error)?;
            let placement = folio_preflight::ItemPages::new(&cur.doc, &cur.layout);
            for p in cur.doc.spreads.iter().flat_map(|s| &s.pages) {
                if index
                    .for_pages(&[p.index], &placement)
                    .iter()
                    .any(|r| ids.contains(&r.id))
                {
                    affected.insert(p.id.clone());
                }
            }
        }
        collab_locks(space, doc, &affected, &ids, whole, &mut locks);
    }
    if !locks.is_empty() && req["confirmLocked"] != true {
        return Ok(json!({"ok":false,"code":"locked","count":locks.len(),"locked":locks}));
    }
    let source = historical
        .map(|(parts, tree)| {
            sources::prepare(f, &store, tree, &parts, &before, (!whole).then_some(&ids))
        })
        .transpose()?
        .flatten();
    if source.is_some() {
        target.insert(sources::MARKER.into(), folio_project::util::uuid_v4());
    } else if let Some(marker) = editor.part(sources::MARKER) {
        target.insert(sources::MARKER.into(), marker.into());
    }
    let names: Ids = editor
        .parts()
        .keys()
        .chain(target.keys())
        .cloned()
        .collect();
    let changes: Vec<_> = names
        .into_iter()
        .filter_map(|part| {
            let before = editor.part(&part).map(str::to_owned);
            let after = target.remove(&part);
            (before != after).then_some(ExternalChange::Part {
                part,
                before,
                after,
            })
        })
        .collect();
    if changes.is_empty() {
        return Ok(json!({"ok":true,"changed":false}));
    }
    editor
        .apply_restore("버전 복원", changes, whole)
        .map_err(error)?;
    let candidate = Arc::new(edit::session_with_source(cur, editor, source).map_err(error)?);
    let after = prepared(&candidate, f)?;
    let mut current = slot.lock().unwrap();
    let original = edit::lock_for_change(shared).map_err(error)?;
    if !current.as_ref().is_some_and(|s| Arc::ptr_eq(s, cur))
        || original.editor.version() != rev
        || collab.as_ref().map(|(r, _)| r)
            != history_space(root, &settings)?.as_ref().map(|(r, _)| r)
    {
        return Err(error("복원 중 문서가 변경되었습니다. 다시 시도하십시오."));
    }
    let origin = req["version"]
        .as_str()
        .or(req["change"].as_str())
        .unwrap_or("");
    let first = capture(cur, f, &before, VersionKind::Restore, "복원 전", origin)?;
    f.history.lock().unwrap().changed.clear();
    if let Some((revision, _)) = collab {
        use folio_collab::store::blobs::Digest;
        let mut changed: Vec<_> = after
            .changes
            .iter()
            .filter(|(k, v)| before.changes.get(*k) != Some(*v))
            .map(|(k, v)| (k.clone(), v.as_ref().map(|s| Digest::of(s.as_bytes()))))
            .collect();
        for (path, bytes) in folio_project::format::folio_entries(
            &after.manifest,
            after.saved_lines.as_deref(),
            after.report.as_deref(),
        )
        .map_err(error)?
        {
            changed.push((path.to_owned(), Some(Digest::of(bytes.as_ref()))));
        }
        let result =
            host.unwrap()
                .publish(root, &f.opened.file, doc, revision, origin, changed, || {
                    let saved = crate::project::save_prepared(&json!({}), &candidate, Some(&after));
                    if saved["ok"] == true {
                        Ok(())
                    } else {
                        Err(error(saved))
                    }
                });
        if let Err(e) = result {
            f.history.lock().unwrap().changed.clear();
            return Err(e);
        }
    }
    let mut edited = edit::state(&candidate);
    edited["document"] = candidate.summary.clone();
    let pages = |s: &Session| s.doc.spreads.iter().map(|spread| spread.pages.len()).sum::<usize>();
    edited["pages"] = json!((0..pages(cur).max(pages(&candidate))).collect::<Vec<_>>());
    edited["parts"] = json!(after.changes.keys().collect::<Vec<_>>());
    *current = Some(candidate.clone());
    let last = capture(&candidate, f, &after, VersionKind::Restore, "복원 후", origin).map_err(|e| {
        error(format!(
            "문서를 복원했지만 복원 후 버전 기록을 저장하지 못했습니다. {e}"
        ))
    })?;
    Ok(json!({"ok":true,"changed":true,"edit":edited,"before":first,"after":last}))
}

pub(crate) fn dispatch_restore(
    req: &Value,
    context: &Context<'_>,
    service: Option<&folio_collab::net::commands::Service>,
) -> bool {
    if req["cmd"] != "history.restore" {
        return false;
    }
    let active = context.session.lock().unwrap().clone();
    let Some(mut cur) = active else {
        crate::send(
            context.out,
            json!({"id":req["id"],"ok":false,"error":"문서를 열어 주세요."}),
            &[],
        );
        return true;
    };
    if !crate::requests::settle_document(context, &req["id"], &mut cur) {
        return true;
    }
    let (slot, out, fonts, profiles, req) = (
        context.session.clone(),
        context.out.clone(),
        context.font_pool.clone(),
        context.profiles.clone(),
        req.clone(),
    );
    let host = service.map(|s| s.restore_host()).transpose();
    std::thread::spawn(move || {
        let mut reply = (|| {
            let host = host?
                .map(|rx| rx.recv().map_err(error))
                .transpose()?
                .flatten();
            restore(&req, &cur, &slot, &fonts, &profiles, host)
        })()
        .unwrap_or_else(|e| json!({"ok":false,"code":"historyRestore","error":e.to_string()}));
        reply["id"] = req["id"].clone();
        crate::send(&out, reply, &[]);
    });
    true
}
