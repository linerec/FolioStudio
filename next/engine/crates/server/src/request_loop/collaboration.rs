use crate::{attach::Incoming, send};
use folio_collab::net::{
    commands::{COMMANDS, Service},
    reach::http::Client,
};
use serde_json::{Value, json};
use std::{io, sync::mpsc};

mod asset_inspection;
mod layout_notice;
mod chat_capture;
mod observer;
mod archive;
#[cfg(test)]
mod t4;
#[cfg(test)]
use t4::new_service;
#[cfg(not(test))]
fn new_service() -> io::Result<Service> {
    Service::new()
}

pub(super) fn dispatch(
    service: &mut Option<Service>,
    req: &Value,
    mcp: bool,
    queue: &mpsc::Sender<Incoming>,
    context: &crate::requests::Context<'_>,
) -> bool {
    let Some(cmd) = COMMANDS.iter().find(|c| req["cmd"] == c.name) else {
        return false;
    };
    let mut start = || -> io::Result<()> {
        if mcp && !cmd.public {
            return Err(io::Error::other("앱에서만 사용할 수 있는 협업 명령입니다."));
        }
        if service.is_none() {
            *service = Some(new_service()?);
        }
        if matches!(cmd.name, "collab.archive.list" | "collab.archive.preview" | "collab.archive.apply") {
            let result = document_request(None, Some((service.as_ref().unwrap(), req)), context)?;
            send(context.out, json!({"id":req["id"],"ok":true,"result":result}), &[]);
            return Ok(());
        }
        let queue = queue.clone();
        let jobs = queue.clone();
        let replicas=queue.clone();
        let sessions=context.session.clone();
        let (fonts, profiles, out, id) = (context.font_pool.clone(), context.profiles.clone(), context.out.clone(), req["id"].clone());
        let session = context
            .session
            .lock()
            .map_err(|_| io::Error::other("프로젝트를 읽을 수 없습니다."))?
            .clone();
        let sync_project = if matches!(cmd.name, "collab.space.create" | "collab.space.open" | "collab.host.importKey" | "collab.join") {
            session.as_ref().and_then(|s| s.folio.as_ref()).map(|f| f.opened.project.root.clone())
        } else { None };
        let inspect_threads = cmd.name == "collab.assignmentPreview" || (cmd.name == "collab.assign" && (req["completeThreads"] == true || req["keepThreads"] == true));
        let local_submission = cmd.name == "collab.submit" && req.get("versions").is_none();
        service.as_ref().unwrap().submit(
            cmd,
            req.clone(),
            crate::recovery::user_dir()?,
            Client {
                tls: Some(crate::urlcheck::tls()),
            },
            move || {
                let s = session
                    .as_ref()
                    .ok_or_else(|| io::Error::other("프로젝트 문서를 열어 주세요."))?;
                let f = s
                    .folio
                    .as_ref()
                    .ok_or_else(|| io::Error::other("프로젝트 문서를 열어 주세요."))?;
                if cmd.mutating() && f.read_only() {
                    return Err(io::Error::other("읽기 전용 프로젝트입니다."));
                }
                let mut lock_document = if local_submission {
                    let edit = s.edit.as_ref().ok_or_else(|| io::Error::other("제출할 작업 사본을 열어 주세요."))?;
                    let state = crate::edit::lock_for_read(edit);
                    if state.editor.preview_label().is_some() {
                        return Err(io::Error::other("편집을 마친 다음 제출해 주세요."));
                    }
                    Some((f.opened.file.clone(), state.editor.clone()))
                } else { None };
                let catalog = if matches!(
                    cmd.name,
                    "collab.space.create" | "collab.space.close" | "collab.assign"
                        | "collab.workingCopy.localEdits" | "collab.assignmentPreview" | "collab.reassign"
                        | "collab.lock"
                        | "collab.unlock"
                        | "collab.presence.update"
                ) {
                    let ed = crate::edit::lock_for_read(
                        s.edit
                            .as_ref()
                            .ok_or_else(|| io::Error::other("편집할 수 없는 문서입니다."))?,
                    );
                    let index = folio_edit::object_index::ObjectIndex::new(
                        &ed.editor,
                        folio_project::hash::sha256_bytes,
                    )
                    .map_err(|e| io::Error::other(e.to_string()))?;
                    if !matches!(cmd.name, "collab.presence.update" | "collab.assignmentPreview") {
                        lock_document=Some((f.opened.file.clone(), ed.editor.clone()));
                    }
                    let placement = folio_preflight::ItemPages::new(&s.doc, &s.layout);
                    let mut catalog = folio_collab::model::catalog::Catalog::from_document(
                            &f.opened.manifest.id,
                            &s.doc,
                            &placement,
                            &index,
                            &ed.editor,
                        )
                        .map_err(io::Error::other)?;
                    if inspect_threads {
                        catalog.collect_boundaries(&s.doc, &placement);
                        catalog.collect_flows(&s.doc, &placement, &s.layout, &ed.editor);
                    }
                    Some(catalog)
                } else {
                    None
                };
                Ok(folio_collab::net::host::Project {
                    archive_catalog: archive::catalog,
                    close_release: (cmd.name == "collab.space.close").then(|| crate::version_history::close_release(s.clone(), fonts, profiles, out, id)),
                    lock_document,
                    inspect_asset: Some(asset_inspection::inspect),
                    root: f.opened.project.root.clone(),
                    document: f.opened.manifest.id.clone(),
                    references: if matches!(cmd.name, "collab.space.create" | "collab.space.open" | "collab.host.importKey" | "collab.files.check" | "collab.files.recover") {
                        let (saved, _) = folio_project::format::read_manifest(&f.opened.file).map_err(io::Error::other)?;
                        if saved.id != f.opened.manifest.id { return Err(io::Error::other("열린 문서의 파일이 변경되었습니다.")); }
                        saved.references
                    } else { Vec::new() },
                    catalog,
                    version:Some(observer::version(sessions.clone(),f.opened.project.root.clone(),cmd.name=="collab.join")),
                    replica:Some(std::sync::Arc::new(move|job|replicas.send(Incoming::CollabReplica(job)).map_err(|_|io::Error::other("문서 엔진이 종료되었습니다.")))),
                    read_local:Some(observer::new(sessions)),
                    queue: Some(std::sync::Arc::new(move |job| {
                        jobs.send(Incoming::CollabDocument(job))
                            .map_err(|_| io::Error::other("문서 엔진이 종료되었습니다."))
                    })),
                })
            },
            move |mut message| {
                if message["ok"] == true && let Some(root) = &sync_project {
                    message["result"]["syncFolder"] = json!(sync_folder(root));
                }
                let _ = queue.send(Incoming::Collaboration(message));
            },
        )
    };
    if let Err(error) = start() {
        send(
            context.out,
            json!({"id":req["id"],"ok":false,"error":error.to_string()}),
            &[],
        );
    }
    true
}

