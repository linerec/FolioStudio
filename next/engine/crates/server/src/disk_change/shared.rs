//! The choice survives a restart. Both inputs are captured before the disk file can be replaced.
use super::archive;
use crate::{
    Session,
    project::{self, FolioSession},
};
use folio_history::{Hash, Metadata, Part, Snapshot, Store, VersionKind};
use folio_project::{atomic, format, hash, paths, util};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
struct Pending {
    base: Option<String>,
    mine: String,
    outside: String,
    version: Hash,
    #[serde(default)]
    publishing: Option<String>,
}

pub(crate) fn pending_file(f: &FolioSession) -> io::Result<PathBuf> {
    let id = hash::sha256_bytes(f.opened.rel.as_str().as_bytes());
    paths::checked_project_path(
        &f.opened.project.root,
        &format!(".folio/collab/external-{id}.json"),
    )
    .map_err(io::Error::other)
}

fn store(f: &FolioSession) -> io::Result<Store> {
    Store::open(&f.opened.project.root, &crate::recovery::user_dir()?)
}

fn load(file: &Path) -> io::Result<Option<Pending>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn save_local(s: &Session, f: &FolioSession, store: &Store, dir: &Path) -> io::Result<String> {
    let tmp = dir.join(format!("{}.stage", util::uuid_v4()));
    let package = project::prepare_package(s, f, &f.opened.file, None, None)
        .map_err(|v| io::Error::other(v.to_string()))?;
    let reply = project::write_prepared(s, f, &tmp, None, &package, false, &mut |_, _| Ok(()));
    if reply["ok"] != true {
        return Err(io::Error::other(reply.to_string()));
    }
    let result = fs::read(&tmp).and_then(|raw| archive::save(store, &raw));
    fs::remove_file(tmp)?;
    result
}

// The exact package is pinned independently of ordinary history retention. Valid ZIP entries
// also form a normal history version for previews and restoration of individual objects.
fn record_outside(f: &FolioSession, store: &Store, bytes: &[u8]) -> io::Result<Hash> {
    let blob = archive::save(store, bytes)?;
    let note = format!("folio:external:{blob}");
    let doc = &f.opened.manifest.id;
    let versions = store.referenced_versions(doc)?;
    for (_, id) in versions.iter().rev() {
        if store.version(id)?.revision.meta.note == note {
            return Ok(id.clone());
        }
    }
    let mut parts = BTreeMap::new();
    if let Ok(mut zip) = zip::ZipArchive::new(io::Cursor::new(bytes)) {
        let mut remaining = 512 * 1024 * 1024u64;
        for i in 0..zip.len() {
            let Ok(mut entry) = zip.by_index(i) else {
                parts.clear();
                break;
            };
            let Ok(name) = entry.name().map(|s| s.into_owned()) else {
                parts.clear();
                break;
            };
            if name.ends_with('/') {
                continue;
            }
            let mut data = vec![];
            if entry.size() > remaining
                || entry
                    .by_ref()
                    .take(remaining + 1)
                    .read_to_end(&mut data)
                    .is_err()
                || data.len() as u64 > remaining
            {
                // The preview is optional. The complete package remains restorable.
                parts.clear();
                break;
            }
            remaining -= data.len() as u64;
            parts.insert(name, Part::Stored(store.archive_blob(&data)?));
        }
    }
    let meta = Metadata {
        document: doc.clone(),
        utc_seconds: util::now_secs(),
        offset_minutes: 0,
        authors: vec![folio_project::lock::user_name()],
        kind: VersionKind::Import,
        name: String::new(),
        note,
        release: None,
        changes: vec![],
    };
    store.save(
        &Snapshot {
            parts,
            assets: BTreeMap::new(),
            fonts: vec![],
            parents: versions
                .last()
                .map(|(_, id)| id.clone())
                .into_iter()
                .collect(),
            meta,
        },
        None,
    )
}

fn lease(f: &FolioSession, file: &Path) -> io::Result<fs::File> {
    let lock = file.with_extension("lock");
    let root = &f.opened.project.root;
    let lock = paths::checked_project_path(
        root,
        &format!(
            ".folio/collab/{}",
            lock.file_name().unwrap().to_string_lossy()
        ),
    )
    .map_err(io::Error::other)?;
    let handle = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    handle.lock()?;
    Ok(handle)
}

