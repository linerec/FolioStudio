use crate::{Store, fs, invalid, store::scope};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    io::{ErrorKind, Result},
    path::PathBuf,
};

pub(crate) const LIMIT: usize = 1024 * 1024;
impl Store {
    pub(crate) fn shards(&self, area: &str, id: &str) -> Result<Vec<PathBuf>> {
        scope(id)?;
        let dir = format!("{area}/{id}");
        fs::names(&self.path(&dir)?)?
            .into_iter()
            .filter(|n| n.ends_with(".log") && !n.starts_with(".folio-save-"))
            .map(|n| self.path(&format!("{dir}/{n}")))
            .collect()
    }
    pub(crate) fn rows<T: DeserializeOwned + Ord>(
        &self,
        area: &str,
        id: &str,
    ) -> Result<BTreeSet<T>> {
        let mut rows = BTreeSet::new();
        for path in self.shards(area, id)? {
            for line in std::fs::read(path)?
                .split(|b| *b == 10)
                .filter(|l| !l.is_empty())
            {
                rows.insert(serde_json::from_slice(line)?);
            }
        }
        Ok(rows)
    }
    /// Preserve readable references, including objects still in transit, before
    /// moving a damaged shard aside. Repeating either step after a crash is safe.
    pub(crate) fn salvage_refs(&self) -> Result<()> {
        for doc in fs::names(&self.path("refs")?)? {
            for path in self.shards("refs", &doc)? {
                let bytes = std::fs::read(&path)?;
                let mut valid = BTreeSet::new();
                let mut damaged = false;
                for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                    match serde_json::from_slice::<crate::Hash>(line) {
                        Ok(h) => {
                            valid.insert(h);
                        }
                        Err(_) => damaged = true,
                    }
                }
                if !damaged {
                    continue;
                }
                let digest = crate::Hash::of(&bytes);
                for h in &valid {
                    // Never append to the source shard, which may belong to this writer.
                    let recovered = self.path(&format!("refs/{doc}/recovered-{h}.log"))?;
                    let mut line = serde_json::to_vec(h)?;
                    line.push(b'\n');
                    fs::write(&recovered, &line)?;
                }
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| invalid("조각 이름을 읽을 수 없습니다."))?;
                let backup = self.path(&format!("refs/{doc}/{name}.{digest}.damaged"))?;
                if backup.try_exists()? {
                    if std::fs::read(&backup)? != bytes {
                        return Err(invalid("보관한 조각의 내용이 다릅니다."));
                    }
                    std::fs::remove_file(&path)?;
                } else {
                    std::fs::rename(&path, &backup)?;
                }
                fs::sync_dir(path.parent().unwrap())?;
            }
        }
        Ok(())
    }
    pub(crate) fn append<T: Serialize>(&self, area: &str, id: &str, row: &T) -> Result<()> {
        scope(id)?;
        let dir = format!("{area}/{id}");
        let prefix = format!("{}-", self.writer);
        let mut n = fs::names(&self.path(&dir)?)?
            .iter()
            .filter_map(|name| {
                let seq = name.strip_prefix(&prefix)?.strip_suffix(".log")?;
                (seq.len() == 8 && seq.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| seq.parse::<u32>().ok())
                    .flatten()
            })
            .max()
            .unwrap_or(1);
        let mut line = serde_json::to_vec(row)?;
        line.push(10);
        if line.len() > LIMIT {
            return Err(invalid("기록 한 건의 크기 한도를 넘었습니다."));
        }
        loop {
            if n > 99_999_999 {
                return Err(invalid("기록 조각 순번 한도를 넘었습니다."));
            }
            let path = self.path(&format!("{dir}/{prefix}{n:08}.log"))?;
            let mut bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e),
            };
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                return Err(invalid("기록 조각이 잘렸습니다."));
            }
            if bytes.len() + line.len() <= LIMIT {
                bytes.extend(&line);
                return fs::write(&path, &bytes);
            }
            n += 1;
        }
    }
}
