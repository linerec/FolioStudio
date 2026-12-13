//! The host exports only the newly generated participant project. The receiver
//! derives allowed file names from their role and digest inside a private stage.
mod resume;
use super::{connection::Channel, host::missing};
use crate::store::{blobs::Digest, journal::child, participant::ParticipantStore};
use folio_collab_proto::{frame::CHUNK_BYTES, transport::Transport};
use folio_project::{
    format,
    hash::{sha256_bytes, sha256_file},
    manifest,
    util::uuid_v4,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(super) const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 65536;
pub(super) struct Stage(pub PathBuf);
impl Stage {
    pub fn new(parent: &Path) -> io::Result<Self> {
        let dir = parent.join(format!(".folio-transfer-{}", uuid_v4()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    name: String,
    hash: Digest,
    bytes: u64,
}
impl Entry {
    pub(super) fn is_asset(&self, hash: &Digest) -> bool { self.name == format!("assets/{}", hash.as_str()) && self.hash == *hash }
    pub(super) fn is_font(&self)->bool {self.name.starts_with("Document fonts/")}
}
fn valid(name: &str, space: &str, hash: &Digest) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        ["folio.project"] | ["document.folio"] => true,
        ["assets", h] => *h == hash.as_str(),
        ["Document fonts", name] => name
            .rsplit_once('.')
            .is_some_and(|(h, e)| h == hash.as_str() && matches!(e, "ttf" | "otf" | "ttc" | "otc")),
        [".folio", "collab", s, "participant.json"] => *s == space,
        [".folio", "collab", s, "blobs", h] => *s == space && *h == hash.as_str(),
        _ => false,
    }
}
fn secure_path(root: &Path, name: &str) -> io::Result<PathBuf> {
    let mut current = root.to_owned();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        current = child(&current, part, parts.peek().is_some())?;
    }
    Ok(current)
}
pub(super) fn inventory(root: &Path, space: &str) -> io::Result<Vec<Entry>> {
    let (doc, _) = format::read_manifest(&root.join("document.folio")).map_err(io::Error::other)?;
    let mut names = BTreeSet::from([
        "folio.project".to_owned(),
        "document.folio".to_owned(),
        format!(".folio/collab/{space}/participant.json"),
    ]);
    names.extend(
        doc.references
            .iter()
            .filter_map(|r| Some(r.path.as_ref()?.as_str().to_owned())),
    );
    let participant = ParticipantStore::open(root)?.load()?;
    names.extend(
        participant
            .replica
            .base
            .values()
            .map(|k| format!(".folio/collab/{space}/blobs/{}", k.as_str())),
    );
    let mut entries = Vec::new();
    let mut total = 0;
    for name in names {
        let path = secure_path(root, &name)?;
        let (digest, bytes) = sha256_file(&path)?;
        let hash = Digest::try_from(digest).map_err(io::Error::other)?;
        if !valid(&name, space, &hash) || bytes > MAX_FILE || entries.len() >= MAX_ENTRIES {
            return Err(missing());
        }
        total += bytes;
        if total > MAX_TOTAL {
            return Err(missing());
        }
        entries.push(Entry { name, hash, bytes });
    }
    Ok(entries)
}
pub(super) async fn send<T: Transport>(
    c: &mut Channel<T>,
    root: &Path,
    entries: &[Entry],
    read_only: bool,
    reuse: bool,
    permitted: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    permitted()?;
    c.send(&serde_json::to_vec(
        &json!({"ok":true,"count":entries.len(),"readOnly":read_only,"reuse":reuse,
            "totalBytes":entries.iter().map(|e| e.bytes).sum::<u64>()}),
    )?)
    .await?;
    let mut buf = vec![0; CHUNK_BYTES];
    for e in entries {
        permitted()?;
        c.send(&serde_json::to_vec(e)?).await?;
        let mut file = File::open(secure_path(root, &e.name)?)?;
        let count = e.bytes.div_ceil(CHUNK_BYTES as u64) as usize;
        let mut skip = vec![0; count];
        if reuse && !e.is_font() && count > 0 {
            let hashes = e.chunk_hashes(&mut file)?;
            c.send(&serde_json::to_vec(&hashes)?).await?;
            skip = next(c).await?;
            if skip.len() != count || skip.iter().any(|b| *b > 1) { return Err(missing()); }
        }
        for (i, cached) in skip.into_iter().enumerate() {
            let n = e.chunk_len(i);
            if cached == 1 {
                file.seek(SeekFrom::Current(n as i64))?;
                continue;
            }
            file.read_exact(&mut buf[..n])?;
            permitted()?;
            c.send(&buf[..n]).await?;
        }
    }
    permitted()?;
    c.send(b"ready").await
}
async fn next<T: Transport>(c: &mut Channel<T>) -> io::Result<Vec<u8>> {
    tokio::time::timeout(std::time::Duration::from_secs(120), c.receive())
        .await??
        .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}
pub(super) fn parent(root: &Path, space: &str, person: &str) -> io::Result<PathBuf> {
    let sibling = child(root.parent().ok_or_else(missing)?, "Collaboration", true)?;
    let name = root
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or_else(missing)?;
    child(
        &child(&child(&sibling, name, true)?, space, true)?,
        person,
        true,
    )
}
fn identity(root: &Path, space: &str, person: &str) -> io::Result<String> {
    let m = manifest::load(root).map_err(io::Error::other)?;
    let v = m.file.extra.get("collab").ok_or_else(missing)?;
    if v["role"] != "participant" || v["space"] != space || v["person"] != person {
        return Err(missing());
    }
    let document = v["document"].as_str().ok_or_else(missing)?;
    let (file, _) =
        format::read_manifest(&child(root, "document.folio", false)?).map_err(io::Error::other)?;
    if file.id != document || file.project != m.id() {
        return Err(missing());
    }
    Ok(document.into())
}
pub(super) fn enrollment(copy: &Path, space: &str, person: &str) -> Option<PathBuf> {
    let group = copy.ancestors().nth(3)?;
    let directory = group.parent()?;
    if directory.file_name()? != "Collaboration" {
        return None;
    }
    let root = directory.parent()?.join(group.file_name()?);
    installed(&root, copy, space, person).then_some(root)
}
pub(super) fn installed(enrollment: &Path, target: &Path, space: &str, person: &str) -> bool {
    let Ok(document) = identity(target, space, person) else {
        return false;
    };
    let Ok(folder) = parent(enrollment, space, person) else {
        return false;
    };
    target == folder.join(sha256_bytes(document.as_bytes()))
        && fs::symlink_metadata(target).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

pub(super) fn remove_local(enrollment: &Path, active: &Path, space: &str, person: &str, document: &str) -> io::Result<()> {
    let directory = parent(enrollment, space, person)?.canonicalize()?;
    let target = directory.join(sha256_bytes(document.as_bytes()));
    if !target.try_exists()? { return Ok(()); }
    if target == active.canonicalize()? {
        return Err(io::Error::other("다른 문서를 연 후 작업 사본을 삭제하십시오."));
    }
    if target.canonicalize()? != target || !installed(&enrollment.canonicalize()?, &target, space, person) {
        return Err(missing());
    }
    use folio_project::lock::{acquire, Acquired};
    let Acquired::Held { guard: _guard, .. } = acquire(&target, document, "document.folio")? else {
        return Err(io::Error::other("다른 창에서 작업 사본을 사용하고 있습니다."));
    };
    let local = ParticipantStore::open(&target)?.load()?;
    if local.pending().next().is_some() || local.pending_layout().next().is_some() {
        return Err(io::Error::other("전송 대기 중인 변경이 있습니다. 동기화한 후 다시 시도하십시오."));
    }
    let removed = directory.join(format!(".removed-{}", uuid_v4()));
    fs::rename(&target, &removed)?;
    fs::remove_dir_all(removed)
}
#[derive(Clone, Copy)]
pub(in crate::net) enum Replacement<'a> {
    Missing,
    ReadOnly,
    Confirmed(&'a Digest),
    /// A file a pending host change names (8.9 new picture version). The working copy does
    /// not list it yet, so the size comes from the host's announcement.
    Announced(u64),
}

pub(super) async fn receive<T: Transport>(
    c: &mut Channel<T>,
    root: &Path,
    space: &str,
    person: &str,
    document: &str,
    repair: Option<&Digest>,
    replacement: Replacement<'_>,
    progress: impl Fn(u64, u64),
) -> io::Result<(PathBuf, bool)> {
    let changed = matches!(replacement, Replacement::ReadOnly);
    let directory = parent(root, space, person)?;
    let dest = directory.join(sha256_bytes(document.as_bytes()));
    if dest.try_exists()? {
        if !installed(root, &dest, space, person) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if repair.is_none() { return Ok((dest, false)); }
    } else if repair.is_some() {
        return Err(missing());
    }
    let stage = Stage::new(&directory)?;
    let mut cache = if repair.is_none() {
        Some(resume::Cache::open(&directory, &sha256_bytes(document.as_bytes()))?)
    } else { None };
    let reuse = cache.as_ref().is_some_and(resume::Cache::has_chunks);
    let mut req = json!({"cmd":"collab.workingCopy.get","document":document});
    if reuse { req["reuseChunks"] = json!(true); }
    if let Some(hash) = repair { req["assetHash"] = json!(hash); req["ifReadOnly"] = json!(changed); }
    c.send(&serde_json::to_vec(&req)?)
    .await?;
    let reply: Value = serde_json::from_slice(&next(c).await?)?;
    if changed && reply["ok"] == true && reply["keepLocal"] == true { return Ok((dest, false)); }
    if changed && reply["readOnly"] != true { return Err(missing()); }
    let count = reply["count"]
        .as_u64()
        .filter(|n| reply["ok"] == true && if repair.is_some() { *n == 1 } else { (3..=MAX_ENTRIES as u64).contains(n) })
        .ok_or_else(missing)?;
    let mut total = 0;
    let bytes = reply["totalBytes"].as_u64().unwrap_or(0);
    if bytes > MAX_TOTAL || (reply["reuse"] == true && !reuse) { return Err(missing()); }
    let mut completed = 0;
    let mut last_report = std::time::Instant::now();
    progress(0, bytes);
    let mut received = BTreeMap::new();
    for _ in 0..count {
        let e: Entry = serde_json::from_slice(&next(c).await?)?;
        if repair.is_some_and(|hash| !e.is_asset(hash)) || e.bytes > MAX_FILE || !valid(&e.name, space, &e.hash) || received.contains_key(&e.name) {
            return Err(missing());
        }
        total += e.bytes;
        if total > MAX_TOTAL {
            return Err(missing());
        }
        let path = secure_path(&stage.0, &e.name)?;
        let mut f = File::create_new(&path)?;
        let chunks = e.bytes.div_ceil(CHUNK_BYTES as u64) as usize;
        let mut hashes = Vec::new();
        let mut skip = vec![0; chunks];
        if reply["reuse"] == true && !e.is_font() && chunks > 0 {
            hashes = serde_json::from_slice::<Vec<Digest>>(&next(c).await?)?;
            if hashes.len() != chunks { return Err(missing()); }
            for (i, hash) in hashes.iter().enumerate() {
                skip[i] = cache.as_ref().ok_or_else(missing)?.verified(hash, e.chunk_len(i))? as u8;
            }
            c.send(&skip).await?;
        }
        for (i, cached) in skip.into_iter().enumerate() {
            let len = e.chunk_len(i);
            let chunk = if cached == 1 {
                cache.as_ref().ok_or_else(missing)?.read(&hashes[i], len)?
            } else { next(c).await? };
            if chunk.len() != len || hashes.get(i).is_some_and(|h| *h != Digest::of(&chunk)) { return Err(missing()); }
            f.write_all(&chunk)?;
            if cached == 0 && !e.is_font() && let Some(c) = &mut cache { c.put(&chunk)?; }
            completed += len as u64;
            if completed == bytes || last_report.elapsed() >= std::time::Duration::from_millis(100) {
                progress(completed, bytes);
                last_report = std::time::Instant::now();
            }
        }
        f.sync_all()?;
        drop(f);
        if sha256_file(&path)?.0 != e.hash.as_str()
            || e.name.starts_with("Document fonts/")
                && !folio_project::import::shareable_font(&path)
        {
            return Err(missing());
        }
        received.insert(e.name, e.hash);
    }
    if next(c).await? != b"ready" || (reply["totalBytes"].is_u64() && bytes != total) { return Err(missing()); }
    if let Some(hash) = repair {
        let name = format!("assets/{}", hash.as_str());
        if received.get(&name) != Some(hash) || !installed(root, &dest, space, person) { return Err(missing()); }
        let bytes = if let Replacement::Announced(bytes) = replacement {
            bytes
        } else {
            let (m, _) = format::read_manifest(&dest.join("document.folio")).map_err(io::Error::other)?;
            m.references.iter().find(|r| {
                r.path.as_ref().is_some_and(|p| p.as_str() == name) && r.sha256.as_deref() == Some(hash.as_str())
            }).and_then(|r| r.bytes).ok_or_else(missing)?
        };
        let source = secure_path(&stage.0, &name)?;
        let target = secure_path(&dest, &name)?;
        if !matches!(replacement, Replacement::Missing | Replacement::Announced(_)) && target.try_exists()? && sha256_file(&target)?.0 != hash.as_str() {
            let observed = match replacement {
                Replacement::Confirmed(hash) => Some(hash),
                _ => None,
            };
            crate::store::blobs::preserve_then_replace(&dest, &target, observed, || {
                crate::store::blobs::publish_verified(&source, &target, hash, bytes)
            })?;
        } else {
            crate::store::blobs::publish_verified(&source, &target, hash, bytes)?;
        }
        return Ok((dest, true));
    }
    if identity(&stage.0, space, person)? != document {
        return Err(missing());
    }
    let expected: BTreeMap<_, _> = inventory(&stage.0, space)?
        .into_iter()
        .map(|e| (e.name, e.hash))
        .collect();
    if received != expected {
        return Err(missing());
    }
    let mut store = ParticipantStore::open(&stage.0)?;
    let initial = store.load()?;
    store.save(&initial)?;
    fs::rename(&stage.0, &dest)?;
    if let Some(cache) = cache { let _ = cache.clear(); }
    Ok((dest, true))
}
pub(super) fn release_fonts(root: &Path, space: &str, person: &str) -> io::Result<()> {
    let folder = parent(root, space, person)?;
    for entry in fs::read_dir(folder)? {
        let dir = entry?.path();
        if !installed(root, &dir, space, person) {
            continue;
        }
        let (m, _) =
            format::read_manifest(&dir.join("document.folio")).map_err(io::Error::other)?;
        for r in m
            .references
            .iter()
            .filter(|r| r.kind == format::RefKind::Font)
        {
            let (Some(name), Some(h)) = (&r.path, &r.sha256) else {
                continue;
            };
            let hash = Digest::try_from(h.clone()).map_err(io::Error::other)?;
            if !name.as_str().starts_with("Document fonts/") || !valid(name.as_str(), space, &hash)
            {
                continue;
            }
            let path = secure_path(&dir, name.as_str())?;
            if path.try_exists()? && sha256_file(&path)?.0 == *h {
                fs::remove_file(path)?
            }
        }
    }
    Ok(())
}