pub(crate) fn inspect(
    s: &Session,
    f: &FolioSession,
    base: Option<&str>,
    change: Option<Value>,
) -> io::Result<Option<Value>> {
    let root = &f.opened.project.root;
    if !root.join(".folio/collab").try_exists()? || f.read_only() {
        return Ok(change);
    }
    let file = pending_file(f)?;
    if !file.try_exists()?
        && (change
            .as_ref()
            .and_then(|v| v["diskHash"].as_str())
            .is_none()
            || folio_collab::net::host::history_space(root, &crate::recovery::user_dir()?)?
                .is_none())
    {
        return Ok(change);
    }
    capture(s, f, base, change, &file)
}

pub(super) fn capture(
    s: &Session,
    f: &FolioSession,
    base: Option<&str>,
    change: Option<Value>,
    file: &Path,
) -> io::Result<Option<Value>> {
    let _lease = lease(f, file)?;
    let previous = load(&file)?;
    let actual = match &change {
        Some(v) => v["diskHash"].as_str(),
        None => base,
    };
    let Some(actual) = actual else {
        return Ok(change);
    };
    let pending = match previous {
        Some(p) if p.base.as_deref() == Some(actual) && base == Some(actual) => {
            fs::remove_file(file)?;
            return Ok(None);
        }
        Some(p) if p.publishing.as_deref() == Some(actual) => {
            if base == Some(actual) {
                fs::remove_file(file)?;
                return Ok(None);
            }
            p
        }
        Some(p) if p.outside == actual => p,
        previous => {
            let raw = fs::read(&f.opened.file)?;
            if hash::sha256_bytes(&raw) != actual {
                return Err(io::Error::other("문서가 다시 변경되었습니다."));
            }
            let store = store(f)?;
            let version = record_outside(f, &store, &raw)?;
            let (base, mine) = match previous {
                Some(p) => (p.base, p.mine),
                None => (
                    base.map(str::to_owned),
                    save_local(s, f, &store, file.parent().unwrap())?,
                ),
            };
            let p = Pending {
                base,
                mine,
                outside: actual.into(),
                version,
                publishing: None,
            };
            atomic::write_bytes(&file, &serde_json::to_vec(&p)?)?;
            p
        }
    };
    let mut result = match change {
        Some(v) => v,
        None => {
            super::inspect(&f.opened.file, pending.base.as_deref())?.unwrap_or_else(|| json!({}))
        }
    };
    result["code"] = "documentChangedOnDisk".into();
    result["ok"] = false.into();
    result["diskHash"] = pending.outside.into();
    result["externalVersion"] = json!(pending.version);
    Ok(Some(result))
}

fn new_file(path: &Path, store: &Store, package: &archive::Package) -> io::Result<()> {
    let stage = path.with_extension(format!("{}.stage", util::uuid_v4()));
    atomic::write_file_checked(
        &stage,
        &mut |out| package.write_to(store, out),
        &mut |tmp| package.verify(tmp),
    )?;
    let published = fs::hard_link(&stage, path);
    fs::remove_file(stage)?;
    published
}

fn target(f: &FolioSession, req: &Value) -> io::Result<PathBuf> {
    let root = &f.opened.project.root;
    let path = req["path"].as_str().unwrap_or("");
    let rel = if Path::new(path).is_absolute() {
        paths::relative_to(&root.to_string_lossy(), path)
    } else {
        paths::RelPath::parse(path)
    }
    .map_err(io::Error::other)?;
    if rel.as_str().starts_with('.') || !rel.as_str().to_lowercase().ends_with(".folio") {
        return Err(io::Error::other(
            "프로젝트 안에 새 문서 이름을 지정해 주세요.",
        ));
    }
    paths::checked_project_path(root, rel.as_str()).map_err(io::Error::other)
}

pub(crate) fn archive_reference<'a>(kind: &VersionKind, note: &'a str) -> Option<&'a str> {
    note.strip_prefix("folio:external:")
        .filter(|_| *kind == VersionKind::Import)
}

