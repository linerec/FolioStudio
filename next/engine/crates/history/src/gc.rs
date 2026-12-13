use crate::{EventRecord, Hash, Payload, Store, fs, invalid, verify::Inventory};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Result,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const DAY: i64 = 86_400;
const GRACE: i64 = 7 * DAY;
#[derive(Clone, Debug)]
pub struct Retention {
    pub all_days: u32,
    pub daily_days: u32,
    pub journal_days: u32,
    /// The integration layer supplies the last confirmed collaboration close per document.
    /// Omit documents that have an active space or whose close time is unknown.
    pub closed_documents: BTreeMap<String, i64>,
}
impl Default for Retention {
    fn default() -> Self {
        Self {
            all_days: 30,
            daily_days: 180,
            journal_days: 180,
            closed_documents: BTreeMap::new(),
        }
    }
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Cleanup {
    pub retired_versions: BTreeSet<Hash>,
    pub removed_objects: BTreeSet<Hash>,
    pub expired_events: BTreeMap<String, BTreeMap<Hash, u64>>,
    pub removed_shards: Vec<String>,
    /// Stored bytes that will be unlinked, before accounting for small pruning receipts.
    pub removable_bytes: u64,
    pub object_bytes: u64,
    pub receipt_bytes: u64,
}
impl Cleanup {
    /// Logical file bytes reclaimed after publishing pruning receipts.
    pub fn net_reclaimed_bytes(&self) -> i128 {
        i128::from(self.removable_bytes) - i128::from(self.receipt_bytes)
    }
}
fn old_enough(path: &Path, now: i64) -> Result<bool> {
    let modified = path.metadata()?.modified()?;
    let seconds = modified
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(i64::MIN);
    Ok(now.saturating_sub(seconds) > GRACE)
}
fn kept_versions(inv: &Inventory, p: &Retention, now: i64) -> BTreeSet<Hash> {
    let mut keep = BTreeSet::new();
    for head in inv.report.heads.values().flatten() {
        keep.insert(head.clone());
        let mut seen = BTreeSet::new();
        let mut pending = vec![head];
        let mut latest = BTreeMap::new();
        while let Some(h) = pending.pop() {
            if !seen.insert(h) {
                continue;
            }
            let Some(v) = inv.versions.get(h).or_else(|| inv.retired.get(h)) else {
                continue;
            };
            let r = &v.revision;
            pending.extend(&r.parents);
            if inv.retired.contains_key(h) {
                continue;
            }
            let age = now.saturating_sub(r.meta.utc_seconds);
            if r.meta.kind.milestone()
                || !r.meta.name.is_empty()
                || age <= i64::from(p.all_days) * DAY
            {
                keep.insert(h.clone());
                continue;
            }
            let day = r.meta.utc_seconds.div_euclid(DAY);
            let bucket = if age <= i64::from(p.daily_days) * DAY {
                (0, day)
            } else {
                (1, (day + 3).div_euclid(7))
            };
            let candidate = (r.sequence, h);
            latest
                .entry(bucket)
                .and_modify(|v: &mut (u64, &Hash)| *v = (*v).max(candidate))
                .or_insert(candidate);
        }
        keep.extend(latest.into_values().map(|(_, h)| h.clone()));
    }
    keep
}
impl Store {
    fn cleanup_plan(&self, inv: &Inventory, p: &Retention, now: i64) -> Result<Cleanup> {
        if p.daily_days < p.all_days {
            return Err(invalid(
                "하루 단위 보존 기간이 전체 보존 기간보다 짧습니다.",
            ));
        }
        if !inv.report.issues.is_empty() {
            return Err(invalid(
                "기록 검사를 마치고 누락되거나 손상된 기록을 복구한 뒤 정리하십시오.",
            ));
        }
        let mut plan = Cleanup::default();
        let mut keep = kept_versions(inv, p, now);
        let paths: BTreeMap<Hash, PathBuf> = inv
            .kinds
            .keys()
            .map(|h| Ok((h.clone(), self.object_path(h)?)))
            .collect::<Result<_>>()?;
        let mut marked = BTreeSet::new();
        for name in crate::fs::names(&self.path("collaboration-pins")?)? {
            marked.insert(Hash::try_from(name).map_err(invalid)?);
        }
        if crate::fs::checked(&self.project, ".folio/collab/active.json")?.try_exists()? {
            for name in crate::fs::names(&self.path("asset-archive")?)? {
                marked.insert(Hash::try_from(name).map_err(invalid)?);
            }
        }
        for (h, path) in &paths {
            if !old_enough(path, now)? {
                marked.insert(h.clone());
                if inv.versions.contains_key(h) && !inv.retired.contains_key(h) {
                    keep.insert(h.clone());
                }
            }
        }
        for (h, v) in &inv.versions {
            if keep.contains(h) {
                marked.insert(h.clone());
                marked.insert(v.revision.tree.clone());
            } else if !inv.retired.contains_key(h) {
                plan.retired_versions.insert(h.clone());
            }
        }
        // Fresh orphan trees can belong to a remote writer whose version has not arrived.
        for (h, t) in &inv.trees {
            if marked.contains(h) {
                marked.extend(t.parts.values().chain(t.assets.values()).cloned());
            }
        }
        for (doc, rows) in &inv.journals {
            let paths = self.shards("journal", doc)?;
            let closed = p.closed_documents.get(doc).copied();
            let can_expire = closed.is_some_and(|closed| {
                now.saturating_sub(closed) > i64::from(p.journal_days) * DAY
                    && rows.values().all(|r| r.event.utc_seconds <= closed)
            });
            let mut eligible = can_expire;
            if eligible {
                for path in &paths {
                    if !old_enough(path, now)? {
                        eligible = false;
                        break;
                    }
                }
            }
            if eligible && !rows.is_empty() {
                plan.expired_events.insert(
                    doc.clone(),
                    rows.iter()
                        .map(|(h, r)| (h.clone(), r.event.sequence))
                        .collect(),
                );
            } else {
                for row in rows.values() {
                    if let Payload::Journal { changes, .. } = &row.event.payload {
                        marked.extend(
                            changes
                                .iter()
                                .flat_map(|c| c.before.iter().chain(&c.after))
                                .cloned(),
                        );
                    }
                }
            }
            let mut expired = self.journal_boundary(crate::Stream::Journal, doc)?;
            if let Some(new) = plan.expired_events.get(doc) {
                expired.extend(new.clone());
            }
            if !expired.is_empty() {
                for path in paths {
                    if !old_enough(&path, now)? {
                        continue;
                    }
                    let bytes = std::fs::read(&path)?;
                    let mut complete = true;
                    for line in bytes.split(|b| *b == 10).filter(|l| !l.is_empty()) {
                        let row: EventRecord = serde_json::from_slice(line)?;
                        if !expired.contains_key(&row.id) {
                            complete = false;
                            break;
                        }
                    }
                    if complete {
                        let name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .ok_or_else(|| invalid("조각 이름을 읽을 수 없습니다."))?;
                        plan.removed_shards.push(format!("journal/{doc}/{name}"));
                        plan.removable_bytes += bytes.len() as u64;
                    }
                }
            }
        }
        // A retained delta needs the bytes of every dictionary, even when its version expired.
        let mut stack: Vec<_> = marked.iter().cloned().collect();
        while let Some(h) = stack.pop() {
            if let Some(base) = inv.bases.get(&h)
                && marked.insert(base.clone())
            {
                stack.push(base.clone());
            }
        }
        for (h, path) in paths {
            let bytes = path.metadata()?.len();
            plan.object_bytes += bytes;
            if !marked.contains(&h) {
                plan.removable_bytes += bytes;
                plan.removed_objects.insert(h);
            }
        }
        for h in &plan.retired_versions {
            plan.receipt_bytes += crate::cbor::encode(&inv.versions[h])?.len() as u64;
        }
        for (doc, rows) in &plan.expired_events {
            plan.receipt_bytes += Self::boundary_bytes(doc, rows)?.len() as u64;
        }
        Ok(plan)
    }
    pub fn preview_cleanup(&self, p: &Retention, now_utc: i64) -> Result<Cleanup> {
        let _lock = self.guard(false)?;
        self.cleanup_plan(&self.inspect()?, p, now_utc)
    }
    pub fn cleanup(&self, p: &Retention, now_utc: i64) -> Result<Cleanup> {
        let _lock = self.guard(true)?;
        let inv = self.inspect()?;
        let plan = self.cleanup_plan(&inv, p, now_utc)?;
        for h in &plan.retired_versions {
            self.retire(h, &inv.versions[h])?;
        }
        for (doc, entries) in &plan.expired_events {
            self.retire_journal(doc, entries)?;
        }
        for relative in &plan.removed_shards {
            remove(&self.path(relative)?)?;
        }
        // Remove dependent frames first so an interrupted sweep leaves readable orphans.
        let mut ids: Vec<_> = plan.removed_objects.iter().collect();
        ids.sort_by_key(|h| {
            let mut depth = 0;
            let mut parent = inv.bases.get(*h);
            while let Some(p) = parent {
                depth += 1;
                parent = inv.bases.get(p);
            }
            std::cmp::Reverse(depth)
        });
        for h in ids {
            remove(&self.object_path(h)?)?;
        }
        Ok(plan)
    }
}
fn remove(path: &Path) -> Result<()> {
    std::fs::remove_file(path)?;
    if let Some(parent) = path.parent() {
        fs::sync_dir(parent)?;
    }
    Ok(())
}
