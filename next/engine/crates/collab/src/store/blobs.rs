//! Byte storage shared with the version-history adapter. References survive backend changes.
use super::journal::child;
use folio_project::hash::sha256_bytes;
use folio_project::{hash::sha256_file, util::uuid_v4};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(String);

impl Digest {
    pub fn of(bytes: &[u8]) -> Self {
        Self(sha256_bytes(bytes))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Digest {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 64
            && value
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            Ok(Self(value))
        } else {
            Err("invalidSha256")
        }
    }
}
impl From<Digest> for String {
    fn from(value: Digest) -> Self {
        value.0
    }
}

/// A backend publishes immutable bytes before their digest can enter a project record.
pub trait BlobStore {
    fn put(&mut self, bytes: &[u8]) -> io::Result<Digest>;
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>>;
    fn contains_verified(&self, key: &Digest) -> bool {
        self.get(key).is_ok_and(|v| Digest::of(&v) == *key)
    }
}

pub fn verified(store: &dyn BlobStore, key: &Digest) -> io::Result<Vec<u8>> {
    let bytes = store.get(key)?;
    if Digest::of(&bytes) != *key {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "blobHashMismatch",
        ));
    }
    Ok(bytes)
}

pub(crate) struct FileBlobs {
    pub(super) legacy: PathBuf,
    pub(super) history: folio_history::Store,
}
impl BlobStore for FileBlobs {
    fn put(&mut self, bytes: &[u8]) -> io::Result<Digest> {
        Ok(Digest(self.history.archive_collaboration_blob(bytes)?.into()))
    }
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>> {
        let id = folio_history::Hash::try_from(key.0.clone()).map_err(io::Error::other)?;
        match self.history.read_blob(&id) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let bytes = fs::read(child(&self.legacy, key.as_str(), false)?)?;
                if Digest::of(&bytes) != *key {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "blobHashMismatch"));
                }
                self.history.archive_collaboration_blob(&bytes)?;
                Ok(bytes)
            }
            result => result,
        }
    }
}

#[derive(Default)]
pub struct MemoryBlobs(BTreeMap<Digest, Vec<u8>>);

impl BlobStore for MemoryBlobs {
    fn put(&mut self, bytes: &[u8]) -> io::Result<Digest> {
        let key = Digest::of(bytes);
        self.0.entry(key.clone()).or_insert_with(|| bytes.to_vec());
        Ok(key)
    }
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>> {
        self.0
            .get(key)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_bytes_share_storage_and_corrupt_reads_fail() {
        let mut store = MemoryBlobs::default();
        let key = store.put(b"page").unwrap();
        assert_eq!(store.put(b"page").unwrap(), key);
        assert_eq!(store.0.len(), 1);
        assert_eq!(verified(&store, &key).unwrap(), b"page");
        store.0.insert(key.clone(), vec![]);
        assert_eq!(
            verified(&store, &key).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(serde_json::from_str::<Digest>(r#""../bad""#).is_err());
    }
}

/// Preserve the exact file displaced by an explicit recovery. If another writer
/// wins publication, keep both its file and the displaced bytes.
pub(crate) fn preserve_then_replace(
    root: &Path, target: &Path, observed: Option<&Digest>, publish: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let collab = child(&child(root, ".folio", true)?, "collab", true)?;
    let backup = child(&child(&collab, "local-edits", true)?, &uuid_v4(), false)?;
    fs::rename(target, &backup)?;
    let result = (|| {
        if let Some(expected) = observed {
            if sha256_file(&backup)?.0 != expected.as_str() {
                return Err(io::Error::other("확인한 뒤 파일이 변경되었습니다. 다시 검사하십시오."));
            }
        }
        publish()
    })();
    if result.is_err() { let _ = fs::hard_link(&backup, target); }
    result
}

pub(crate) fn publish_verified(
    source: &Path,
    target: &Path,
    hash: &Digest,
    bytes: u64,
) -> io::Result<()> {
    publish_reader(File::open(source)?, target, hash, bytes)
}

pub(crate) fn publish_reader(source: impl Read, target: &Path, hash: &Digest, bytes: u64) -> io::Result<()> {
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::other("invalidAsset"))?;
    let temp = child(dir, &format!(".part-{}", uuid_v4()), false)?;
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        let mut source = source.take(bytes.saturating_add(1));
        if io::copy(&mut source, &mut file)? != bytes {
            return Err(io::Error::other("invalidAsset"));
        }
        file.sync_all()?;
        drop(file);
        if sha256_file(&temp)?.0 != hash.as_str() {
            return Err(io::Error::other("invalidAsset"));
        }
        match fs::hard_link(&temp, target) {
            Ok(()) => Ok(()),
            Err(err)
                if err.kind() == io::ErrorKind::AlreadyExists
                    && sha256_file(target)?.0 == hash.as_str() =>
            {
                Ok(())
            }
            Err(err) => Err(err),
        }
    })();
    let _ = fs::remove_file(&temp);
    result
}
