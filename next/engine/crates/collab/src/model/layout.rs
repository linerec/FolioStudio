//! Structural edits carry final object XML, tombstones or a relative paint order.
use super::{
    catalog::Catalog,
    receive::{Conflict, ConflictKind, Ledger, Reason, Receipt, Recorded},
    space::{Assignment, Event, Permission, Space},
};
use crate::store::blobs::{BlobStore, Digest, verified};
use folio_edit::{Editor, object_index::ObjectIndex};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    Create {
        id: String,
        xml: String,
        story: Option<(String, String)>,
    },
    Delete {
        id: String,
    },
    Arrange {
        id: String,
        order: Vec<String>,
    },
}
impl Operation {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Create { id, .. } | Self::Delete { id } | Self::Arrange { id, .. } => id,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub assignment: String,
    pub page: String,
    pub base: Digest,
    pub operation: Operation,
}
#[derive(Serialize, Deserialize, Default)]
pub struct LayoutBook {
    // Authenticated device, assignment and page bind a baseline to its original grant.
    issued: BTreeMap<Digest, BTreeSet<Digest>>,
    pub ledger: Ledger,
}
fn key(value: &impl Serialize) -> io::Result<Digest> {
    Ok(Digest::of(&serde_json::to_vec(value)?))
}
fn index(ed: &Editor) -> io::Result<ObjectIndex> {
    ObjectIndex::new(ed, folio_project::hash::sha256_bytes)
        .map_err(|e| io::Error::other(e.to_string()))
}
// Binds both object content and paint order. Store original bytes for review.
fn snapshot(
    index: &ObjectIndex,
    ed: &Editor,
    c: &Catalog,
    a: &Assignment,
    page: &str,
    blobs: &mut dyn BlobStore,
) -> io::Result<Digest> {
    let mut rows = vec![];
    for r in index
        .entries()
        .filter(|r| (c.visible(&r.id, &a.pages) || c.writable(&r.id, &a.pages)) && c.home(&r.id).contains(page))
    {
        let bytes = ed
            .part(&r.part)
            .and_then(|s| s.get(r.bytes.clone()))
            .ok_or_else(|| io::Error::other("staleIndex"))?;
        rows.push((&r.id, blobs.put(bytes.as_bytes())?));
    }
    blobs.put(&serde_json::to_vec(&rows)?)
}
impl LayoutBook {
    pub(crate) fn issued_base(&self, space: &Space, device: &str, req: &Request) -> io::Result<bool> {
        let scope = key(&(&space.id, device, &req.assignment, &req.page))?;
        Ok(self.issued.get(&scope).is_some_and(|s| s.contains(&req.base)))
    }
    pub fn issue(
        &mut self,
        space: &Space,
        device: &str,
        assignment: &str,
        page: &str,
        ed: &Editor,
        c: &Catalog,
        blobs: &mut dyn BlobStore,
    ) -> io::Result<Digest> {
        let a = space
            .assignments
            .get(assignment)
            .ok_or_else(|| io::Error::other("unknownAssignment"))?;
        if !a.active()
            || a.permission != Permission::Layout
            || a.document != c.document
            || !a.pages.contains(page)
            || !space
                .devices
                .get(device)
                .is_some_and(|d| d.allowed && d.person == a.person)
        {
            return Err(io::Error::other("layoutPermission"));
        }
        let hash = snapshot(&index(ed)?, ed, c, a, page, blobs)?;
        self.issued
            .entry(key(&(&space.id, device, assignment, page))?)
            .or_default()
            .insert(hash.clone());
        Ok(hash)
    }