fn sync_folder(root: &std::path::Path) -> bool {
    folio_package::protect::sync_root(root).is_some() || root.ancestors().any(|p|
        p.join(".dropbox").exists() || p.join(".dropbox.cache").is_dir()
        || p.file_name().is_some_and(|n| n == "com~apple~CloudDocs")
    ) || ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os)
        .filter_map(|p| std::path::PathBuf::from(p).canonicalize().ok())
        .any(|p| root.canonicalize().is_ok_and(|r| r.starts_with(p)))
}

fn report_disk_change(context: &crate::requests::Context<'_>, document: &str, change: &Value) -> io::Error {
    send(context.out, json!({"event":"collab.files.changed",
        "file":{"document":document,"state":"documentChanged"}, "change":change}), &[]);
    io::Error::other("문서 파일이 외부에서 변경되었습니다. 저장할 버전을 확인해 주세요.")
}

fn verify_document(context: &crate::requests::Context<'_>, current: &crate::Session, document: &str) -> io::Result<()> {
    let r = crate::project::disk_state(&json!({}), current);
    if !r["change"].is_null() {
        return Err(report_disk_change(context, document, &r["change"]));
    }
    if r["ok"] != true {
        return Err(io::Error::other("문서 파일의 상태를 확인할 수 없습니다."));
    }
    Ok(())
}

pub(super) fn document(
    job: &folio_collab::net::host::document::Job,
    context: &crate::requests::Context<'_>,
) -> io::Result<Value> {
    document_request(Some(job), None, context)
}

