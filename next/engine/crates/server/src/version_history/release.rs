//! Render the frozen document for both the first output and each later comparison.
use super::{commands::version, preview, snapshot, store};
use crate::{Session, requests::Context};
use folio_history::{Hash, Part, Release, VersionKind};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io, path::{Path, PathBuf}, sync::Arc};

fn portable(req: &Value, fields: &[&str]) -> Value {
    let mut settings = json!({});
    for field in fields {
        if let Some(v) = req.get(field) { settings[field] = v.clone(); }
    }
    settings
}

fn pdf_settings(req: &Value) -> Value {
    portable(req, &["preset","pages","bleed","marks","markOffset","markWeight","customBleed",
        "spreads","acrobatLayers","exportLayers","settings","printingJob","booklet"])
}

fn settings(req: &Value, output: &str) -> Value {
    if output == "pdf" { return pdf_settings(req); }
    let mut settings = portable(req, &["links","fonts","pdf","cjkFonts","instructions","appVersion","utcOffsetMinutes"]);
    settings["export"] = if req["export"].is_object() { pdf_settings(&req["export"]) }
        else { json!({"bleed":true,"marks":{"crop":true}}) };
    settings
}

fn output_fonts(session: &Session) -> io::Result<Vec<folio_history::Font>> {
    let mut faces = BTreeMap::new();
    for (family, style) in &session.doc.fonts_used {
        let resolved = session.fonts.resolve(family, style, &session.doc.font_table);
        if let Some(face) = session.fonts.face_info(resolved.font) {
            faces.insert((face.postscript.clone(), face.version.clone()), face.path.clone());
        }
    }
    faces.into_iter().map(|((name, version), path)| {
        let (digest, _) = folio_project::hash::sha256_file(path.as_path())?;
        let hash = Hash::try_from(digest).map_err(io::Error::other)?;
        Ok(folio_history::Font { name, version, hash })
    }).collect()
}

fn destination(s: &Session, req: &Value, output: &str, scoped: bool) -> io::Result<Option<PathBuf>> {
    let key = if output == "pdf" { "path" } else { "dir" };
    let Some(raw) = req.get(key).and_then(Value::as_str) else {
        if req["cmd"] == "history.reexport" || req["cmd"] == "history.release" { return Ok(None); }
        return Err(io::Error::other("출력 위치를 선택해 주세요."));
    };
    let path = if scoped {
        let rel = folio_project::RelPath::parse(raw).map_err(io::Error::other)?;
        if rel.as_str().split('/').any(|s| s.starts_with('.')) { return Err(io::Error::other("프로젝트 안의 출력 위치를 선택해 주세요.")); }
        folio_project::paths::checked_project_path(&s.folio.as_ref().unwrap().opened.project.root,raw).map_err(io::Error::other)?
    } else { Path::new(raw).to_owned() };
    if output == "pdf" && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Err(io::Error::other("PDF 파일 이름을 입력해 주세요."));
    }
    Ok(Some(path))
}

