//! Reclaim only verified asset copies. History versions, events and collaboration pins
//! remain roots even if the same bytes also exist in the asset recovery directory.
use crate::{Hash, Kind, Payload, Store, fs, invalid};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Error, ErrorKind, Result},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub enum AssetSweep<'a> {
    Preview,
    Confirm(&'a str),
    Expired,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCleanup {
    pub count: usize,
    pub bytes: u64,
    pub token: String,
    pub reclaimed_bytes: u64,
    pub total_reclaimed_bytes: u64,
}
#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq, Serialize, Deserialize)]
enum Copy {
    Archive,
    Recovery,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    hash: Hash,
    copy: Copy,
    bytes: u64,
    time: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    pending: Vec<Receipt>,
    removed: Vec<Receipt>,
}

#[derive(Default, Serialize, Deserialize)]
struct Schedule {
    spaces: BTreeSet<String>,
    deadlines: BTreeMap<Hash, i64>,
}
fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match std::fs::read(path) {
        Ok(b) => Ok(serde_json::from_slice(&b)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}

fn manifest_roots(dir: &Path, keep: &mut BTreeSet<Hash>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name() == ".folio" || entry.file_name() == ".git" {
            continue;
        }
        let typ = entry.file_type()?;
        if fs::link_or_junction(&path.symlink_metadata()?) {
            if typ.is_dir()
                || path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("folio"))
            {
                return Err(invalid("문서 위치를 확인한 뒤 자산을 정리하십시오."));
            }
            continue;
        }
        if typ.is_dir() {
            manifest_roots(&path, keep)?;
        } else if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("folio"))
        {
            if !typ.is_file() {
                return Err(invalid("문서 위치를 확인한 뒤 자산을 정리하십시오."));
            }
            let (m, _) = folio_project::format::read_manifest(&path).map_err(Error::other)?;
            for h in m
                .references
                .into_iter()
                .filter_map(|r| r.sha256)
                .chain(m.pins.into_iter().map(|p| p.sha256))
            {
                keep.insert(Hash::try_from(h).map_err(invalid)?);
            }
        }
    }
    Ok(())
}

