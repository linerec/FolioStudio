//! Check only registered local assets. A missing path is never a deletion instruction.
use super::missing;
use crate::store::{blobs::{BlobStore, Digest, publish_reader}, journal::child};
use folio_project::{
    format::{RefKind, Reference},
    hash::sha256_file,
    paths::checked_project_path,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, PartialEq)]
struct Entry {
    path: String,
    hash: Digest,
    bytes: u64,
    original_name: Option<String>,
}
#[derive(Default)]
pub(in crate::net) struct Monitor {
    pub(super) inspect: std::sync::OnceLock<super::InspectAsset>,
    entries: Mutex<BTreeMap<(String, String), Entry>>,
    deleted: Mutex<BTreeMap<String, Digest>>,
    seen: Mutex<BTreeMap<(String, String), (Digest, String, Option<SystemTime>, u64, Instant)>>,
    absent: Mutex<BTreeMap<(String, String), Digest>>,
    last_conflict_scan: Mutex<Option<Instant>>,
    history: Option<crate::store::blobs::FileBlobs>,
    stopped: AtomicBool,
}
impl Monitor {
    pub fn with_history(history: crate::store::blobs::FileBlobs, deleted: BTreeMap<String, Digest>) -> Self {
        Self {
            history: Some(history),
            deleted: Mutex::new(deleted),
            ..Self::default()
        }
    }
    pub(super) fn with_registered_assets<T>(&self, apply: impl FnOnce(std::collections::BTreeSet<folio_history::Hash>) -> io::Result<T>) -> io::Result<T> {
        let entries = self.entries.lock().map_err(|_| missing())?;
        let keep = entries.values().map(|e| folio_history::Hash::try_from(e.hash.as_str().to_owned()).map_err(io::Error::other))
            .collect::<io::Result<_>>()?;
        apply(keep)
    }
    pub fn set_deleted(&self, document: &str, reference: &str, hash: &Digest, mark: bool,
        persist: impl FnOnce(&BTreeMap<String, Digest>) -> io::Result<()>) -> io::Result<()> {
        let mut deleted = self.deleted.lock().map_err(|_| missing())?;
        let entries = self.entries.lock().map_err(|_| missing())?;
        let entry = entries.get(&(document.into(), reference.into())).filter(|e| &e.hash == hash).ok_or_else(missing)?;
        if (deleted.get(&entry.path) == Some(hash)) == mark { return Ok(()); }
        let mut next = deleted.clone();
        if mark { next.insert(entry.path.clone(), hash.clone()); } else { next.remove(&entry.path); }
        persist(&next)?;
        *deleted = next;
        Ok(())
    }

