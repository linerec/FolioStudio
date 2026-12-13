//! Durable host state. The caller holds the project writer lock throughout a session.
use super::blobs::Digest;
use folio_project::atomic::write_bytes;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u8,
    checksum: Digest,
    payload: String,
}
pub(super) fn encode<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    let payload = serde_json::to_string(value)?;
    Ok(serde_json::to_vec(&Envelope {
        version: 1,
        checksum: Digest::of(payload.as_bytes()),
        payload,
    })?)
}
pub(crate) fn decode<T: DeserializeOwned>(data: &[u8]) -> io::Result<T> {
    let e: Envelope = serde_json::from_slice(data)?;
    if e.version != 1 || e.checksum != Digest::of(e.payload.as_bytes()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalidCollaborationRecord",
        ));
    }
    Ok(serde_json::from_str(&e.payload)?)
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalidStorageLocation")
}

/// Components are constructed locally. Reject symlinks/junctions even if the target is inside.
pub(crate) fn child(root: &Path, name: &str, dir: bool) -> io::Result<PathBuf> {
    if folio_project::paths::check_name(name).is_err() || name == "." || name == ".." {
        return Err(invalid());
    }
    let path = root.join(name);
    if dir {
        match fs::create_dir(&path) {
            Ok(()) => sync_dir(root)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(m)
            if m.file_type().is_symlink()
                || dir != m.is_dir()
                || path.canonicalize()?.parent() != Some(root.canonicalize()?.as_path()) =>
        {
            Err(invalid())
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(path),
    }
}
#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}
#[cfg(not(unix))]
fn sync_dir(_: &Path) -> io::Result<()> {
    Ok(())
}
pub(super) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_bytes(path, bytes)?;
    sync_dir(path.parent().ok_or_else(invalid)?)
}
pub(crate) fn immutable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::read(path) {
        Ok(old) if old == bytes => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "recordIdAlreadyUsed",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => write(path, bytes),
        Err(e) => Err(e),
    }
}

