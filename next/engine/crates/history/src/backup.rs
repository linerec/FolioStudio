//! An independent copy of the published revision, its tree and its unique payloads.
//! Store full bytes here so a broken project delta chain can be repaired.
use super::{Hash, Kind, Store, fs, invalid};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Result, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"FHBACK01";

fn archives(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for name in fs::names(dir)? {
        if name.strip_suffix(".fhb").is_some_and(|s| Hash::try_from(s.to_owned()).is_ok()) {
            paths.push(fs::checked(dir, &name)?);
        }
    }
    Ok(paths)
}

impl Store {
    /// The byte limit covers all local milestone copies. Zero disables new copies.
    pub fn with_backup_limit(mut self, bytes: u64) -> Self {
        self.backup_limit = bytes;
        self
    }

    pub(crate) fn backup_published(&self, version: &Hash) {
        if self.backup_limit > 0 && let Err(e) = self.write_backup(version) {
            // The durable project reference already exists. A local backup failure must
            // not trigger a second version or roll back a signed collaboration event.
            eprintln!("버전 기록의 로컬 백업을 저장할 수 없습니다. {e}");
        }
    }

    fn write_backup(&self, version: &Hash) -> Result<()> {
        let dir = fs::checked(&self.user_data, "history-backups")?;
        let _guard = fs::lock(&dir.join("backup.lock"), true)?;
        let target = fs::checked(&dir, &format!("{version}.fhb"))?;
        if target.try_exists()? {
            return Ok(());
        }
        let revision = self.version_raw(version)?.revision;
        let tree = self.tree_raw(&revision.tree)?;
        folio_project::atomic::write_file_checked(&target, &mut |out| {
            out.write_all(MAGIC)?;
            let mut written = MAGIC.len() as u64;
            let mut record = |id: &Hash, kind: Kind, data: Vec<u8>| -> Result<()> {
                let length = data.len() as u64;
                written = written.saturating_add(73).saturating_add(length);
                if written > self.backup_limit {
                    return Err(invalid("이 버전이 로컬 백업 용량 한도를 넘습니다."));
                }
                out.write_all(id.as_str().as_bytes())?;
                out.write_all(&[kind as u8])?;
                out.write_all(&length.to_le_bytes())?;
                out.write_all(&data)
            };
            record(version, Kind::Version, self.object(version, Kind::Version)?.0)?;
            record(&revision.tree, Kind::Tree, self.object(&revision.tree, Kind::Tree)?.0)?;
            let mut seen = BTreeSet::new();
            for h in tree.parts.values() {
                if seen.insert(h) {
                    record(h, Kind::Blob, self.object(h, Kind::Blob)?.0)?;
                }
            }
            for (path, h) in &tree.assets {
                if seen.insert(h) {
                    record(h, Kind::Blob, self.asset_raw(path, h)?)?;
                }
            }
            Ok(())
        }, &mut |tmp| {
            let mut total = tmp.metadata()?.len();
            let mut older = Vec::new();
            for path in archives(&dir)? {
                let meta = path.metadata()?;
                total = total.saturating_add(meta.len());
                older.push((meta.modified()?, path, meta.len()));
            }
            older.sort();
            for (_, path, size) in older {
                if total <= self.backup_limit { break; }
                std::fs::remove_file(path)?;
                total -= size;
            }
            Ok(())
        })
    }

    pub fn repair_from_backups(&self) -> Result<crate::Verification> {
        let dir = fs::checked(&self.user_data, "history-backups")?;
        self.repair(|id, kind| {
            let _guard = fs::lock(&dir.join("backup.lock"), false)?;
            for path in archives(&dir)? {
                if let Ok(Some(bytes)) = find(&path, id, kind, self.object_limit) {
                    return Ok(Some(bytes));
                }
            }
            Ok(None)
        })
    }
}

fn find(path: &Path, id: &Hash, kind: Kind, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut file = File::open(path)?;
    let end = file.metadata()?.len();
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    if &magic != MAGIC { return Err(invalid("로컬 백업을 읽을 수 없습니다.")); }
    while file.stream_position()? < end {
        let mut header = [0; 73];
        file.read_exact(&mut header)?;
        let size = u64::from_le_bytes(header[65..].try_into().unwrap());
        let next = file.stream_position()?.checked_add(size).filter(|&n| n <= end)
            .ok_or_else(|| invalid("로컬 백업 항목이 손상되었습니다."))?;
        if &header[..64] == id.as_str().as_bytes() && header[64] == kind as u8 && size <= limit as u64 {
            let mut data = vec![0; size as usize];
            file.read_exact(&mut data)?;
            if Hash::of(&data) == *id { return Ok(Some(data)); }
        }
        file.seek(SeekFrom::Start(next))?;
    }
    Ok(None)
}