fn document_request(
    job: Option<&folio_collab::net::host::document::Job>,
    archive: Option<(&Service, &Value)>,
    context: &crate::requests::Context<'_>,
) -> io::Result<Value> {
    let unavailable = || io::Error::other("편집할 수 있는 프로젝트 문서를 열어 주세요.");
    let current = context
        .session
        .lock()
        .map_err(|_| unavailable())?
        .clone()
        .ok_or_else(unavailable)?;
    let f = current
        .folio
        .as_ref()
        .filter(|f| job.is_none_or(|j| !f.read_only() && f.opened.project.root == j.root()))
        .ok_or_else(unavailable)?;
    if job.is_some_and(|j| j.may_save_document()) || archive.is_some_and(|(_,r)|r["cmd"]=="collab.archive.apply") { verify_document(context, &current, &f.opened.manifest.id)?; }
    let mut editor = {
        let mut ed = crate::edit::lock_for_read(current.edit.as_ref().ok_or_else(unavailable)?);
        if ed.editor.preview_label().is_some() {
            return Err(io::Error::other(
                "문서 미리보기가 끝난 후 다시 시도해 주세요.",
            ));
        }
        ed.editor.recovery_snapshot()
    };
    let index =
        folio_edit::object_index::ObjectIndex::new(&editor, folio_project::hash::sha256_bytes)
            .map_err(|e| io::Error::other(e.to_string()))?;
    let placement = folio_preflight::ItemPages::new(&current.doc, &current.layout);
    let mut catalog = folio_collab::model::catalog::Catalog::from_document(
        &f.opened.manifest.id,
        &current.doc,
        &placement,
        &index,
        &editor,
    )
    .map_err(io::Error::other)?;
    // Kept threads (16-23) follow the host's paragraphs and report its overflow.
    catalog.collect_flows(&current.doc, &placement, &current.layout, &editor);
    if let Some(job) = job.filter(|j| j.is_chat_capture()) { return job.capture_chat(&catalog, |page,spec| chat_capture::render(context,&current,page,spec)); }
    let references = {
        let ed = crate::edit::lock_for_read(current.edit.as_ref().ok_or_else(unavailable)?);
        let mut refs = f.opened.manifest.references.clone();
        if let Some(g) = &ed.graphics {
            for r in &g.references {
                if !refs.iter().any(|old| old.id == r.id) {
                    refs.push(r.clone());
                }
            }
        }
        refs
    };
    if let Some(job) = job.filter(|j| j.is_working_copy()) { return job.working_copy(editor, catalog, &f.opened.file, references); }
    let resources = folio_collab::model::permission::Resources {
        styles: current
            .doc
            .styles
            .paragraph
            .iter()
            .chain(&current.doc.styles.character)
            .map(|s| s.id.clone())
            .collect(),
        layers: current.doc.layers.iter().map(|l| l.id.clone()).collect(),
        assets: references
            .iter()
            .filter_map(|r| Some((r.id.clone(), r.sha256.clone()?.try_into().ok()?)))
            .collect(),
        ..Default::default()
    }
    .with_document(editor.parts());
    if archive.is_some() || job.is_some_and(|j|j.is_review()) {
        let render = |copy: &folio_edit::Editor, page: &str, object: &str, refs: &[folio_project::format::Reference]| {
                let preview = crate::edit::external_session_with_references(&current, copy.clone(), refs)
                    .map_err(io::Error::other)?;
                let page_index = preview
                    .doc
                    .spreads
                    .iter()
                    .flat_map(|s| &s.pages)
                    .find(|p| p.id == page)
                    .ok_or_else(unavailable)?
                    .index;
                let mut selected = vec![object.to_owned()];
                for frame in preview.doc.spreads.iter().flat_map(|s| &s.items) {
                    if frame.text_frame().is_some_and(|f| f.story == object) {
                        selected.push(frame.id.clone());
                    }
                }
                crate::attach_image::render_selected(
                    &json!({"page":page_index,"longEdge":800,"selection":true}),
                    &preview,
                    context.profiles,
                    Some(&selected),
                )
                .map_err(io::Error::other)
            };
        let restore = |live: &folio_edit::Editor, old: &folio_edit::Editor, id: &str, pages: &std::collections::BTreeSet<String>| {
                let historical = crate::edit::external_session(&current, old.clone()).map_err(io::Error::other)?;
                crate::version_history::restore_deleted(live, old, id, pages, &historical)
            };
        let measure = |candidate: &folio_edit::Editor| {
                let next = crate::edit::external_session(&current, candidate.clone()).map_err(io::Error::other)?;
                let ix = folio_edit::object_index::ObjectIndex::new(candidate, folio_project::hash::sha256_bytes)
                    .map_err(|e| io::Error::other(e.to_string()))?;
                let placement = folio_preflight::ItemPages::new(&next.doc, &next.layout);
                folio_collab::model::catalog::Catalog::from_document(&catalog.document, &next.doc, &placement, &ix, candidate)
                    .map_err(io::Error::other)
            };
        let date = folio_package::time::now(None).iso;
        if let Some((service, req)) = archive {
            return service.review_archive(
                &f.opened.project.root, &crate::recovery::user_dir()?, req, &editor, &index, &catalog,
                &resources, &references, f.read_only(), &date[..10], render, restore, measure,
                |copy, added| {
                    let next = crate::edit::external_session_with_references(&current, copy.clone(), added)
                        .map_err(io::Error::other)?;
                    publish(context, &current, next)
                },
            );
        }
        return job.ok_or_else(unavailable)?.review(
            &mut editor, &index, &catalog, &f.opened.file, &date[..10],
            |ed,page,id| render(ed,page,id,&[]), restore, &resources, measure,
            |copy| {
                let next = crate::edit::external_session(&current, copy.clone()).map_err(io::Error::other)?;
                publish(context, &current, next)
            },
        );
    }
    let job = job.ok_or_else(unavailable)?;
    if job.is_asset() {
        // The picture the uploaded file replaces: the link the frame holds now.
        let replaced = job.object()
            .and_then(|object| index.entries().find(|row| row.id == object))
            .and_then(|row| editor.part(&row.part)?.get(row.bytes.clone()))
            .and_then(folio_collab::model::working_copy::first_reference);
        return job.asset(&catalog, &references, replaced.as_deref(), |reference| {
            let next = crate::edit::external_session(&current, editor.clone())
                .map_err(io::Error::other)?;
            {
                let mut ed =
                    crate::edit::lock_for_read(next.edit.as_ref().ok_or_else(unavailable)?);
                let graphics = ed.graphics.as_mut().ok_or_else(unavailable)?;
                crate::edit::register_reference(graphics, &f.opened.project.root, &reference);
            }
            publish(context, &current, next)
        });
    }
    job.execute(
        &mut editor,
        &index,
        &catalog,
        &f.opened.file,
        &resources,
        |candidate| {
            let next = crate::edit::external_session(&current, candidate.clone()).map_err(io::Error::other)?;
            let ix = folio_edit::object_index::ObjectIndex::new(candidate,folio_project::hash::sha256_bytes)
                .map_err(|e|io::Error::other(e.to_string()))?;
            let placement = folio_preflight::ItemPages::new(&next.doc, &next.layout);
            folio_collab::model::catalog::Catalog::from_document(&catalog.document,&next.doc,&placement,&ix,candidate)
                .map(|mut c| { c.collect_flows(&next.doc, &placement, &next.layout, candidate); c })
                .map_err(io::Error::other)
        },
        |candidate| {
            let next = crate::edit::external_session(&current, candidate.clone())
                .map_err(io::Error::other)?;
            publish(context, &current, next)
        },
    )
}