fn output(session: &Session, release: &Release, path: Option<&Path>, out: &crate::Out, id: &Value) -> io::Result<(Value,BTreeMap<String,Hash>)> {
    let mut req: Value = serde_json::from_str(&release.settings)?;
    let mut hashes = BTreeMap::new();
    if release.output == "pdf" {
        req["releaseTime"] = release.seconds.into();
        req["releaseDate"] = json!(release.output_date);
        let (exported,pages,ms) = crate::render_pdf(session,&req,&|total| {
            crate::send(out,json!({"id":id,"event":"progress","job":"export","stage":"write","done":0,"total":total}),&[]);
        }).map_err(io::Error::other)?;
        hashes.insert("pdf".into(), Hash::of(&exported.pdf));
        if let Some(path) = path { crate::print::write_atomically(path,&exported.pdf).map_err(io::Error::other)?; }
        return Ok((json!({"type":"exported","result":crate::print::export_view(&exported.report,path.unwrap_or(Path::new("")),pages,ms)}),hashes));
    }
    let private = session.source_path.parent().unwrap().join("output");
    let dir = path.unwrap_or(&private);
    req["dir"] = json!(dir);
    req["id"] = id.clone();
    req["releaseFiles"] = true.into();
    req["export"]["releaseTime"] = release.seconds.into();
    req["export"]["releaseDate"] = json!(release.output_date);
    let mut reply = crate::package::package_command(&req,session,Some(out));
    if reply["ok"] != true { return Err(io::Error::other(reply["error"].as_str().unwrap_or("패키지를 만들 수 없습니다.").to_owned())); }
    let written = reply.as_object_mut().and_then(|m| m.remove("written")).ok_or_else(|| io::Error::other("출력 파일 목록이 없습니다."))?;
    for file in written.as_array().into_iter().flatten() {
        let name = file["path"].as_str().ok_or_else(|| io::Error::other("출력 파일 이름이 없습니다."))?;
        let rel = folio_project::RelPath::parse(name).map_err(io::Error::other)?;
        let (hash, _) = folio_project::hash::sha256_file(&rel.to_native(dir))?;
        hashes.insert(name.into(), Hash::try_from(hash).map_err(io::Error::other)?);
    }
    if !reply["result"]["failures"].as_array().is_some_and(Vec::is_empty) || reply["result"]["pdf"].get("error").is_some() {
        return Err(io::Error::other("패키지에 실패한 항목이 있어 출고 버전을 만들 수 없습니다."));
    }
    Ok((reply,hashes))
}

fn run(s: &Session, req: &Value, mcp: bool, fonts: &crate::Fonts, profiles: &Arc<crate::Profiles>, out: &crate::Out) -> io::Result<Value> {
    let f = s.folio.as_ref().ok_or_else(|| io::Error::other("프로젝트 문서를 열어 주세요."))?;
    let store = store(f)?;
    let cmd = req["cmd"].as_str().unwrap_or_default();
    let scoped = cmd.starts_with("history.");
    let historical = cmd == "history.reexport";
    let mut pending = None;
    let (mut release, parts, assets) = if historical {
        let id = version(&store,&f.opened.manifest.id,req,"version")?;
        let rev = store.version(&id)?.revision;
        let release = rev.meta.release.ok_or_else(|| io::Error::other("이 버전에는 출고 파일 정보가 없습니다."))?;
        let tree = store.tree(&rev.tree)?;
        (release,store.restore(&id)?,tree.assets)
    } else {
        if let Err(e) = crate::project::writable(f) { return Ok(e); }
        let kind = if cmd == "package" { "package" } else { req["output"].as_str().unwrap_or("pdf") };
        if !matches!(kind,"pdf"|"package") { return Err(io::Error::other("PDF 또는 패키지를 선택해 주세요.")); }
        let settings = settings(req,kind);
        let p = match crate::project::prepare_history(s,f) { Ok(p)=>p,Err(e)=>return Ok(e) };
        let mut cache = f.history.lock().unwrap_or_else(|e| e.into_inner());
        let (snap, _) = snapshot(f,&store,&mut cache,&p,VersionKind::Release,req["name"].as_str().unwrap_or(""),req["note"].as_str().unwrap_or(""))?;
        drop(cache);
        let parts = snap.parts.iter().map(|(k,p)| Ok((k.clone(),match p { Part::Bytes(b)=> b.to_vec(), Part::Stored(h)=>store.read_blob(h)? }))).collect::<io::Result<_>>()?;
        let release = Release { output:kind.into(), fonts: Vec::new(), settings:serde_json::to_string(&settings)?, files:BTreeMap::new(),
            engine:env!("CARGO_PKG_VERSION").into(), document_name:s.source_name.clone(),
            seconds:snap.meta.utc_seconds, output_date:crate::textvars::now_iso() };
        let assets = snap.assets.clone();
        pending = Some(snap);
        (release,parts,assets)
    };
    let path = destination(s,req,&release.output,scoped)?;
    if mcp && !scoped { return Err(io::Error::other("프로젝트 안의 출력 위치를 사용해 주세요.")); }
    let private = preview::materialize(f,&store,&assets,parts,release.document_name.as_ref())?;
    let session = preview::open_private(private,fonts,profiles)?;
    let actual_fonts = output_fonts(&session)?;
    let (mut reply, files) = output(&session,&release,path.as_deref(),out,&req["id"])?;
    if let Some(mut snap) = pending {
        release.files = files;
        release.fonts = actual_fonts;
        snap.meta.release = Some(release);
        let _guard = f.history.lock().unwrap_or_else(|e| e.into_inner());
        snap.parents = store.referenced_versions(&snap.meta.document)?.pop().map(|(_,h)|h).into_iter().collect();
        reply["version"] = json!(store.save_with_pages(&snap, |changes| super::placement::fill(s, changes))?);
    } else {
        let mut different = std::collections::BTreeSet::new();
        for key in release.files.keys().chain(files.keys()) {
            if release.files.get(key) != files.get(key) { different.insert(key); }
        }
        reply["identical"] = json!(different.is_empty());
        reply["differentFiles"] = json!(different);
        let mut reasons = Vec::new();
        if !different.is_empty() {
            if different.iter().any(|path| path.starts_with("Links/")) { reasons.push("assets"); }
            if release.engine != env!("CARGO_PKG_VERSION") { reasons.push("engineVersion"); }
            if (!release.fonts.is_empty() && release.fonts != actual_fonts)
                || different.iter().any(|path| path.starts_with("Document fonts/"))
                || reply["result"]["fontsSubstituted"].as_array().is_some_and(|fonts| !fonts.is_empty())
                || reply["result"]["pdf"]["fontsSubstituted"].as_u64().unwrap_or(0) > 0 { reasons.push("fonts"); }
            if different.contains(&folio_package::REPORT_JSON.to_string()) || different.contains(&folio_package::INSTRUCTIONS.to_string()) { reasons.push("packageReport"); }
            if reasons.is_empty() { reasons.push("undetermined"); }
        }
        reply["reasons"] = json!(reasons);
        reply["hashes"] = json!(files);
    }
    Ok(reply)
}

