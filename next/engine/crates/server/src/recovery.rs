//! Idle recovery snapshots use the normal document writer. Only a completed generation is visible.
use crate::{Session, project::FolioSession};
use folio_project::{atomic, hash, lock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod command;
#[cfg(test)]
mod tests;
pub(crate) use command::{discard_current, request};
type Slot = Arc<Mutex<Option<Arc<Session>>>>;

pub(crate) fn user_dir() -> io::Result<PathBuf> {
    std::env::var_os("FOLIO_USER_DATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("사용자 데이터 폴더가 없습니다"))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn directory(root: &Path, project: &str, document: &str) -> io::Result<PathBuf> {
    if !valid_id(project) || !valid_id(document) {
        return Err(io::Error::other("잘못된 문서 ID"));
    }
    Ok(root.join("recovery").join(project).join(document))
}
fn seconds(root: &Path) -> u64 {
    fs::read_to_string(root.join("recovery-interval.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(60)
}
fn generations(dir: &Path) -> io::Result<Vec<u64>> {
    let mut found = Vec::new();
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(found),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Ok(id) = entry.file_name().to_string_lossy().parse::<u64>()
        {
            found.push(id);
        }
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    Ok(found)
}
fn prune(dir: &Path, keep: usize) -> io::Result<()> {
    for n in generations(dir)?.into_iter().skip(keep) {
        fs::remove_dir_all(dir.join(n.to_string()))?;
    }
    Ok(())
}
// On acquiring the document lock, an unfinished generation left by its former owner can be removed.
pub fn clear_abandoned(project: &str, document: &str) {
    let Ok(root) = user_dir() else { return };
    let Ok(dir) = directory(&root, project, document) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(".pending-")
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn store_lock(root: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(root)?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("recovery.lock"))?;
    file.lock()?;
    Ok(file)
}
pub struct State {
    pub(crate) hash: Option<String>,
    pub(crate) bytes: Option<u64>,
    skipped: Option<u64>,
    epoch: u64,
}
impl State {
    pub fn open(hash: Option<String>, bytes: Option<u64>) -> Self {
        Self {
            hash,
            bytes,
            skipped: None,
            epoch: 0,
        }
    }
    pub fn saved(&mut self, f: &FolioSession, (hash, bytes): (String, u64)) -> io::Result<()> {
        self.hash = Some(hash);
        self.bytes = Some(bytes);
        self.epoch += 1;
        let Ok(root) = user_dir() else { return Ok(()) };
        let _guard = store_lock(&root)?;
        prune(
            &directory(&root, f.opened.project.id(), &f.opened.manifest.id)?,
            0,
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    project: String,
    document: String,
    root: PathBuf,
    path: String,
    open_hash: Option<String>,
    revision: u64,
    time: String,
    engine: String,
    write_ms: f64,
}
impl Meta {
    fn original(&self) -> io::Result<PathBuf> {
        folio_project::paths::checked_project_path(&self.root, &self.path)
            .map_err(io::Error::other)?;
        Ok(self.root.join(&self.path))
    }
    fn changed(&self, path: &Path) -> bool {
        hash::sha256_file(path).ok().map(|v| v.0) != self.open_hash
    }
}
pub struct Working {
    pub path: PathBuf,
    _file: fs::File,
}
impl Working {
    pub(crate) fn original(source: &Path) -> io::Result<Self> {
        let root = user_dir().unwrap_or_else(|_| std::env::temp_dir().join("folio-engine"));
        Self::copy(&root, source)
    }
    fn copy(root: &Path, source: &Path) -> io::Result<Self> {
        let dir = root.join("recovery-work");
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.folio", folio_project::util::uuid_v4()));
        let mut opts = fs::File::options();
        opts.create_new(true).read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(0x04000000); // FILE_FLAG_DELETE_ON_CLOSE, including after process death
        }
        let mut work = Self {
            _file: opts.open(&path)?,
            path,
        };
        io::copy(&mut fs::File::open(source)?, &mut work._file)?;
        Ok(work)
    }
}
impl Drop for Working {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn dirty(s: &Session) -> Option<u64> {
    let edit = s.edit.as_ref()?.lock().ok()?;
    let revision = edit.editor.version();
    (revision != edit.saved_rev && edit.editor.preview_label().is_none()).then_some(revision)
}
pub(crate) fn owns(f: &FolioSession) -> bool {
    let guard = f.lock.lock().unwrap();
    guard.as_ref().is_some_and(|g| {
        lock::holder(&f.opened.project.root, &f.opened.manifest.id)
            .is_some_and(|h| h.session == g.info.session)
    })
}

fn snapshot(
    root: &Path,
    slot: &Slot,
    s: &Session,
    f: &Arc<FolioSession>,
    revision: u64,
) -> io::Result<()> {
    let started = Instant::now();
    let dir = directory(root, f.opened.project.id(), &f.opened.manifest.id)?;
    let (epoch, hash) = {
        let state = f.recovery.lock().unwrap();
        (state.epoch, state.hash.clone())
    };
    if !owns(f) {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    let stage = dir.join(format!(".pending-{}", folio_project::util::short_id()));
    fs::create_dir(&stage)?;
    let result = (|| {
        let target = stage.join("document.folio");
        let prepared = crate::project::prepare_package(s, f, &target, None, None).map_err(|e| io::Error::other(e.to_string()))?;
        let reply = crate::project::write_prepared(s, f, &target, None, &prepared, false, &mut |_, _| Ok(()));
        if reply["ok"] != true {
            return Err(io::Error::other("복구본 쓰기 실패"));
        }
        if reply["revision"].as_u64() != Some(revision) {
            return Ok(());
        }
        let meta = Meta {
            project: f.opened.project.id().into(),
            document: f.opened.manifest.id.clone(),
            root: f.opened.project.root.clone(),
            path: f.opened.rel.to_string(),
            open_hash: hash,
            revision,
            time: folio_project::util::now_rfc3339(),
            engine: env!("CARGO_PKG_VERSION").into(),
            write_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
        atomic::write_bytes(&stage.join("meta.json"), &serde_json::to_vec(&meta)?)?;
        let state = f.recovery.lock().unwrap();
        let _guard = store_lock(root)?;
        let current = slot.lock().unwrap();
        if state.epoch != epoch
            || state.skipped == Some(revision)
            || !current
                .as_ref()
                .and_then(|s| s.folio.as_ref())
                .is_some_and(|cur| Arc::ptr_eq(cur, f))
            || dirty(s) != Some(revision)
            || seconds(root) == 0
            || !owns(f)
        {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        let n = now.max(
            generations(&dir)?
                .first()
                .copied()
                .unwrap_or(0)
                .saturating_add(1),
        );
        fs::rename(&stage, dir.join(n.to_string()))?;
        prune(&dir, 2)?;
        drop(current);
        drop(_guard);
        Ok(())
    })();
    let _ = fs::remove_dir_all(stage);
    result
}
mod history_clock;

fn auto_version(slot: &Slot, s: &Session, f: &Arc<FolioSession>, revision: u64) -> bool {
    let Ok(parts) = crate::project::prepare_history(s, f) else { return false };
    if parts.saved_rev != Some(revision) || !owns(f) { return false; }
    let current = slot.lock().unwrap().clone();
    if !current.as_ref().and_then(|s| s.folio.as_ref()).is_some_and(|cur| Arc::ptr_eq(cur, f))
        || dirty(s) != Some(revision)
    { return false; }
    crate::version_history::record(s, f, &parts, folio_history::VersionKind::Auto, "", "")["ok"] == true
}

pub fn start(slot: &Slot) {
    let Ok(root) = user_dir() else { return };
    let slot = Arc::downgrade(slot);
    std::thread::spawn(move || {
        let mut last = None;
        let mut history_clock = None;
        let mut asset_check: Option<(PathBuf, Instant)> = None;
        let mut interval = seconds(&root);
        let mut checked = Instant::now();
        let mut since = Instant::now();
        let mut written = false;
        loop {
            std::thread::sleep(Duration::from_millis(150));
            let Some(slot) = slot.upgrade() else { return };
            if checked.elapsed() >= Duration::from_secs(1) {
                interval = seconds(&root);
                checked = Instant::now();
            }
            let session = slot.lock().unwrap().clone();
            if let Some(f) = session.as_ref().and_then(|s| s.folio.as_ref()) {
                let project = &f.opened.project.root;
                if asset_check.as_ref().is_none_or(|(last, when)| last != project || when.elapsed() >= Duration::from_secs(3600)) {
                    asset_check = Some((project.clone(), Instant::now()));
                    if !f.read_only() && project.join(".folio/collab/active.json").is_file() {
                        let (project, settings) = (project.clone(), root.clone());
                        std::thread::spawn(move || {
                            if let Err(e) = folio_collab::net::host::clean_closed_assets(&project, &settings, folio_project::util::now_secs() as u64) {
                                eprintln!("collaboration asset cleanup: {e}");
                            }
                        });
                    }
                }
            }
            let Some((s, f, rev)) = session
                .as_ref()
                .and_then(|s| Some((s, s.folio.as_ref()?, dirty(s)?)))
            else {
                last = None;
                history_clock = None;
                continue;
            };
            if !f.read_only() {
                let now = Instant::now();
                let doc = Arc::as_ptr(f) as usize;
                let clock = history_clock.get_or_insert_with(|| history_clock::Clock::new(doc, rev, now));
                if clock.due(doc, rev, now) && auto_version(&slot, s, f, rev) {
                    clock.captured();
                }
            }
            if interval == 0 || f.read_only() {
                last = None;
                continue;
            }
            let key = (Arc::as_ptr(f) as usize, rev);
            if last != Some(key) {
                last = Some(key);
                since = Instant::now();
                written = false;
            }
            if !written
                && since.elapsed() >= Duration::from_secs(interval)
                && f.recovery.lock().unwrap().skipped != Some(rev)
            {
                written = snapshot(&root, &slot, s, f, rev).is_ok();
                since = Instant::now();
            }
        }
    });
}