    // A deletion may be recorded while a direct or relayed asset is still arriving.
    pub fn finish_transfer(&self, receiver: crate::net::assets::Receiver, reference: &mut Reference) -> io::Result<()> {
        let deleted = self.deleted.lock().map_err(|_| missing())?;
        receiver.finish_allowed(reference, |path, digest| {
            !deleted.iter().any(|(name, hash)| hash == digest && folio_project::paths::collision_key(name) == folio_project::paths::collision_key(path))
        })
    }
    pub fn requests(
        &self,
        space: &crate::model::space::Space,
        device: &str,
    ) -> io::Result<Vec<Value>> {
        let device = space.devices.get(device).ok_or_else(missing)?;
        let deleted = self.deleted.lock().map_err(|_| missing())?;
        let entries = self.entries.lock().map_err(|_| missing())?;
        let absent = self.absent.lock().map_err(|_| missing())?;
        Ok(absent
            .iter()
            .filter_map(|(key, hash)| {
                let (doc, id) = key;
                let slot = u64::from_str_radix(id.strip_prefix('r')?, 16).ok()?;
                (device.ids().contains(&slot)
                    && entries.get(key).is_some_and(|e| &e.hash == hash && deleted.get(&e.path) != Some(hash))
                    && !space.visible(&device.person, doc).is_empty())
                .then(|| json!({"document":doc,"reference":id,"hash":hash}))
            })
            .collect())
    }
    pub fn register(&self, document: &str, refs: &[Reference]) -> io::Result<()> {
        let mut entries = self.entries.lock().map_err(|_| missing())?;
        entries.retain(|(doc, _), _| doc != document);
        for r in refs {
            if !matches!(r.kind, RefKind::Link | RefKind::Embedded | RefKind::Preview) {
                continue;
            }
            let (Some(path), Some(hash), Some(bytes)) = (&r.path, &r.sha256, r.bytes) else {
                continue;
            };
            if !path.as_str().starts_with("assets/") {
                continue;
            }
            let Ok(hash) = Digest::try_from(hash.clone()) else {
                continue;
            };
            entries.insert(
                (document.into(), r.id.clone()),
                Entry {
                    path: path.as_str().into(),
                    original_name: r.original_name.as_deref().and_then(|name| name.rsplit(['/', '\\']).next()).filter(|name| !name.is_empty() && !name.chars().any(char::is_control)).map(str::to_owned),
                    hash,
                    bytes,
                },
            );
        }
        self.absent
            .lock()
            .map_err(|_| missing())?
            .retain(|k, h| entries.get(k).is_some_and(|e| e.hash == *h));
        Ok(())
    }
    pub fn recover_version(&self, root: &Path, document: &str, reference: &str, hash: &Digest, observed: &Digest) -> io::Result<()> {
        let deleted = self.deleted.lock().map_err(|_| missing())?;
        let entries = self.entries.lock().map_err(|_| missing())?;
        let entry = entries.get(&(document.into(), reference.into())).filter(|e| &e.hash == hash).ok_or_else(missing)?;
        if deleted.get(&entry.path) == Some(hash) { return Err(missing()); }
        let target = checked_project_path(root, &entry.path).map_err(io::Error::other)?;
        let exact = folio_project::paths::RelPath::parse(&entry.path).map_err(io::Error::other)?.to_native(&root.canonicalize()?);
        if target.canonicalize()? != exact || !fs::symlink_metadata(&target)?.is_file() { return Err(missing()); }
        let actual = sha256_file(&target)?.0;
        if actual == hash.as_str() { return Ok(()); }
        if actual != observed.as_str() { return Err(io::Error::other("확인한 뒤 파일이 변경되었습니다. 다시 검사하십시오.")); }
        let objects = child(&child(&child(root, ".folio", true)?, "collab", true)?, "objects", true)?;
        let backup = child(&objects, hash.as_str(), false)?;
        let mut source: Box<dyn io::Read> = if sha256_file(&backup).is_ok_and(|(h,n)| h == hash.as_str() && n == entry.bytes) {
            Box::new(fs::File::open(backup)?)
        } else {
            let bytes = self.history.as_ref().ok_or_else(missing)?.get(hash)?;
            Box::new(io::Cursor::new(bytes))
        };
        crate::store::blobs::preserve_then_replace(root, &target, Some(observed), || {
            publish_reader(&mut source, &target, hash, entry.bytes)
        })
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
    pub fn spawn(
        self: &Arc<Self>,
        root: PathBuf,
        rt: &tokio::runtime::Handle,
        notify: super::super::participant::Notify,
    ) -> tokio::task::JoinHandle<()> {
        let monitor = Arc::clone(self);
        rt.spawn(async move {
            let mut reported = BTreeMap::new();
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let m = monitor.clone();
                let r = root.clone();
                let Ok(Ok(rows)) =
                    tokio::task::spawn_blocking(move || m.scan(&r, None, true, true)).await
                else {
                    continue;
                };
                for row in rows {
                    let key = (
                        row["document"].clone().to_string(),
                        row.get("reference").unwrap_or(&row["path"]).to_string(),
                    );
                    let previous = reported.insert(key, row["state"].clone());
                    if row["state"] != "intact" && previous.as_ref() != Some(&row["state"]) {
                        notify(json!({"event":"collab.files.changed","file":row}));
                    }
                }
            }
        })
    }
    pub fn scan(
        &self,
        root: &Path,
        reference: Option<&str>,
        restore: bool,
        background: bool,
    ) -> io::Result<Vec<Value>> {
        self.scan_with(
            root,
            reference,
            restore,
            background,
            crate::store::blobs::publish_verified,
        )
    }