/// Finalize the PDF hash from the same immutable tree that the host is closing.
pub(crate) fn close_release(session: Arc<Session>, fonts: Arc<crate::Fonts>, profiles: Arc<crate::Profiles>, out: crate::Out, id: Value) -> folio_collab::net::host::CloseRelease {
    Box::new(move |store, revision| {
        let f = session.folio.as_ref().ok_or_else(|| io::Error::other("프로젝트 문서를 열어 주세요."))?;
        let tree = store.tree(&revision.tree)?;
        let parts = tree.parts.into_iter().map(|(name, hash)| Ok((name, store.read_blob(&hash)?))).collect::<io::Result<_>>()?;
        let private = preview::materialize(f, store, &tree.assets, parts, session.source_name.as_ref())?;
        let source = preview::open_private(private, &fonts, &profiles)?;
        let mut release = Release {
            output: "pdf".into(), fonts: output_fonts(&source)?, settings: json!({"preset":"x4"}).to_string(), files: BTreeMap::new(),
            engine: env!("CARGO_PKG_VERSION").into(), document_name: session.source_name.clone(),
            seconds: revision.meta.utc_seconds, output_date: crate::textvars::now_iso(),
        };
        release.files = output(&source, &release, None, &out, &id)?.1;
        Ok(release)
    })
}

pub(crate) fn dispatch_release(req: &Value, mcp: bool, context: &Context<'_>) -> bool {
    let cmd = req["cmd"].as_str().unwrap_or_default();
    if !(matches!(cmd,"history.release"|"history.reexport") || matches!(cmd,"export"|"package") && req["createRelease"] == true) { return false; }
    let mut session = context.session.lock().unwrap().clone();
    if let Some(s) = &mut session && !crate::requests::settle_document(context,&req["id"],s) { return true; }
    let (out,fonts,profiles,req) = (context.out.clone(),context.font_pool.clone(),context.profiles.clone(),req.clone());
    std::thread::spawn(move || {
        let result = session.as_deref().ok_or_else(|| io::Error::other("문서를 열어 주세요.")).and_then(|s| run(s,&req,mcp,&fonts,&profiles,&out));
        let mut v = result.unwrap_or_else(|e|json!({"ok":false,"code":"historyRelease","error":e.to_string()}));
        if v.get("ok").is_none() { v["ok"] = true.into(); }
        v["id"] = req["id"].clone();
        crate::send(&out,v,&[]);
    });
    true
}