#[derive(Serialize, Deserialize)]
struct Prepared<T> {
    document: Digest,
    host: String,
    revision: u64,
    watermark: u64,
    #[serde(default)]
    single: bool,
    state: T,
}
pub struct Journal {
    root: PathBuf,
    backup: PathBuf,
    pub(crate) history: folio_history::Store,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Current,
    Previous,
    Backup,
}
impl Journal {
    /// Read the last durable record of each other host space in this project.
    pub(crate) fn visit_other_spaces<T: DeserializeOwned>(&self, mut visit: impl FnMut(T) -> io::Result<()>) -> io::Result<()> {
        let parent = self.root.parent().ok_or_else(invalid)?;
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() != 26 || !name.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
                || entry.path() == self.root { continue }
            let dir = child(parent, name, true)?;
            let record = child(&dir, "state.json", false)?;
            visit(decode(&fs::read(record)?)?)?;
        }
        Ok(())
    }
    /// Both roots are chosen by the host, never by a received message.
    pub fn open(project: &Path, user_data: &Path, space: &str) -> io::Result<Self> {
        let p = folio_project::manifest::load(project).map_err(io::Error::other)?;
        let internal = child(project, ".folio", true)?;
        let collab = child(&internal, "collab", true)?;
        if space.is_empty()
            || space.len() > 100
            || !space
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(invalid());
        }
        let root = child(&collab, space, true)?;
        for name in ["inbox", "chat", "states"] {
            child(&root, name, true)?;
        }
        fs::create_dir_all(user_data)?;
        let backups = child(user_data, "collab-backup", true)?;
        let project_backup = child(&backups, Digest::of(p.id().as_bytes()).as_str(), true)?;
        let backup = child(&project_backup, space, true)?;
        Ok(Self { root, backup, history: folio_history::Store::open(project, user_data)? })
    }
    pub(crate) fn late_dir(&self, name: &str) -> io::Result<PathBuf> {
        child(&child(&self.root, "late-review", true)?, name, true)
    }
    pub(crate) fn keep_late(&self, key: &Digest, entry: &super::state::InboxEntry) -> io::Result<()> {
        let dir = child(&self.root, "late", true)?;
        immutable(&child(&dir, key.as_str(), false)?, &encode(entry)?)
    }
    /// Every kept late change, in file name order.
    pub(crate) fn late_entries(&self) -> io::Result<Vec<super::state::InboxEntry>> {
        if self.late_count()? == 0 {
            return Ok(Vec::new());
        }
        let dir = child(&self.root, "late", true)?;
        let mut names: Vec<String> = fs::read_dir(&dir)?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect();
        names.sort();
        names
            .iter()
            .map(|name| decode(&fs::read(child(&dir, name, false)?)?))
            .collect()
    }
    /// Asset files kept for late changes, named by their SHA-256 (`late/assets/<sha256>`).
    pub(crate) fn late_assets(&self) -> io::Result<PathBuf> {
        child(&child(&self.root, "late", true)?, "assets", true)
    }
    /// Count and total size of the kept late asset files.
    pub(crate) fn late_asset_usage(&self) -> io::Result<(usize, u64)> {
        match fs::symlink_metadata(self.root.join("late").join("assets")) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((0, 0)),
            Err(e) => return Err(e),
        }
        let dir = self.late_assets()?;
        let mut usage = (0, 0);
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if Digest::try_from(entry.file_name().to_string_lossy().into_owned()).is_ok() {
                usage.0 += 1;
                usage.1 += entry.metadata()?.len();
            }
        }
        Ok(usage)
    }
    pub(crate) fn late_count(&self) -> io::Result<usize> {
        match fs::symlink_metadata(self.root.join("late")) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let dir = child(&self.root, "late", true)?;
        let mut count = 0;
        for entry in fs::read_dir(&dir)? {
            let name = entry?.file_name();
            if let Some(key) = name.to_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
                child(&dir, key, false)?;
                count += 1;
            }
        }
        Ok(count)
    }
    fn file(&self, name: &str) -> io::Result<PathBuf> {
        child(&self.root, name, false)
    }
    fn copy_path(&self, device: &str, document: &str, copy: &str) -> io::Result<PathBuf> {
        let id = Digest::of(&serde_json::to_vec(&(device, document, copy))?);
        child(&child(&self.root, "copies", true)?, id.as_str(), false)
    }
    pub(crate) fn remember_copy(&self, device: &str, document: &str, copy: &str,
        replica: &crate::model::replica::Replica) -> io::Result<()> {
        immutable(&self.copy_path(device, document, copy)?, &encode(replica)?)
    }
    pub(crate) fn copy_basis(&self, device: &str, document: &str, copy: &str)
        -> io::Result<crate::model::replica::Replica> {
        decode(&fs::read(self.copy_path(device, document, copy)?)?)
    }
    pub fn save<T: Serialize>(&mut self, host: &str, seq: u64, value: &T) -> io::Result<()> {
        let data = encode(value)?;
        let states = child(&self.root, "states", true)?;
        let immutable_name = format!("{}-{seq:020}.json", Digest::of(host.as_bytes()).as_str());
        immutable(&child(&states, &immutable_name, false)?, &data)?;
        let current = self.file("state.json")?;
        match fs::read(&current) {
            Ok(old) if old != data && decode::<serde_json::Value>(&old).is_ok() => {
                write(&self.file("state.json.prev")?, &old)?
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        write(&current, &data)?;
        write(&child(&self.backup, "state.json", false)?, &data)
    }
    /// This independent copy stays on the host when the project directory is restored.
    pub(crate) fn host_checkpoint<T: DeserializeOwned>(&self) -> io::Result<Option<T>> {
        match fs::read(child(&self.backup, "state.json", false)?) {
            Ok(bytes) => decode(&bytes).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn recovery<T: DeserializeOwned + Default>(&self) -> io::Result<T> {
        match fs::read(child(&self.backup, "received-again.json", false)?) {
            Ok(bytes) => decode(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn save_recovery<T: Serialize>(&self, value: &T) -> io::Result<()> {
        write(&child(&self.backup, "received-again.json", false)?, &encode(value)?)
    }
    pub fn load<T: DeserializeOwned>(&self) -> io::Result<(T, Source)> {
        let mut error = io::Error::from(io::ErrorKind::NotFound);
        for (path, source) in [
            (self.file("state.json")?, Source::Current),
            (self.file("state.json.prev")?, Source::Previous),
            (child(&self.backup, "state.json", false)?, Source::Backup),
        ] {
            match fs::read(path).and_then(|d| decode(&d)) {
                Ok(state) => return Ok((state, source)),
                Err(e) => error = e,
            }
        }
        Err(error)
    }
    /// The engine may acknowledge only after this returns.
    pub fn enqueue<T: Serialize>(&mut self, seq: u64, value: &T) -> io::Result<()> {
        let dir = child(&self.root, "inbox", true)?;
        immutable(
            &child(&dir, &format!("{seq:020}.json"), false)?,
            &encode(value)?,
        )
    }
    pub fn replay<T: DeserializeOwned>(
        &self,
        mut apply: impl FnMut(u64, T) -> io::Result<()>,
    ) -> io::Result<()> {
        let dir = child(&self.root, "inbox", true)?;
        for seq in sequences(&dir)? {
            let path = child(&dir, &format!("{seq:020}.json"), false)?;
            apply(seq, decode(&fs::read(path)?)?)?;
        }
        Ok(())
    }
    /// A complete document save and its matching state checkpoint must succeed before cleanup.
    pub fn checkpoint<T: Serialize>(
        &mut self,
        host: &str,
        seq: u64,
        state: &T,
        save_document: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.checkpoint_revision(host, seq, seq, state, save_document)
    }
    pub(crate) fn checkpoint_revision<T: Serialize>(
        &mut self,
        host: &str,
        revision: u64,
        seq: u64,
        state: &T,
        save_document: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        save_document()?;
        self.save(host, revision, state)?;
        let dir = child(&self.root, "inbox", true)?;
        for n in sequences(&dir)?.into_iter().take_while(|&n| n <= seq) {
            fs::remove_file(child(&dir, &format!("{n:020}.json"), false)?)?;
        }
        sync_dir(&dir)
    }
    /// A session may have several documents open over time. An ACK for one
    /// entry must never prune an older entry belonging to another document.
    pub(crate) fn finish_entry<T: Serialize>(
        &mut self,
        host: &str,
        revision: u64,
        seq: u64,
        state: &T,
    ) -> io::Result<()> {
        self.save(host, revision, state)?;
        let dir = child(&self.root, "inbox", true)?;
        match fs::remove_file(child(&dir, &format!("{seq:020}.json"), false)?) {
            Ok(()) => sync_dir(&dir),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn commit_entry<T: Serialize>(
        &mut self,
        host: &str,
        revision: u64,
        seq: u64,
        document: &Digest,
        state: &T,
        save: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self.file("prepared.json")?;
        let prepared = Prepared {
            document: document.clone(),
            host: host.into(),
            revision,
            watermark: seq,
            single: true,
            state,
        };
        immutable(&path, &encode(&prepared)?)?;
        save()?;
        self.finish_entry(host, revision, seq, state)?;
        fs::remove_file(path)?;
        sync_dir(&self.root)
    }
    pub(crate) fn commit_document<T: Serialize>(
        &mut self,
        host: &str,
        revision: u64,
        watermark: u64,
        document: &Digest,
        state: &T,
        save: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self.file("prepared.json")?;
        let record = Prepared {
            document: document.clone(),
            host: host.into(),
            revision,
            watermark,
            single: false,
            state,
        };
        immutable(&path, &encode(&record)?)?;
        self.checkpoint_revision(host, revision, watermark, state, save)?;
        fs::remove_file(path)?;
        sync_dir(&self.root)
    }
    pub(crate) fn prepared<T: DeserializeOwned>(&self) -> io::Result<Option<(T, Digest)>> {
        match fs::read(self.file("prepared.json")?) {
            Ok(bytes) => {
                let p = decode::<Prepared<T>>(&bytes)?;
                Ok(Some((p.state, p.document)))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn blobs(&self) -> io::Result<super::blobs::FileBlobs> {
        Ok(super::blobs::FileBlobs {
            legacy: child(&self.root, "objects", true)?,
            history: self.history.clone(),
        })
    }

    /// Compare with the document actually reopened before replaying the inbox.
    pub fn recover_document<T: Serialize + DeserializeOwned>(
        &mut self,
        document: &Digest,
    ) -> io::Result<(T, Source)> {
        let path = self.file("prepared.json")?;
        match fs::read(&path) {
            Ok(bytes) => {
                let p: Prepared<T> = decode(&bytes)?;
                if p.document == *document && p.single {
                    self.finish_entry(&p.host, p.revision, p.watermark, &p.state)?;
                } else if p.document == *document {
                    self.checkpoint_revision(
                        &p.host,
                        p.revision,
                        p.watermark,
                        &p.state,
                        || Ok(()),
                    )?;
                }
                fs::remove_file(path)?;
                sync_dir(&self.root)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        self.load()
    }
    pub fn append_chat<T: Serialize>(&mut self, room: &str, seq: u64, event: &T) -> io::Result<()> {
        let chat = child(&self.root, "chat", true)?;
        let room = child(&chat, Digest::of(room.as_bytes()).as_str(), true)?;
        immutable(
            &child(&room, &format!("{seq:020}.json"), false)?,
            &encode(event)?,
        )
    }
    pub fn read_chat<T: DeserializeOwned>(&self, room: &str) -> io::Result<Vec<T>> {
        let chat = child(&self.root, "chat", true)?;
        let dir = child(&chat, Digest::of(room.as_bytes()).as_str(), true)?;
        sequences(&dir)?
            .into_iter()
            .map(|seq| decode(&fs::read(child(&dir, &format!("{seq:020}.json"), false)?)?))
            .collect()
    }
}
fn sequences(dir: &Path) -> io::Result<Vec<u64>> {
    let mut numbers = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let name = name.to_str().ok_or_else(invalid)?;
        if name.starts_with(folio_project::atomic::TEMP_PREFIX) {
            continue;
        }
        let number = name
            .strip_suffix(".json")
            .filter(|n| n.len() == 20 && n.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(invalid)?;
        numbers.push(number.parse().map_err(io::Error::other)?);
    }
    numbers.sort_unstable();
    Ok(numbers)
}
