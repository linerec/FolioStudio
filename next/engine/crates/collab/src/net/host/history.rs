//! The collaboration checkpoint and its history writes share a durable replay boundary.
use super::{missing, state::Record};
use crate::{model::receive::Receipt, store::blobs::Digest};
use folio_collab_proto::device::DeviceKeys;
use folio_history::{
    Action, Category, Change, Credential, Detail, EVENT_DOMAIN, Event, EventRecord, Hash, Payload,
    Signature, Store, signing_bytes,
};
use crate::store::history::Trail;
use std::io;

impl Trail {
    fn push(
        &mut self,
        scope: &str,
        actor: &str,
        device: &str,
        time: u64,
        payload: Payload,
        key: Option<&DeviceKeys>,
    ) -> io::Result<()> {
        let stream = format!("{:?}/{scope}", payload.stream());
        let head = self.heads.get(&stream);
        let event = Event {
            format: 1,
            scope: scope.into(),
            sequence: head
                .map_or(Some(1), |(n, _)| n.checked_add(1))
                .ok_or_else(missing)?,
            previous: head.map(|(_, id)| id.clone()),
            utc_seconds: i64::try_from(time).map_err(io::Error::other)?,
            author: actor.into(),
            device: device.into(),
            payload,
        };
        let credential = key
            .map(|k| -> io::Result<_> {
                Ok(Credential::Signed(Signature {
                    public_key: k.pin().signing().to_vec(),
                    bytes: k.sign(&signing_bytes(EVENT_DOMAIN, &event)?).to_vec(),
                }))
            })
            .transpose()?;
        let row = EventRecord::prepare(event, credential.as_ref())?;
        self.heads
            .insert(stream, (row.event.sequence, row.id.clone()));
        self.pending.push(row);
        Ok(())
    }
    pub(super) fn flush(&self, store: &Store) -> io::Result<()> {
        for row in &self.pending {
            let key = row.signature.clone().map(Credential::Signed);
            if store.record(row.event.clone(), key.as_ref())? != row.id {
                return Err(missing());
            }
        }
        Ok(())
    }
}
fn action(event: &str) -> Option<Action> {
    Some(match event {
        "spaceCreated" => Action::Open,
        "spaceClosed" => Action::Close,
        "memberAdded" | "memberUpdated" | "memberRemoved" => Action::Member,
        "passwordReset" | "deviceRemoved" | "unsafeChangesDisconnected" => Action::Device,
        "connected" | "regionChanged" => Action::Connect,
        "assigned"
        | "reassigned"
        | "assignmentOverdue"
        | "collab.withdraw"
        | "collab.review.finish" => Action::Assignment,
        "collab.review.requestChanges" => Action::RequestChanges,
        "submitted" => Action::Submit,
        "approved" => Action::Approve,
        "locked" => Action::Lock,
        "unlocked" => Action::Unlock,
        "submissionRestored" | "versionRestored" | "deletedPageRestored" => Action::Restore,
        "conflict" | "conflictResolved" => Action::Conflict,
        _ => return None,
    })
}
pub(super) struct Accepted<'a> {
    pub document: &'a str,
    pub actor: &'a str,
    pub object: &'a str,
    pub kind: &'a str,
    pub pages: Vec<String>,
    pub category: Category,
    pub before: &'a Digest,
    pub receipt: &'a Receipt,
}
impl Record {
    pub(super) fn stage_history(
        &mut self,
        keys: &DeviceKeys,
        detail: Option<Accepted<'_>>,
    ) -> io::Result<()> {
        let trail = &mut self.history;
        trail.pending.clear();
        for e in self
            .state
            .activity
            .get(trail.activity_count..)
            .ok_or_else(missing)?
        {
            if let Some(action) = action(&e.event) {
                let signed = matches!(
                    action,
                    Action::Submit | Action::Approve | Action::Lock | Action::Unlock
                );
                let device = if signed {
                    &self.state.space.host
                } else {
                    &e.actor
                };
                trail.push(
                    &self.state.space.id,
                    &e.actor,
                    device,
                    e.time,
                    Payload::Activity {
                        action,
                        description: serde_json::to_string(&(&e.event, &e.target))?,
                    },
                    signed.then_some(keys),
                )?;
            }
        }
        trail.activity_count = self.state.activity.len();
        if let Some(d) = detail
            && let Receipt::Accepted(after) = d.receipt
        {
            let who = self
                .state
                .space
                .devices
                .get(d.actor)
                .ok_or_else(missing)?
                .person
                .clone();
            let hash = |v: &Digest| Hash::try_from(v.as_str().to_owned()).map_err(io::Error::other);
            trail.push(
                d.document,
                &who,
                d.actor,
                super::now(),
                Payload::Journal {
                    command: "collab.changes.send".into(),
                    changes: vec![Detail {
                        change: Change {
                            id: d.object.into(),
                            kind: d.kind.into(),
                            pages: d.pages,
                            category: d.category,
                            authors: vec![who.clone()],
                        },
                        before: Some(hash(d.before)?),
                        after: Some(hash(after)?),
                    }],
                },
                None,
            )?;
        }
        Ok(())
    }
}
