use crate::{
    Change, Finding, Hash, Issue, Payload, Store, Stream, Verification, VersionKind, event, fs,
    invalid, store::scope,
};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Result},
    path::PathBuf,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct IndexVersion {
    pub id: Hash,
    pub sequence: u64,
    pub utc_seconds: i64,
    pub offset_minutes: i16,
    pub authors: Vec<String>,
    pub kind: VersionKind,
    pub name: String,
    pub note: String,
    pub parents: Vec<Hash>,
    pub pages: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum IndexEntry {
    Version(Hash),
    Detail(Hash),
}
#[derive(Clone, Debug, Eq, PartialEq, Default, Serialize, Deserialize)]
pub struct HistoryIndex {
    pub versions: Vec<IndexVersion>,
    pub objects: BTreeMap<String, Vec<IndexEntry>>,
    pub pages: BTreeMap<String, Vec<IndexEntry>>,
}
impl HistoryIndex {
    fn add<'a>(
        &mut self,
        id: IndexEntry,
        changes: impl Iterator<Item = &'a Change>,
    ) -> Vec<String> {
        let mut pages = BTreeSet::new();
        let mut objects = BTreeSet::new();
        for c in changes {
            objects.insert(c.id.as_str());
            pages.extend(c.pages.iter());
        }
        for obj in objects {
            self.objects.entry(obj.into()).or_default().push(id.clone());
        }
        for page in &pages {
            self.pages
                .entry((*page).clone())
                .or_default()
                .push(id.clone());
        }
        pages.into_iter().cloned().collect()
    }
}
const MAGIC: &[u8] = b"FHIX\x01";
impl Store {
    fn index_path(&self, doc: &str) -> Result<PathBuf> {
        scope(doc)?;
        fs::checked(
            &self.project,
            &format!(".folio/cache/history-index/{doc}.idx"),
        )
    }
    fn source_stamp(&self, doc: &str) -> Result<Vec<u8>> {
        let mut digest = Context::new(&SHA256);
        for dir in ["refs", "journal", "retired", "retired-journal"] {
            let relative = format!("{dir}/{doc}");
            scope(doc)?;
            digest.update(dir.as_bytes());
            for n in fs::names(&self.path(&relative)?)? {
                let ext = if dir.starts_with("retired") {
                    ".mark"
                } else {
                    ".log"
                };
                if !n.ends_with(ext) || n.starts_with(".folio-save-") {
                    continue;
                }
                let b = std::fs::read(self.path(&format!("{relative}/{n}"))?)?;
                digest.update(&(n.len() as u64).to_be_bytes());
                digest.update(n.as_bytes());
                digest.update(&(b.len() as u64).to_be_bytes());
                digest.update(&b);
            }
        }
        Ok(digest.finish().as_ref().to_vec())
    }
    fn build_index(&self, doc: &str) -> Result<HistoryIndex> {
        let retired = self.receipts(doc)?;
        let mut versions = Vec::new();
        for id in self.rows::<Hash>("refs", doc)? {
            if retired.contains_key(&id) {
                continue;
            }
            let r = self.version_raw(&id)?.revision;
            if r.meta.document != doc {
                return Err(invalid("다른 문서의 버전이 목록에 있습니다."));
            }
            versions.push((id, r));
        }
        versions.sort_by(|(a, x), (b, y)| (y.sequence, b).cmp(&(x.sequence, a)));
        let mut index = HistoryIndex::default();
        for (id, r) in versions {
            let pages = index.add(IndexEntry::Version(id.clone()), r.meta.changes.iter());
            index.versions.push(IndexVersion {
                id,
                sequence: r.sequence,
                utc_seconds: r.meta.utc_seconds,
                offset_minutes: r.meta.offset_minutes,
                authors: r.meta.authors,
                kind: r.meta.kind,
                name: r.meta.name,
                note: r.meta.note,
                parents: r.parents,
                pages,
            });
        }
        let events = self.event_map(Stream::Journal, doc)?;
        event::check_chain(&events, &self.journal_boundary(Stream::Journal, doc)?)?;
        let mut items: Vec<_> = events.into_values().collect();
        items.sort_by_key(|r| std::cmp::Reverse(r.event.sequence));
        for row in items {
            if let Payload::Journal { changes, .. } = &row.event.payload {
                index.add(
                    IndexEntry::Detail(row.id),
                    changes.iter().map(|d| &d.change),
                );
            }
        }
        Ok(index)
    }
    fn cache_index(&self, doc: &str, stamp: &[u8]) -> Result<HistoryIndex> {
        let index = self.build_index(doc)?;
        let body = serde_json::to_vec(&index)?;
        let digest = ring::digest::digest(&SHA256, &body);
        let mut bytes = MAGIC.to_vec();
        bytes.extend(stamp);
        bytes.extend(digest.as_ref());
        bytes.extend(body);
        fs::write(&self.index_path(doc)?, &bytes)?;
        Ok(index)
    }
    fn read_index(&self, doc: &str, stamp: &[u8]) -> Result<HistoryIndex> {
        let b = std::fs::read(self.index_path(doc)?)?;
        let header = MAGIC.len() + 64;
        if b.len() < header
            || !b.starts_with(MAGIC)
            || &b[MAGIC.len()..header - 32] != stamp
            || ring::digest::digest(&SHA256, &b[header..]).as_ref() != &b[header - 32..header]
        {
            return Err(invalid("버전 기록 색인을 다시 만들어야 합니다."));
        }
        Ok(serde_json::from_slice(&b[header..])?)
    }
    pub fn index(&self, doc: &str) -> Result<HistoryIndex> {
        let _lock = self.guard(false)?;
        let stamp = self.source_stamp(doc)?;
        match self.read_index(doc, &stamp) {
            Ok(i) => Ok(i),
            Err(e) if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::NotFound) => {
                self.cache_index(doc, &stamp)
            }
            Err(e) => Err(e),
        }
    }
    pub fn rebuild_index(&self, doc: &str) -> Result<HistoryIndex> {
        let _lock = self.guard(false)?;
        self.cache_index(doc, &self.source_stamp(doc)?)
    }
    pub(crate) fn verify_indexes(&self, report: &mut Verification) -> Result<()> {
        for name in fs::names(&fs::checked(&self.project, ".folio/cache/history-index")?)? {
            let Some(doc) = name.strip_suffix(".idx") else {
                continue;
            };
            let status = (|| {
                let saved = self.read_index(doc, &self.source_stamp(doc)?)?;
                if saved != self.build_index(doc)? {
                    return Err(invalid("색인의 내용이 버전 기록과 다릅니다."));
                }
                Ok(())
            })();
            if let Err(e) = status {
                report.issues.push(Issue {
                    finding: Finding::Index,
                    location: doc.into(),
                    object: None,
                    kind: None,
                    version: None,
                    message: e.to_string(),
                });
            }
        }
        Ok(())
    }
}