    fn scan_with(
        &self,
        root: &Path,
        reference: Option<&str>,
        restore: bool,
        background: bool,
        publish: impl Fn(&Path, &Path, &Digest, u64) -> io::Result<()>,
    ) -> io::Result<Vec<Value>> {
        let entries = self.entries.lock().map_err(|_| missing())?.clone();
        let mut rows = vec![];
        for (key, e) in entries {
            if self.stopped.load(Ordering::Acquire) {
                break;
            }
            if reference.is_some_and(|id| id != key.1) {
                continue;
            }
            let deleted = self.deleted.lock().map_err(|_| missing())?;
            let mut observed_hash = None;
            let mut unreadable = false;
            let state = (|| -> io::Result<Option<&str>> {
                if deleted.get(&e.path) == Some(&e.hash) { return Ok(Some("deletedIntentionally")); }
                let path = checked_project_path(root, &e.path).map_err(io::Error::other)?;
                let exact = folio_project::paths::RelPath::parse(&e.path)
                    .map_err(io::Error::other)?
                    .to_native(&root.canonicalize()?);
                if path.parent().ok_or_else(missing)?.canonicalize()?
                    != exact.parent().ok_or_else(missing)?
                {
                    return Err(missing());
                }
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(m) if online_only(&m) => return Ok(Some("onlineOnly")),
                    Ok(m) if m.is_file() => Some(m),
                    Ok(_) => return Ok(Some("unavailable")),
                    Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                    Err(err) => return Err(err),
                };
                if background && let Some(m) = &metadata {
                    let seen = self.seen.lock().map_err(|_| missing())?;
                    if seen.get(&key).is_some_and(|(hash, path, t, len, when)| {
                        hash == &e.hash
                            && path == &e.path
                            && *t == m.modified().ok()
                            && *len == m.len()
                            && when.elapsed() < Duration::from_secs(86400)
                    }) {
                        return Ok(None);
                    }
                }
                let dir = child(
                    &child(&child(root, ".folio", true)?, "collab", true)?,
                    "objects",
                    true,
                )?;
                let backup = child(&dir, e.hash.as_str(), false)?;
                enum Recovery { Backup, History(Vec<u8>) }
                let recovery = if metadata.is_none() && restore {
                    if sha256_file(&backup).is_ok_and(|(h,n)| h == e.hash.as_str() && n == e.bytes) {
                        Some(Recovery::Backup)
                    } else if let Some(history) = &self.history {
                        match history.get(&e.hash) {
                            Ok(bytes) => Some(Recovery::History(bytes)),
                            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                            Err(e) => return Err(e),
                        }
                    } else { None }
                } else {
                    None
                };
                let state = match &metadata {
                    None if recovery.is_some() => {
                        // Check current registration again immediately before publishing.
                        let entries = self.entries.lock().map_err(|_| missing())?;
                        if entries.get(&key) != Some(&e) || self.stopped.load(Ordering::Acquire) {
                            return Ok(None);
                        }
                        match recovery.ok_or_else(missing)? {
                            Recovery::Backup => publish(&backup, &path, &e.hash, e.bytes)?,
                            Recovery::History(bytes) => publish_reader(bytes.as_slice(), &path, &e.hash, e.bytes)?,
                        }
                        "restored"
                    }
                    None => "missing",
                    Some(_) => {
                        let (digest, len) = sha256_file(&path)?;
                        if len != e.bytes || digest != e.hash.as_str() {
                            observed_hash = Some(digest);
                            if let Some(inspect) = self.inspect.get() {
                                let facts = inspect(&path, None);
                                unreadable = facts["warnings"].as_array().is_some_and(|warnings| warnings.iter().any(|w| w["code"] == "unreadableAsset"));
                            }
                            "changed"
                        } else {
                        let entries = self.entries.lock().map_err(|_| missing())?;
                        if entries.get(&key) != Some(&e) { return Ok(None); }
                        if !backup.exists() {
                            publish(&path, &backup, &e.hash, e.bytes)?
                        }
                        "intact"
                        }
                    }
                };
                if let Some(m) = metadata {
                    self.seen.lock().map_err(|_| missing())?.insert(
                        key.clone(),
                        (
                            e.hash.clone(),
                            e.path.clone(),
                            m.modified().ok(),
                            m.len(),
                            Instant::now(),
                        ),
                    );
                }
                Ok(Some(state))
            })();
            let state = match state {
                Ok(Some(s)) => s,
                Ok(None) => continue,
                Err(e) if e.kind() == io::ErrorKind::StorageFull => "diskFull",
                Err(_) => "unavailable",
            };
            let mut absent = self.absent.lock().map_err(|_| missing())?;
            if state == "missing" {
                absent.insert(key.clone(), e.hash.clone());
            } else {
                absent.remove(&key);
            }
            rows.push(json!({"document":key.0,"reference":key.1,"path":e.path,"state":state,"hash":e.hash,"originalName":e.original_name,"observedHash":observed_hash,"unreadable":unreadable}));
        }
        if reference.is_none() {
            let mut last = self.last_conflict_scan.lock().map_err(|_| missing())?;
            if !background || last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                *last = Some(Instant::now());
                drop(last);
                for copy in folio_project::conflicts::scan(root) {
                    rows.push(json!({"state":"syncConflictCopy", "path":copy.path, "original":copy.original, "kind":copy.kind}));
                }
            }
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_full_retries_verified_restore() -> io::Result<()> {
        let base = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(folio_project::util::uuid_v4());
        fs::create_dir_all(&dir)?;
        let root = dir.as_path();
        folio_project::manifest::create(root, "June").map_err(io::Error::other)?;
        let assets = child(root, "assets", true)?;
        let path = assets.join("advert.pdf");
        let data = b"verified advertisement";
        let hash = Digest::of(data);
        let monitor = Monitor::default();
        monitor.entries.lock().unwrap().insert(
            ("issue".into(), "r1".into()),
            Entry {
                path: "assets/advert.pdf".into(),
                hash: hash.clone(),
                bytes: data.len() as u64,
                original_name: None,
            },
        );
        fs::write(&path, data)?;
        assert_eq!(
            monitor.scan(root, Some("r1"), true, false)?[0]["state"],
            "intact"
        );
        fs::write(&path, b"damaged")?;
        assert!(monitor.recover_version(root, "issue", "r1", &hash, &Digest::of(b"stale")).is_err());
        assert_eq!(fs::read(&path)?, b"damaged");
        monitor.recover_version(root, "issue", "r1", &hash, &Digest::of(b"damaged"))?;
        assert_eq!(fs::read(&path)?, data);
        assert!(fs::read_dir(root.join(".folio/collab/local-edits"))?.flatten().any(|e| fs::read(e.path()).is_ok_and(|b| b == b"damaged")));
        fs::remove_file(&path)?;
        assert!(monitor.set_deleted("issue", "r1", &Digest::of(b"stale"), true, |_| Ok(())).is_err());
        assert!(monitor.set_deleted("issue", "r1", &hash, true, |_| Err(io::ErrorKind::StorageFull.into())).is_err());
        let mut saved = BTreeMap::new();
        monitor.set_deleted("issue", "r1", &hash, true, |next| { saved = next.clone(); Ok(()) })?;
        let restarted = Monitor { deleted: Mutex::new(saved), ..Monitor::default() };
        *restarted.entries.lock().unwrap() = monitor.entries.lock().unwrap().clone();
        for background in [true, false] {
            assert_eq!(restarted.scan(root, Some("r1"), true, background)?[0]["state"], "deletedIntentionally");
            assert!(!path.exists());
        }
        monitor.set_deleted("issue", "r1", &hash, false, |next| { assert!(next.is_empty()); Ok(()) })?;
        let rows = monitor.scan_with(root, Some("r1"), true, true, |_, _, _, _| {
            Err(io::ErrorKind::StorageFull.into())
        })?;
        assert_eq!(rows[0]["state"], "diskFull");
        assert!(!path.exists());
        assert_eq!(
            monitor.scan(root, Some("r1"), true, true)?[0]["state"],
            "restored"
        );
        assert_eq!(fs::read(path)?, data);
        fs::remove_dir_all(root)
    }
}

#[cfg(windows)]
pub(super) fn online_only(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & (0x1000 | 0x00040000 | 0x00400000) != 0
}
#[cfg(not(windows))]
pub(super) fn online_only(_: &fs::Metadata) -> bool {
    false
}
