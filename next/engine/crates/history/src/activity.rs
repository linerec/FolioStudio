//! Keep the last acknowledged activity hashes independently from the shards. A lost
//! last shard otherwise leaves a valid-looking prefix with no successor to flag it.
use crate::{EventRecord, Hash, Store, Stream, fs, invalid, store::scope};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Result},
};
#[derive(Debug)]
pub struct ActivityHistory {
    pub records: Vec<EventRecord>,
    /// Each missing hash is either a known predecessor or a writer's acknowledged tip.
    pub missing: BTreeSet<Hash>,
}
impl Store {
    fn head_dir(id: &str) -> Result<String> {
        scope(id)?;
        Ok(format!("activity-heads/{id}"))
    }
    pub(crate) fn remember_activity(
        &self,
        id: &str,
        row: &EventRecord,
        existing: &BTreeMap<Hash, EventRecord>,
    ) -> Result<()> {
        let path = self.path(&format!("{}/{}.heads", Self::head_dir(id)?, self.writer))?;
        let mut heads: BTreeSet<Hash> = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == ErrorKind::NotFound => BTreeSet::new(),
            Err(e) => return Err(e),
        };
        if let Some(p) = &row.event.previous {
            heads.remove(p);
        }
        if !existing
            .values()
            .any(|r| r.event.previous.as_ref() == Some(&row.id))
        {
            heads.insert(row.id.clone());
        }
        fs::write(&path, &serde_json::to_vec(&heads)?)
    }
    pub(crate) fn missing_activity(
        &self,
        id: &str,
        rows: &BTreeMap<Hash, EventRecord>,
    ) -> Result<BTreeSet<Hash>> {
        let dir = Self::head_dir(id)?;
        let mut expected = BTreeSet::new();
        for n in fs::names(&self.path(&dir)?)? {
            if n.ends_with(".heads") {
                let b = std::fs::read(self.path(&format!("{dir}/{n}"))?)?;
                expected.extend(serde_json::from_slice::<BTreeSet<Hash>>(&b)?);
            }
        }
        for row in rows.values() {
            if let Some(p) = &row.event.previous {
                if let Some(parent) = rows.get(p)
                    && parent.event.sequence.checked_add(1) != Some(row.event.sequence)
                {
                    return Err(invalid("활동 기록의 순번이 잘못되었습니다."));
                }
                expected.insert(p.clone());
            }
        }
        expected.retain(|h| !rows.contains_key(h));
        Ok(expected)
    }
    pub fn activity_scopes(&self) -> Result<BTreeSet<String>> {
        let _lock = self.guard(false)?;
        let mut scopes = BTreeSet::new();
        for dir in ["activity", "activity-heads"] {
            for name in fs::names(&self.path(dir)?)? { if scope(&name).is_ok() { scopes.insert(name); } }
        }
        Ok(scopes)
    }
    pub fn activity_history(&self, id: &str) -> Result<ActivityHistory> {
        let _lock = self.guard(false)?;
        let rows = self.event_map(Stream::Activity, id)?;
        let missing = self.missing_activity(id, &rows)?;
        let mut records: Vec<_> = rows.into_values().collect();
        records.sort_by_key(|r| r.event.sequence);
        Ok(ActivityHistory { records, missing })
    }
}