pub(crate) fn resolve(s: &Session, f: &FolioSession, req: &Value) -> io::Result<Value> {
    project::writable(f).map_err(|r| io::Error::other(r.to_string()))?;
    let store = store(f)?;
    if f.opened
        .project
        .file
        .extra
        .get("collab")
        .is_some_and(|c| c["role"] == "participant")
    {
        return Err(io::Error::other("호스트에서 사용할 수 있습니다."));
    }
    let id = Hash::try_from(req["version"].as_str().unwrap_or("").to_owned())
        .map_err(io::Error::other)?;
    if !store
        .referenced_versions(&f.opened.manifest.id)?
        .iter()
        .any(|(_, h)| *h == id)
    {
        return Err(io::Error::other("이 문서의 버전을 선택해 주세요."));
    }
    let version = store.version(&id)?;
    let meta = &version.revision.meta;
    let raw = archive_reference(&meta.kind, &meta.note)
        .ok_or_else(|| io::Error::other("외부 변경 버전을 선택해 주세요."))?;
    if req["choice"] == "export" {
        let path = target(f, req)?;
        new_file(&path, &store, &archive::Package::open(&store, raw)?)?;
        return Ok(json!({"ok":true,"path":path}));
    }
    let file = pending_file(f)?;
    let _lease = lease(f, &file)?;
    let mut p = load(&file)?
        .filter(|p| p.version == id)
        .ok_or_else(|| io::Error::other("문서가 다시 변경되었습니다."))?;
    if let Some(ref digest) = p.publishing
        && hash::sha256_file(&f.opened.file)?.0 == *digest
    {
        return Ok(json!({"ok":true,"version":id,"diskHash":digest,"reload":true}));
    }
    let expected = p.outside.clone();
    let check = || -> io::Result<()> {
        project::writable(f).map_err(|r| io::Error::other(r.to_string()))?;
        if hash::sha256_file(&f.opened.file)?.0 != expected {
            return Err(io::Error::other("문서가 다시 변경되었습니다."));
        }
        Ok(())
    };
    check()?;
    if req["choice"] == "import" {
        let (manifest, _) = format::read_manifest(&f.opened.file).map_err(io::Error::other)?;
        if manifest.id != f.opened.manifest.id || manifest.project != f.opened.manifest.project {
            return Err(io::Error::other("이 프로젝트의 문서 버전을 선택해 주세요."));
        }
    } else if req["choice"] == "keep" || req["choice"] == "copy" {
        let dir = file.parent().unwrap();
        let base = f.recovery.lock().unwrap().hash.clone();
        let mine = if base == p.base {
            save_local(s, f, &store, dir)?
        } else {
            p.mine.clone()
        };
        if req["choice"] == "copy" {
            let path = target(f, req)?;
            let tmp = dir.join(format!("{}.stage", util::uuid_v4()));
            let (mut manifest, _) =
                format::read_manifest(&f.opened.file).map_err(io::Error::other)?;
            manifest.id = util::uuid_v4();
            let mut action = |name: &str, read: &mut dyn FnMut() -> io::Result<String>| {
                if name == "designmap.xml" {
                    Ok(format::PartAction::Replace(project::copy_designmap(
                        read()?,
                        &manifest.id,
                        &manifest.project,
                    )))
                } else {
                    Ok(format::PartAction::Keep)
                }
            };
            let lines = manifest
                .saved_lines
                .as_ref()
                .map(|p| format::read_part(&f.opened.file, &p.part))
                .transpose()
                .map_err(io::Error::other)?
                .flatten();
            let report = manifest
                .import_report
                .as_ref()
                .map(|p| format::read_part(&f.opened.file, &p.part))
                .transpose()
                .map_err(io::Error::other)?
                .flatten();
            format::write_folio_checked(
                &tmp,
                &f.opened.file,
                &mut action,
                &manifest,
                lines.as_deref(),
                report.as_deref(),
                &[],
                &mut |_| check(),
            )
            .map_err(io::Error::other)?;
            let result = fs::hard_link(&tmp, &path);
            fs::remove_file(tmp)?;
            result?;
        }
        let package = archive::Package::open(&store, &mine)?;
        p.publishing = Some(package.digest.to_string());
        atomic::write_bytes(&file, &serde_json::to_vec(&p)?)?;
        atomic::write_file_checked(
            &f.opened.file,
            &mut |out| package.write_to(&store, out),
            &mut |tmp| {
                package.verify(tmp)?;
                check()
            },
        )?;
    } else {
        return Err(io::Error::other("처리 방법을 선택해 주세요."));
    }
    Ok(json!({"ok":true,"version":id,"diskHash":p.publishing.unwrap_or(expected),"reload":true}))
}

pub(crate) fn finish(f: &FolioSession, id: &Value) -> io::Result<()> {
    let file = pending_file(f)?;
    let _lease = lease(f, &file)?;
    if load(&file)?.is_some_and(|p| json!(p.version) == *id) {
        fs::remove_file(file)?;
    }
    Ok(())
}
