use super::{FolioSession, Hash, Store, format};
use folio_history::Tree;
use folio_project::{RelPath, paths::checked_project_path};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::{self, Write}, path::Path};

pub(super) fn publish(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let tmp = path.with_file_name(format!(".{}.tmp",folio_project::util::uuid_v4()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        // Publish only a complete file, even when another request picked the same name.
        fs::hard_link(&tmp,path)
    })();
    let _ = fs::remove_file(tmp);
    result
}

pub(super) fn restore_assets(f: &FolioSession, store: &Store, tree: &Tree, manifest: &mut format::DocManifest) -> io::Result<BTreeMap<String,RelPath>> {
    let root = &f.opened.project.root;
    let mut paths = BTreeMap::new();
    for (key,hash) in &tree.assets {
        let matching = manifest.references.iter().find(|r| r.sha256.as_deref() == Some(hash.as_str()));
        let old = matching.and_then(|r| r.path.as_ref());
        let matches = |path: &Path| folio_project::hash::sha256_file(path).is_ok_and(|(h,_)|h == hash.as_str());
        let existing = old.filter(|r| checked_project_path(root,r.as_str()).is_ok_and(|p| matches(&p)));
        let path = if let Some(existing) = existing { existing.clone() } else {
            let assets = checked_project_path(root,"assets").map_err(io::Error::other)?;
            fs::create_dir_all(assets)?;
            let ext = old.and_then(|p|Path::new(p.as_str()).extension()?.to_str()).filter(|s| s.len()<=16 && s.bytes().all(|b|b.is_ascii_alphanumeric()));
            let fallback = format!("assets/history-{}{}",hash.as_str(),ext.map(|s|format!(".{s}")).unwrap_or_default());
            let original = old.filter(|r| r.as_str().starts_with("assets/") && checked_project_path(root,r.as_str()).is_ok_and(|p| !p.exists()));
            let path = RelPath::parse(original.map_or(fallback.as_str(),RelPath::as_str)).map_err(io::Error::other)?;
            let target = checked_project_path(root,path.as_str()).map_err(io::Error::other)?;
            if !matches(&target) {
                let bytes = store.asset(key,hash)?;
                if let Err(e) = publish(&target,|out|out.write_all(&bytes)) && !matches(&target) { return Err(e); }
            }
            path
        };
        for r in &mut manifest.references {
            if r.sha256.as_deref() == Some(hash.as_str()) { r.path = Some(path.clone()); }
        }
        for pin in &mut manifest.pins {
            if pin.sha256 == hash.as_str() { pin.path = path.clone(); }
        }
        paths.insert(key.clone(),path);
    }
    Ok(paths)
}

pub(super) fn save(f: &FolioSession, store: &Store, version: &Hash, req: &Value) -> io::Result<Value> {
    let revision = store.version(version)?.revision;
    let mut parts = store.restore(version)?;
    let mut manifest: format::DocManifest = serde_json::from_slice(parts.get(format::MANIFEST_PART).ok_or_else(|| io::Error::other("버전에 문서 정보가 없습니다."))?)?;
    let root = &f.opened.project.root;
    let stamp = folio_text::iso_from_unix(revision.meta.utc_seconds,i64::from(revision.meta.offset_minutes));
    let stem = f.opened.file.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{stem} ({}).folio",stamp.get(..19).unwrap_or(&stamp).replace('T'," ").replace(':',"-"));
    let default = folio_project::paths::relative_to_root(root,&f.opened.file.with_file_name(name)).map_err(io::Error::other)?;
    let relative = RelPath::parse(req["path"].as_str().unwrap_or(default.as_str())).map_err(io::Error::other)?;
    if relative.names().any(|n| n.starts_with('.')) || !Path::new(relative.as_str()).extension().is_some_and(|e|e.eq_ignore_ascii_case("folio")) {
        return Err(io::Error::other("프로젝트 안의 문서 이름을 입력해 주세요."));
    }
    let dest = checked_project_path(root,relative.as_str()).map_err(io::Error::other)?;
    if dest.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists,"같은 이름의 문서가 있습니다.")); }
    restore_assets(f,store,&store.tree(&revision.tree)?,&mut manifest)?;
    manifest.id = folio_project::util::uuid_v4();
    manifest.project = f.opened.project.id().into();
    manifest.created = crate::textvars::now_iso();
    manifest.saved = manifest.created.clone();
    let designmap = String::from_utf8(parts.remove("designmap.xml").ok_or_else(||io::Error::other("문서 구조를 찾을 수 없습니다."))?).map_err(io::Error::other)?;
    parts.insert("designmap.xml".into(),crate::project::copy_designmap(designmap,&manifest.id,&manifest.project).into_bytes());
    parts.insert(format::MANIFEST_PART.into(),serde_json::to_vec(&manifest)?);
    publish(&dest,|file|format::write_version(file,&parts).map(|_|()).map_err(io::Error::other))?;
    Ok(json!({"path":relative,"document":manifest.id,"version":version}))
}