impl Store {
    pub fn archive_asset(&self, bytes: &[u8]) -> Result<Hash> {
        let _lock = self.guard(true)?;
        let h = self.put(Kind::Blob, bytes, None)?;
        self.mark_asset(&h)?;
        Ok(h)
    }
    fn mark_asset(&self, h: &Hash) -> Result<()> {
        let p = self.path(&format!("asset-archive/{h}"))?;
        if !p.try_exists()? {
            fs::write(&p, &[])?;
        }
        Ok(())
    }
    pub fn mark_archived_asset(&self, h: &Hash) -> Result<bool> {
        let _lock = self.guard(true)?;
        if !self.object_path(h)?.try_exists()? {
            return Ok(false);
        }
        self.object(h, Kind::Blob)?;
        self.mark_asset(h)?;
        Ok(true)
    }
    fn asset_copy(&self, hash: &Hash, copy: Copy) -> Result<PathBuf> {
        match copy {
            Copy::Archive => self.object_path(hash),
            Copy::Recovery => fs::checked(&self.project, &format!(".folio/collab/objects/{hash}")),
        }
    }
    fn asset_ids(&self) -> Result<BTreeSet<Hash>> {
        let mut ids = BTreeSet::new();
        for id in fs::names(&self.path("asset-archive")?)? {
            ids.insert(Hash::try_from(id).map_err(invalid)?);
        }
        let raw = fs::checked(&self.project, ".folio/collab/objects")?;
        for name in fs::names(&raw)? {
            if let Ok(h) = Hash::try_from(name) {
                ids.insert(h);
            }
        }
        Ok(ids)
    }
    pub fn asset_cleanup_due(&self, now: i64) -> Result<bool> {
        let _guard = self.guard(false)?;
        let schedule: Schedule = load(&self.path("asset-schedule.json")?)?;
        Ok(schedule.deadlines.values().any(|t| *t <= now))
    }
    pub fn schedule_closed_assets(&self, space: &str, closed: i64) -> Result<()> {
        let _guard = self.guard(true)?;
        let path = self.path("asset-schedule.json")?;
        let mut s: Schedule = load(&path)?;
        if !s.spaces.insert(space.to_owned()) {
            return Ok(());
        }
        let due = closed.saturating_add(30 * 86_400);
        for id in self.asset_ids()? {
            s.deadlines
                .entry(id)
                .and_modify(|t| *t = (*t).min(due))
                .or_insert(due);
        }
        fs::write(&path, &serde_json::to_vec(&s)?)
    }
    pub fn sweep_assets(
        &self,
        mut keep: BTreeSet<Hash>,
        mode: AssetSweep,
        now: i64,
    ) -> Result<AssetCleanup> {
        let _lock = self.guard(true)?;
        let expired = matches!(mode, AssetSweep::Expired);
        let schedule_path = self.path("asset-schedule.json")?;
        let mut schedule: Schedule = load(&schedule_path)?;
        if expired && !schedule.deadlines.values().any(|t| *t <= now) {
            return Ok(Default::default());
        }
        let inv = self.inspect()?;
        if !inv.report.issues.is_empty() || !inv.report.incomplete_versions.is_empty() {
            return Err(invalid("버전 기록을 복구한 뒤 자산을 정리하십시오."));
        }
        manifest_roots(&self.project, &mut keep)?;
        for t in inv.trees.values() {
            keep.extend(t.parts.values().chain(t.assets.values()).cloned());
            keep.extend(t.fonts.iter().map(|f| f.hash.clone()));
        }
        keep.extend(inv.bases.values().cloned());
        for row in inv.journals.values().flat_map(|rows| rows.values()) {
            if let Payload::Journal { changes, .. } = &row.event.payload {
                keep.extend(
                    changes
                        .iter()
                        .flat_map(|c| c.before.iter().chain(&c.after))
                        .cloned(),
                );
            }
        }
        for name in fs::names(&self.path("collaboration-pins")?)? {
            keep.insert(Hash::try_from(name).map_err(invalid)?);
        }
        let ledger_path = self.path("asset-removals.json")?;
        let mut ledger: Ledger = match std::fs::read(&ledger_path) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Ledger::default(),
            Err(e) => return Err(e),
        };
        let mut ids = self.asset_ids()?;
        if expired {
            ids.retain(|id| schedule.deadlines.get(id).is_some_and(|due| *due <= now));
        }
        let mut copies = BTreeMap::new();
        let mut count = 0;
        for h in ids.difference(&keep) {
            let mut found = false;
            for copy in [Copy::Archive, Copy::Recovery] {
                let p = self.asset_copy(h, copy)?;
                if !p.try_exists()? {
                    continue;
                }
                match copy {
                    Copy::Archive if inv.kinds.get(h) != Some(&Kind::Blob) => continue,
                    Copy::Archive => {
                        self.object(h, Kind::Blob)?;
                    }
                    Copy::Recovery if folio_project::hash::sha256_file(&p)?.0 != h.as_str() => {
                        return Err(invalid("복구 사본의 자산 해시가 일치하지 않습니다."));
                    }
                    Copy::Recovery => (),
                }
                copies.insert((h.clone(), copy), p.metadata()?.len());
                found = true;
            }
            count += usize::from(found);
        }
        let token = Hash::of(&serde_json::to_vec(&copies.iter().collect::<Vec<_>>())?).to_string();
        let mut result = AssetCleanup {
            count,
            bytes: copies.values().sum(),
            token,
            ..Default::default()
        };
        for row in std::mem::take(&mut ledger.pending) {
            if !self.asset_copy(&row.hash, row.copy)?.try_exists()? {
                ledger.removed.push(row);
            }
        }
        result.total_reclaimed_bytes = ledger.removed.iter().map(|r| r.bytes).sum();
        match mode {
            AssetSweep::Preview => return Ok(result),
            AssetSweep::Confirm(t) if result.token != t => {
                return Err(invalid("정리할 자산이 변경되었습니다. 다시 확인하십시오."));
            }
            _ => (),
        }
        ledger.pending = copies
            .into_iter()
            .map(|((hash, copy), bytes)| Receipt {
                hash,
                copy,
                bytes,
                time: now,
            })
            .collect();
        fs::write(&ledger_path, &serde_json::to_vec(&ledger)?)?;
        for row in &ledger.pending {
            let p = self.asset_copy(&row.hash, row.copy)?;
            std::fs::remove_file(&p)?;
            fs::sync_dir(
                p.parent()
                    .ok_or_else(|| invalid("자산 저장 위치를 확인하십시오."))?,
            )?;
            result.reclaimed_bytes += row.bytes;
        }
        ledger.removed.append(&mut ledger.pending);
        fs::write(&ledger_path, &serde_json::to_vec(&ledger)?)?;
        if expired {
            schedule.deadlines.retain(|h, due| *due > now || keep.contains(h));
            fs::write(&schedule_path, &serde_json::to_vec(&schedule)?)?;
        }
        result.total_reclaimed_bytes += result.reclaimed_bytes;
        Ok(result)
    }
}