fn publish(
    context: &crate::requests::Context<'_>,
    current: &std::sync::Arc<crate::Session>,
    next: crate::Session,
) -> io::Result<()> {
    let unavailable = || io::Error::other("열려 있는 문서가 바뀌었습니다.");
    let mut open = context.session.lock().map_err(|_| unavailable())?;
    if !open
        .as_ref()
        .is_some_and(|s| std::sync::Arc::ptr_eq(s, current))
    {
        return Err(unavailable());
    }
    let reply = crate::project::save(&json!({}), &next);
    if reply["code"] == "documentChangedOnDisk" && let Some(f) = &current.folio {
        return Err(report_disk_change(context, &f.opened.manifest.id, &reply));
    }
    if reply["ok"] != true && reply["saved"] != true {
        return Err(io::Error::other(
            reply["error"]
                .as_str()
                .unwrap_or("문서를 저장하지 못했습니다.")
                .to_owned(),
        ));
    }
    if let Some(edit) = &next.edit {
        crate::edit::mark_saved(edit, None)
    }
    let next = std::sync::Arc::new(next);
    *open = Some(next.clone());
    drop(open);
    if let Some(edit) = crate::edit::external_edit_reply(current, &next) {
        send(context.out, json!({"event":"external-edit","path":next.source_path,
            "detail":{"source":"collab","edit":edit}}), &[]);
    }
    Ok(())
}

pub(super) fn replica(job:&folio_collab::net::participant::projection::Job,context:&crate::requests::Context<'_>)->io::Result<()>{
    let unavailable=||io::Error::other("해당 작업 사본을 열어 주세요.");
    let current=context.session.lock().map_err(|_|unavailable())?.clone().ok_or_else(unavailable)?;
    let f=current.folio.as_ref().ok_or_else(unavailable)?;
    if f.opened.project.root!=job.root() || f.opened.manifest.id!=job.document() || f.read_only(){return Err(unavailable())}
    verify_document(context,&current,&f.opened.manifest.id)?;
    let mut ed=crate::edit::lock_for_read(current.edit.as_ref().ok_or_else(unavailable)?);
    if ed.editor.preview_label().is_some(){return Err(unavailable())}
    let mut candidate=ed.editor.recovery_snapshot();
    drop(ed);
    let mut notice = None;
    let references = job.references()?;
    job.apply(&mut candidate,|editor|{
        let next=crate::edit::external_session_with_references(&current,editor.clone(),&references).map_err(io::Error::other)?;
        let old = crate::edit::lock_for_read(current.edit.as_ref().ok_or_else(unavailable)?);
        notice = layout_notice::change(&current, &old.editor, &next, editor);
        drop(old);
        publish(context,&current,next)
    })?;
    if let Some((parent, overset)) = notice {
        send(context.out, json!({"event":"collab.layout.changed","document":job.document(),
            "parent":parent,"overset":overset}), &[]);
    }
    Ok(())
}
