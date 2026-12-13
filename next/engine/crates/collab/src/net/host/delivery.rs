//! The live connection and the offline mailbox share the same per-device view.
//! Typing and cursor signals are added only to the live reply.
use super::{Host, Shared, chat, hex_bytes, missing, state::Record};
use crate::model::{catalog::Catalog, space::Lock};
use folio_collab_proto::{
    device::DevicePin,
    envelope::{Address, MAX_CONTENT},
    relay::{
        Host as Registered,
        mail::{OWNER_MAILBOX, Reply, Request},
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io};

pub(super) fn view(r: &Record, person: &str, id: &str) -> io::Result<Value> {
    let space = &r.state.space;
    let device = space
        .devices
        .get(id)
        .filter(|d| d.allowed && d.person == person && space.people.contains_key(person))
        .ok_or_else(missing)?;
    if let Some(generation) = r.host_change(id) {
        return Ok(json!({"hostChanged":generation,"assignments":{},"revision":r.revision,
            "checkpoint":r.checkpoint,"region":r.region,"rooms":{},"posts":{},"locks":[]}));
    }
    let assignments = space
        .assignments
        .iter()
        .filter(|(_, a)| a.person == person)
        .collect::<BTreeMap<_, _>>();
    let mut ownership:BTreeMap<_,BTreeMap<_,_>>=space.owners.iter().filter_map(|(doc,rows)|{
        let mine:BTreeMap<_,_>=rows.iter().filter(|(_,a)|assignments.get(*a).is_some_and(|a|a.active())).collect();
        (!mine.is_empty()).then_some((doc,mine))
    }).collect();
    // 16-23: a kept story is edited by every assignment that holds one of its ranges. The
    // participant learns its own frames, overflow and the paragraph intervals of a disjoint assignment.
    let mut kept: BTreeMap<&String, Vec<Value>> = BTreeMap::new();
    for (doc, stories) in &space.kept {
        for (story, thread) in stories {
            for (key, range) in &thread.ranges {
                if assignments.get(key).is_some_and(|a| a.active()) {
                    ownership.entry(doc).or_default().insert(story, key);
                    let mut row = json!({"story":story,"frames":range.frames,"overflow":range.overflow,
                        "before":range.before,"after":range.after});
                    if !range.following.is_empty() {
                        row["sections"] = json!(range.sections());
                    }
                    kept.entry(key).or_default().push(row);
                }
            }
        }
    }
    let mut object_pages = BTreeMap::new();
    for (doc, rows) in &ownership {
        let mut by_object = BTreeMap::new();
        for (object, key) in rows {
            if let Some(pages) = space.granted.get(*key).and_then(|g| g.get(*object)) {
                let visible: Vec<_> = pages.intersection(&assignments[*key].pages).collect();
                by_object.insert(*object, visible);
            }
        }
        object_pages.insert(*doc, by_object);
    }
    let locks: Vec<_> = space
        .locks
        .iter()
        .filter(|l| match l {
            Lock::Assignment(key) => assignments.contains_key(key),
            Lock::Page { document, page } => space.visible(person, document).contains(page),
            Lock::Object { document, id } => space
                .owners
                .get(document)
                .and_then(|m| m.get(id))
                .is_some_and(|a| assignments.contains_key(a)),
        })
        .collect();
    let rooms = chat::rooms(r, person, &mut chat::Typing::default());
    let mut posts = BTreeMap::new();
    let cat = Catalog::default();
    for (key, room) in r
        .state
        .rooms
        .iter()
        .filter(|(_, room)| room.members.contains(person))
    {
        // Keep a bounded recent window in the status cache. The live chat command also pages older messages.
        let mut recent = std::collections::VecDeque::new();
        for (seq, p) in room.posts(person, space, &cat) {
            if recent.len() == 100 {
                recent.pop_front();
            }
            recent.push_back(
                json!({"seq":seq,"post":p,"unreadBy":room.unread_by(*seq,person,space,&cat)}),
            );
        }
        posts.insert(key, json!({"sequence":room.sequence(),"posts":recent}));
    }
    let conflicts = r.state.ledger.conflicts.iter().filter(|(key, c)| {
        assignments.contains_key(&c.assignment) && !r.state.decisions.entries.contains_key(*key)
    }).count();
    let history_heads:BTreeMap<_,_>=r.milestones.heads.iter().filter(|(doc,_)|assignments.values().any(|a|a.document==***doc)).collect();
    if r.closing || r.closed {
        return Ok(json!({"closed":true,"revision":r.revision,"checkpoint":r.checkpoint,"historyHeads":history_heads,"region":r.region,
            "rooms":rooms,"posts":posts,"locks":[],"assignments":{}}));
    }
    Ok(
        json!({"historyScopes":super::archive::scopes(space,person),"revision":r.revision,"checkpoint":r.checkpoint,"historyHeads":history_heads,"region":r.region,"rooms":rooms,"locks":locks,"assignments":assignments,"ownership":ownership,"objectPages":object_pages,"keptThreads":kept,"ids":device.ids(),"posts":posts,"conflictCount":conflicts,"color":space.people.get(person).map(|p| &p.color)}),
    )
}

#[derive(Default)]
pub(super) struct Published {
    revision: u64,
    devices: BTreeMap<String, String>,
}
impl Published {
    pub async fn push(
        &mut self,
        owner: &mut Registered,
        host: &Host,
        shared: &Shared,
    ) -> io::Result<u64> {
        let (revision, devices) = {
            let store = shared.storage()?;
            if self.revision == store.record.revision {
                return Ok(self.revision);
            }
            let mut devices = Vec::new();
            for (id, device) in &store.record.state.space.devices {
                if device.allowed && store.record.state.space.people.contains_key(&device.person) {
                    let body = view(&store.record, &device.person, id)?;
                    devices.push((id.clone(), hex_bytes(&device.person)?, store.pin(id)?, body));
                }
            }
            (store.record.revision, devices)
        };
        for (id, person, pin, mut body) in devices {
            body.as_object_mut().ok_or_else(missing)?.remove("revision");
            let checkpoint = body.as_object_mut().ok_or_else(missing)?.remove("checkpoint");
            let digest = folio_project::hash::sha256_bytes(&serde_json::to_vec(&body)?);
            // A recently authenticated sync already contains these same durable fields.
            let seen = shared
                .delivered
                .lock()
                .map_err(|_| missing())?
                .get(&id)
                .copied()
                .unwrap_or(0);
            if self.devices.get(&id) != Some(&digest) && seen < revision {
                body["revision"] = json!(revision);
                body["checkpoint"] = json!(checkpoint);
                push_one(owner, host, person, &pin, &body).await?;
            }
            self.devices.insert(id, digest);
        }
        self.revision = revision;
        Ok(revision)
    }
}
async fn push_one(
    owner: &mut Registered,
    host: &Host,
    person: [u8; 16],
    pin: &DevicePin,
    body: &Value,
) -> io::Result<()> {
    let content = serde_json::to_vec(body)?;
    if content.len() + 32 > MAX_CONTENT {
        return Err(io::Error::other("협업 보관함의 전송 크기를 초과했습니다."));
    }
    let fingerprint = pin.fingerprint();
    let hash = folio_project::hash::sha256_bytes(&[&fingerprint[..], content.as_slice()].concat());
    let address = Address {
        space: host.space,
        sender: OWNER_MAILBOX,
        recipient: person,
        message: hex_bytes(&hash[..32])?,
    };
    let bytes = [
        &fingerprint[..],
        address.seal(&host.keys, pin, &content)?.as_slice(),
    ]
    .concat();
    let size = bytes.len() as u64;
    let Reply::Offset(offset) = owner
        .mail(Request::Begin {
            recipient: person,
            message: address.message,
            size,
        })
        .await?
    else {
        return Err(missing());
    };
    // Each envelope fits one atomically committed chunk. A completed retry only needs its receipt.
    if offset == size {
        return Ok(());
    }
    if offset != 0 {
        return Err(missing());
    }
    match owner
        .mail(Request::Append {
            recipient: person,
            message: address.message,
            offset,
            chunk: bytes,
        })
        .await?
    {
        Reply::Offset(n) if n == size => Ok(()),
        _ => Err(missing()),
    }
}
