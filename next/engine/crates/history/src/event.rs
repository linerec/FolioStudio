use crate::{
    Change, Credential, Hash, Kind, Signature, Store, cbor, invalid, schema::format_one, sign,
    store::scope,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Result,
};
pub const EVENT_DOMAIN: &str = "folio.history.event.1";
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Stream {
    Journal,
    Activity,
}
impl Stream {
    pub(crate) fn dir(self) -> &'static str {
        match self {
            Self::Journal => "journal",
            Self::Activity => "activity",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub change: Change,
    pub before: Option<Hash>,
    pub after: Option<Hash>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Assignment,
    Permission,
    Lock,
    Unlock,
    Approve,
    Submit,
    RequestChanges,
    Member,
    Device,
    Connect,
    Conflict,
    Restore,
    Release,
    Open,
    Close,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Payload {
    Journal {
        command: String,
        changes: Vec<Detail>,
    },
    Activity {
        action: Action,
        description: String,
    },
}
impl Payload {
    pub fn stream(&self) -> Stream {
        match self {
            Self::Journal { .. } => Stream::Journal,
            Self::Activity { .. } => Stream::Activity,
        }
    }
    fn signed(&self) -> bool {
        matches!(
            self,
            Self::Activity {
                action: Action::Submit | Action::Approve | Action::Lock | Action::Unlock,
                ..
            }
        )
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub format: u8,
    pub scope: String,
    pub sequence: u64,
    pub previous: Option<Hash>,
    pub utc_seconds: i64,
    pub author: String,
    pub device: String,
    pub payload: Payload,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    pub id: Hash,
    pub event: Event,
    pub signature: Option<Signature>,
}
impl EventRecord {
    pub fn prepare(event: Event, key: Option<&Credential>) -> Result<Self> {
        let signature = sign::seal(EVENT_DOMAIN, &event, key, event.payload.signed())?;
        let id = Hash::of(&cbor::encode(&(&event, &signature))?);
        let row = EventRecord {
            id: id.clone(),
            event,
            signature,
        };
        row.check(row.event.payload.stream(), &row.event.scope)?;
        Ok(row)
    }

    fn check(&self, stream: Stream, scope_id: &str) -> Result<()> {
        let e = &self.event;
        format_one(e.format)?;
        if e.scope != scope_id
            || e.payload.stream() != stream
            || e.sequence == 0
            || (e.sequence == 1) != e.previous.is_none()
        {
            return Err(invalid("기록 범위 또는 순번이 잘못되었습니다."));
        }
        if Hash::of(&cbor::encode(&(e, &self.signature))?) != self.id {
            return Err(invalid(
                "활동 또는 세부 변경 기록의 해시가 일치하지 않습니다.",
            ));
        }
        sign::verify(EVENT_DOMAIN, e, self.signature.as_ref(), e.payload.signed())
    }
}
impl Store {
    pub(crate) fn event_map(
        &self,
        stream: Stream,
        id: &str,
    ) -> Result<BTreeMap<Hash, EventRecord>> {
        let mut map = BTreeMap::new();
        let expired = self.journal_boundary(stream, id)?;
        for file in self.shards(stream.dir(), id)? {
            for line in std::fs::read(file)?
                .split(|b| *b == 10)
                .filter(|l| !l.is_empty())
            {
                let row: EventRecord = serde_json::from_slice(line)?;
                row.check(stream, id)?;
                if !expired.contains_key(&row.id) {
                    map.insert(row.id.clone(), row);
                }
            }
        }
        Ok(map)
    }
    pub fn events(&self, stream: Stream, id: &str) -> Result<Vec<EventRecord>> {
        let _lock = self.guard(false)?;
        let map = self.event_map(stream, id)?;
        if stream == Stream::Activity && !self.missing_activity(id, &map)?.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "이 구간의 활동 기록이 없습니다.",
            ));
        }
        check_chain(&map, &self.journal_boundary(stream, id)?)?;
        let mut events: Vec<_> = map.into_values().collect();
        events.sort_by_key(|r| r.event.sequence);
        Ok(events)
    }
    /// Explicit predecessors preserve both branches when synchronized computers diverge.
    pub fn record(&self, event: Event, key: Option<&Credential>) -> Result<Hash> {
        let _lock = self.guard(true)?;
        scope(&event.scope)?;
        let stream = event.payload.stream();
        let row = EventRecord::prepare(event, key)?;
        let id = row.id.clone();
        let existing = self.event_map(stream, &row.event.scope)?;
        let expired = self.journal_boundary(stream, &row.event.scope)?;
        if expired.contains_key(&id) {
            return Ok(id);
        }
        check_parent(&row, &existing, &expired)?;
        if !existing.contains_key(&id) {
            if let Payload::Journal { changes, .. } = &row.event.payload {
                let blobs: BTreeSet<_> = changes
                    .iter()
                    .flat_map(|c| c.before.iter().chain(&c.after))
                    .collect();
                for h in blobs {
                    self.object(h, Kind::Blob)?;
                }
            }
            self.append(stream.dir(), &row.event.scope, &row)?;
        }
        if stream == Stream::Activity {
            self.remember_activity(&row.event.scope, &row, &existing)?;
        }
        Ok(id)
    }
}
fn check_parent(
    r: &EventRecord,
    rows: &BTreeMap<Hash, EventRecord>,
    expired: &BTreeMap<Hash, u64>,
) -> Result<()> {
    if let Some(p) = &r.event.previous {
        let parent = rows
            .get(p)
            .map(|r| r.event.sequence)
            .or_else(|| expired.get(p).copied())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "이 구간의 기록이 없습니다.")
            })?;
        if parent.checked_add(1) != Some(r.event.sequence) {
            return Err(invalid("활동 또는 세부 변경 기록의 순번이 잘못되었습니다."));
        }
    }
    Ok(())
}
pub(crate) fn check_chain(
    rows: &BTreeMap<Hash, EventRecord>,
    expired: &BTreeMap<Hash, u64>,
) -> Result<()> {
    for row in rows.values() {
        check_parent(row, rows, expired)?;
    }
    Ok(())
}
