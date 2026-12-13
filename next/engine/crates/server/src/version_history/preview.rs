use super::{commands::read_version, store};
use crate::{Session, project::FolioSession, requests::{Context, Request}};
use folio_project::{format, RelPath};
use serde_json::{Value, json};
use std::{fs, io, path::{Path, PathBuf}, sync::{Arc, Mutex}};

#[derive(Default)]
pub(crate) struct Previews {
    token: Option<String>,
    session: Option<Arc<Session>>,
    participant_version: Option<Value>,
}

pub(crate) struct PrivateProject {
    root: PathBuf,
    pub(crate) font_dirs: Vec<PathBuf>,
}

impl Drop for PrivateProject {
    fn drop(&mut self) {
        // Only this private, exclusively created directory is owned by the session.
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn materialize(f: &FolioSession, store: &folio_history::Store, assets: &std::collections::BTreeMap<String, folio_history::Hash>,
    mut parts: std::collections::BTreeMap<String, Vec<u8>>, filename: &std::ffi::OsStr) -> io::Result<(PrivateProject, PathBuf)> {
    if Path::new(filename).file_name() != Some(filename) { return Err(io::Error::other("문서 이름을 확인해 주세요.")); }
    let mut manifest: format::DocManifest = serde_json::from_slice(parts.get(format::MANIFEST_PART)
        .ok_or_else(|| io::Error::other("버전에 문서 정보가 없습니다."))?)?;
    if manifest.id != f.opened.manifest.id { return Err(io::Error::other("버전의 문서 ID가 다릅니다.")); }
    let parent = crate::recovery::user_dir()?.join("history-preview");
    fs::create_dir_all(&parent)?;
    let root = parent.join(folio_project::util::uuid_v4());
    fs::create_dir(&root)?;
    let mut font_dirs = crate::project::project_font_dirs(f);
    font_dirs.extend(crate::document_font_dirs(&f.opened.file));
    let private = PrivateProject { root, font_dirs };
    let mut project = folio_project::manifest::create(&private.root, &f.opened.project.file.name).map_err(io::Error::other)?;
    project.file.id = manifest.project.clone();
    folio_project::manifest::save(&project).map_err(io::Error::other)?;
    for reference in &mut manifest.references {
        let original = reference.path.take();
        reference.hint = None;
        if reference.kind == format::RefKind::Font { continue; }
        let Some(hash) = reference.sha256.as_deref() else { continue; };
        let Some((key, id)) = assets.iter().find(|(_, id)| id.as_str() == hash) else { continue; };
        let ext = original.as_ref().and_then(|p| Path::new(p.as_str()).extension()?.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|c| c.is_ascii_alphanumeric()));
        let mut name = format!("assets/{hash}");
        if let Some(ext) = ext { name.push('.'); name.push_str(ext); }
        let dest = private.root.join(&name);
        if !dest.is_file() {
            fs::create_dir_all(private.root.join("assets"))?;
            fs::write(dest, store.asset(key, id)?)?;
        }
        reference.path = Some(RelPath::parse(&name).map_err(io::Error::other)?);
    }
    parts.insert(format::MANIFEST_PART.into(), serde_json::to_vec(&manifest)?);
    let path = private.root.join(filename);
    format::write_version(fs::File::create_new(&path)?, &parts).map_err(io::Error::other)?;
    Ok((private, path))
}

pub(super) fn load(f: &FolioSession, req: &Value, fonts: &crate::Fonts, profiles: &Arc<crate::Profiles>) -> io::Result<Session> {
    let store = store(f)?;
    let id = read_version(f, &store, req, "version")?;
    let tree = store.tree(&store.version(&id)?.revision.tree)?;
    let name = f.opened.file.file_name().ok_or_else(|| io::Error::other("문서 이름이 없습니다."))?;
    open_private(materialize(f, &store, &tree.assets, store.restore(&id)?, name)?, fonts, profiles)
}

pub(super) fn open_private((private, path): (PrivateProject, PathBuf), fonts: &crate::Fonts, profiles: &Arc<crate::Profiles>) -> io::Result<Session> {
    let opened = folio_project::open::resolve_interactive_from(&path, &path).map_err(io::Error::other)?;
    let preview = FolioSession {
        opened, working: crate::recovery::Working::original(&path)?,
        recovery: Mutex::new(crate::recovery::State::open(None,None)),
        lock: Default::default(), holder: Default::default(), replaced: None,
        history: Default::default(), previews: Default::default(), preview_files: Some(private),
    };
    let mut session = crate::load_with_folio(path.to_str().ok_or_else(|| io::Error::other("문서 경로를 읽을 수 없습니다."))?,
        false, fonts, profiles, &|_, _| {}, Some((preview, false))).map_err(io::Error::other)?;
    session.edit = None;
    Ok(session)
}

pub(crate) fn dispatch_preview(req: &Value, mcp: bool, context: &Context<'_>) -> bool {
    let cmd = req["cmd"].as_str().unwrap_or_default();
    if !matches!(cmd, "history.preview" | "history.closePreview") && req.get("previewSession").is_none() { return false; }
    let reply = |v: Value| {
        let mut v = v;
        v["id"] = req["id"].clone();
        crate::send(context.out, v, &[]);
    };
    let current = context.session.lock().unwrap().clone();
    let Some(f) = current.as_ref().and_then(|s| s.folio.as_ref()) else {
        reply(json!({"ok":false,"error":"프로젝트 문서를 열어 주세요."})); return true;
    };
    let mut previews = f.previews.lock().unwrap();
    if cmd == "history.preview" && req.get("previewSession").is_none() {
        let token = folio_project::util::uuid_v4();
        previews.token = Some(token.clone());
        previews.session = None;
        previews.participant_version = f.opened.project.file.extra.get("collab")
            .is_some_and(|info| info["role"]=="participant").then(||req.clone());
        drop(previews);
        let (req, out, fonts, profiles) = (req.clone(), context.out.clone(), context.font_pool.clone(), context.profiles.clone());
        std::thread::spawn(move || {
            let f = current.as_ref().unwrap().folio.as_ref().unwrap();
            let result = load(f, &req, &fonts, &profiles);
            let mut previews = f.previews.lock().unwrap();
            let mut response = match result {
                Ok(s) if previews.token.as_ref() == Some(&token) => {
                    let response = json!({"ok":true,"previewSession":token,"readOnly":true,"pages":s.summary["pages"],"version":req["version"]});
                    previews.session = Some(Arc::new(s));
                    response
                }
                Ok(_) => json!({"ok":false,"error":"다른 미리보기가 열렸습니다."}),
                Err(e) => json!({"ok":false,"error":e.to_string()}),
            };
            response["id"] = req["id"].clone();
            crate::send(&out, response, &[]);
        });
    } else if previews.token.is_none() || previews.token.as_deref() != req["previewSession"].as_str() {
        reply(json!({"ok":false,"error":"미리보기가 닫혔습니다."}));
    } else if cmd == "history.closePreview" {
        *previews = Previews::default();
        reply(json!({"ok":true}));
    } else if matches!(cmd, "render" | "objectLabels") {
        if let Some(version)=&previews.participant_version {
            if let Err(e)=store(f).and_then(|s| read_version(f,&s,version,"version")) {
                *previews=Previews::default();
                reply(json!({"ok":false,"error":e.to_string()}));
                return true;
            }
        }
        let slot = Arc::new(Mutex::new(previews.session.clone()));
        drop(previews);
        let handler = if cmd == "render" { crate::requests::render } else { crate::requests::inspect };
        handler(&Context { session: &slot, ..*context },
            Request { id: req["id"].clone(), req: req.clone(), mcp, dialog_values: None, dialog_then: None });
    } else {
        reply(json!({"ok":false,"code":"readOnly","error":"버전 미리보기는 읽기 전용입니다."}));
    }
    true
}