    pub fn receive(
        &mut self,
        space: &mut Space,
        device: &str,
        request_id: &str,
        req: &Request,
        ed: &mut Editor,
        c: &Catalog,
        resources: &super::permission::Resources,
        blobs: &mut dyn BlobStore,
        measure: impl FnOnce(&Editor) -> io::Result<Catalog>,
    ) -> io::Result<Receipt> {
        let Some(d) = space.devices.get(device).filter(|d| d.allowed) else {
            return Ok(Receipt::Rejected(Reason::Device));
        };
        let request = key(&(&space.id, device, request_id))?;
        let fingerprint = key(req)?;
        if let Some(old) = self.ledger.receipts.get(&request) {
            return Ok(if old.fingerprint == fingerprint {
                old.receipt.clone()
            } else {
                Receipt::Rejected(Reason::ReusedRequest)
            });
        }
        let person = d.person.clone();
        let ids = d.ids();
        let result = (|| -> io::Result<Receipt> {
            let rejected = Receipt::Rejected(Reason::Permission);
            let Some(a) = space.assignments.get(&req.assignment) else {
                return Ok(Receipt::Rejected(Reason::Ownership));
            };
            if a.document != c.document
                || a.person != person
                || a.permission != Permission::Layout
                || !a.pages.contains(&req.page)
            {
                return Ok(rejected);
            }
            if !self.issued_base(space, device, req)? {
                return Ok(Receipt::Rejected(Reason::UnknownBase));
            }
            let id = req.operation.id();
            let mut staged = Editor::new(ed.parts().clone());
            let create = matches!(req.operation, Operation::Create { .. });
            let created_ids =
                match super::layout_content::check(&req.operation, ids, resources, blobs) {
                    Ok(ids) => ids,
                    Err(reason) => return Ok(Receipt::Rejected(reason)),
                };
            if create {
                if space
                    .granted
                    .values()
                    .any(|grant| grant.keys().any(|k| created_ids.contains(k)))
                {
                    return Ok(rejected);
                }
                match super::layout_content::occupied(ed, &created_ids) {
                    Ok(false) => {}
                    Ok(true) => return Ok(rejected),
                    Err(reason) => return Ok(Receipt::Rejected(reason)),
                }
            }
            let before = index(ed)?;
            let current = snapshot(&before, ed, c, a, &req.page, blobs)?;
            let granted = space.granted.get(&req.assignment).and_then(|g| g.get(id));
            if !create && !granted.is_some_and(|p| p.contains(&req.page)) {
                return Ok(Receipt::Rejected(Reason::Ownership));
            }
            let owns = |obj: &str| {
                space.owners.get(&a.document).and_then(|m| m.get(obj)) == Some(&req.assignment)
                    && (c.visible(obj, &a.pages) || c.writable(obj, &a.pages))
            };
            let kind = if !a.active() {
                Some(ConflictKind::AssignmentEnded)
            } else if !c.pages.contains(&req.page) {
                Some(ConflictKind::DeletedPage)
            } else if !create && !c.objects.contains_key(id) {
                Some(ConflictKind::DeletedObject)
            } else if !create && (!owns(id) || !c.home(id).contains(&req.page)) {
                return Ok(Receipt::Rejected(Reason::Ownership));
            } else if space.locked(&req.assignment, &a.document, id, &[req.page.clone()].into()) {
                Some(ConflictKind::Locked)
            } else if current != req.base {
                Some(ConflictKind::Concurrent)
            } else {
                None
            };
            let result = if let Some(kind) = kind {
                verified(blobs, &req.base)?;
                let incoming = blobs.put(&serde_json::to_vec(req)?)?;
                self.ledger.conflicts.insert(
                    request.clone(),
                    Conflict {
                        layout: Some(true),
                        document: a.document.clone(),
                        object: id.into(),
                        assignment: req.assignment.clone(),
                        device: device.into(),
                        kind,
                        base: req.base.clone(),
                        host: Some(current),
                        incoming,
                    },
                );
                Receipt::Pending {
                    conflict: request.clone(),
                }
            } else {
                if create && (c.objects.contains_key(id) || granted.is_some()) {
                    return Ok(rejected);
                }
                let can_order = |x: &str| {
                    owns(x)
                        && c.home(x).contains(&req.page)
                        && !space.locked(&req.assignment, &a.document, x, &c.home(x))
                };
                let (out, edits) = match super::layout_content::stage(
                    &mut staged,
                    ed,
                    &before,
                    &req.page,
                    &req.operation,
                    can_order,
                ) {
                    Ok(o) => o,
                    Err(e) => return Ok(Receipt::Rejected(e)),
                };
                if out.parts.iter().any(|n| {
                    n != "designmap.xml" && !n.starts_with("Spreads/") && !n.starts_with("Stories/")
                }) {
                    return Ok(rejected);
                }
                let after = index(&staged)?;
                let target = measure(&staged)?;
                if target.document != c.document || target.pages != c.pages {
                    return Ok(rejected);
                }
                let old: BTreeMap<_, _> = before.entries().map(|r| (&r.id, &r.sha256)).collect();
                let new: BTreeMap<_, _> = after.entries().map(|r| (&r.id, &r.sha256)).collect();
                let mut added = vec![];
                let mut removed = vec![];
                for obj in old
                    .keys()
                    .chain(new.keys())
                    .copied()
                    .collect::<BTreeSet<_>>()
                {
                    if old.get(obj) == new.get(obj) {
                        continue;
                    }
                    if old.contains_key(obj)
                        && (!owns(obj)
                            || space.locked(&req.assignment, &a.document, obj, &c.home(obj)))
                    {
                        return Ok(rejected);
                    }
                    if new.contains_key(obj) && !target.writable(obj, &a.pages) {
                        return Ok(rejected);
                    }
                    if !old.contains_key(obj) {
                        if !create || !target.home(obj).contains(&req.page) {
                            return Ok(rejected);
                        }
                        added.push((obj.clone(), target.home(obj)));
                    }
                    if !new.contains_key(obj) {
                        removed.push(obj.clone());
                    }
                }
                if matches!(req.operation, Operation::Arrange { .. }) {
                    let ordering =
                        |idx: &ObjectIndex| idx.entries().map(|r| r.id.clone()).collect::<Vec<_>>();
                    let b = ordering(&before);
                    let n = ordering(&after);
                    if b.len() != n.len()
                        || b.iter()
                            .zip(n.iter())
                            .filter(|(x, y)| x != y)
                            .flat_map(|(x, y)| [x, y])
                            .any(|x| {
                                !owns(x)
                                    || space.locked(&req.assignment, &a.document, x, &c.home(x))
                            })
                    {
                        return Ok(rejected);
                    }
                }
                let hash = snapshot(&after, &staged, &target, a, &req.page, blobs)?;
                if create && !added.iter().any(|(obj, _)| obj == id) {
                    return Ok(rejected);
                }
                ed.apply_external("collaboration", edits)
                    .map_err(|e| io::Error::other(e.to_string()))?;
                let owners = space.owners.entry(a.document.clone()).or_default();
                if create {
                    // Nested identities travel with the outer edit unit. Their
                    // original grant survives deletion, which prevents reuse.
                    let grant = space.granted.entry(req.assignment.clone()).or_default();
                    for child in created_ids {
                        grant.insert(child, target.home(id));
                    }
                }
                for obj in removed {
                    owners.remove(&obj);
                }
                for (obj, pages) in added {
                    owners.insert(obj.clone(), req.assignment.clone());
                    space
                        .granted
                        .entry(req.assignment.clone())
                        .or_default()
                        .insert(obj, pages);
                }
                space
                    .transition(&req.assignment, Event::Edit)
                    .map_err(|e| io::Error::other(e.to_string()))?;
                self.issued.entry(key(&(&space.id, device, &req.assignment, &req.page))?).or_default().insert(hash.clone());
                Receipt::Accepted(hash)
            };
            Ok(result)
        })()?;
        self.ledger.receipts.insert(
            request,
            Recorded {
                fingerprint,
                receipt: result.clone(),
            },
        );
        Ok(result)
    }
}
