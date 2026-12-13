use super::{
    catalog::Catalog,
    permission::{Resources, permits},
    space::{Event, Permission, Space},
    xml,
};
use crate::store::blobs::{BlobStore, Digest, verified};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub document: String,
    pub object: String,
    pub assignment: String,
    pub base: Digest,
    pub xml: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Reason {
    Xml(xml::XmlError),
    Device,
    Ownership,
    Permission,
    UnknownBase,
    ReusedRequest,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Receipt {
    Rejected(Reason),
    Accepted(Digest),
    Already(Digest),
    Pending { conflict: Digest },
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ConflictKind {
    Concurrent,
    Locked,
    AssignmentEnded,
    DeletedObject,
    DeletedPage,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Conflict {
    #[serde(default)]
    pub layout: Option<bool>,
    pub document: String,
    pub object: String,
    pub assignment: String,
    pub device: String,
    pub kind: ConflictKind,
    pub base: Digest,
    pub host: Option<Digest>,
    pub incoming: Digest,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recorded {
    pub fingerprint: Digest,
    pub receipt: Receipt,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Ledger {
    pub conflicts: BTreeMap<Digest, Conflict>,
    pub receipts: BTreeMap<Digest, Recorded>,
}

pub struct HostView<'a> {
    pub review_overlap: bool,
    pub space: &'a mut Space,
    pub catalog: &'a Catalog,
    pub resources: &'a Resources,
    /// Host-issued baselines for this authenticated device and object, including offline versions.
    pub issued: &'a std::collections::BTreeSet<Digest>,
    pub current: Option<Digest>,
}

/// Reference numbers `after` names that `before` does not (`None`: not a reference number).
fn introduced(before: &str, after: &str) -> Vec<Option<u64>> {
    let known = super::working_copy::reference_ids(before);
    super::working_copy::reference_ids(after)
        .difference(&known)
        .map(|id| id.strip_prefix('r').and_then(|n| u64::from_str_radix(n, 16).ok()))
        .collect()
}
/// A change that switches to a reference a participant device uploaded (8.9).
pub(crate) fn names_new_version(before: &str, after: &str) -> bool {
    introduced(before, after).iter().any(|n| n.is_some_and(|n| n >= FIRST_DEVICE_ID))
}
/// 8.9: a link that starts naming a participant reference must name one from the sending
/// device's own range. Such ids exist on the host only after that device uploaded the file
/// and the host checked its hash and size (`asset.commit`); `links_available` confirms the
/// verified bytes. Host references (below the first device range) keep the earlier rule.
fn own_references(before: &str, after: &str, actor: &super::space::Device) -> bool {
    introduced(before, after)
        .iter()
        .all(|n| n.is_some_and(|n| n < FIRST_DEVICE_ID || actor.ids().contains(&n)))
}
/// Device ranges start at slot 1 (`Device::ids`); the host keeps the ids below.
const FIRST_DEVICE_ID: u64 = 1 << 40;

/// 7.6 steps 1–2 for one object change: the format check (5.1) of the proposed XML against the
/// host-issued base, then the permission check. A pure function of its inputs, so the
/// measurement of real documents (`tests/real_documents.rs`) runs the very same decision.
pub fn inspect(
    original: &str,
    proposed: &str,
    object: &str,
    permission: Permission,
    resources: &Resources,
    blobs: &dyn BlobStore,
) -> Result<(), Reason> {
    let assets = &resources.assets;
    // The base was issued by the host (its own bytes, made portable by the working copy): it
    // vouches for the names and values it holds, and only for those (5.1 rule b).
    let base = folio_edit::xml::Index::scan(original).ok();
    let base = base.as_ref().map(|ix| (original, ix));
    let reason = match xml::validate(proposed, object, assets, base) {
        Ok(after) => {
            if !xml::links_available(proposed, &after, assets, blobs) {
                return Err(Reason::Xml(xml::XmlError::Link));
            }
            let Some((_, before)) = base else {
                return Err(Reason::Permission);
            };
            if permits((original, before), (proposed, &after), permission, resources) {
                return Ok(());
            }
            Reason::Permission
        }
        Err(e) => Reason::Xml(e),
    };
    // Fitting changes effective resolution and crop along with the transform. Require
    // the same exact frame check whether the general vocabulary recognized it or not.
    if permission == Permission::Text {
        return Err(reason);
    }
    let Some(before) = super::image_fit::fitted_base(original, proposed, object, assets) else {
        return Err(reason);
    };
    let Ok(after) = folio_edit::xml::Index::scan(proposed) else {
        return Err(reason);
    };
    if !xml::links_available(original, &before, assets, blobs)
        || !xml::links_available(proposed, &after, assets, blobs)
    {
        return Err(Reason::Xml(xml::XmlError::Link));
    }
    Ok(())
}

impl Change {
    pub(crate) fn fingerprint(&self, review_overlap: bool) -> io::Result<Digest> {
        let bytes = if review_overlap {
            serde_json::to_vec(&("reviewOverlap", self))?
        } else {
            serde_json::to_vec(self)?
        };
        Ok(Digest::of(&bytes))
    }
}
impl Ledger {
    /// The engine holds the document queue during this call. Layout changes require
    /// a host-side placement calculation against the proposed geometry.
    pub fn receive(
        &mut self,
        device: &str,
        request: &str,
        change: &Change,
        view: HostView<'_>,
        blobs: &mut dyn BlobStore,
        within_assignment: impl FnOnce(&str) -> bool,
        apply: impl FnOnce(&str) -> io::Result<()>,
    ) -> io::Result<Receipt> {
        let key = Digest::of(&serde_json::to_vec(&(&view.space.id, device, request))?);
        let fingerprint = change.fingerprint(view.review_overlap)?;
        if let Some(old) = self.receipts.get(&key) {
            if !view.space.devices.get(device).is_some_and(|d| d.allowed) {
                return Ok(Receipt::Rejected(Reason::Device));
            }
            return Ok(if old.fingerprint == fingerprint {
                old.receipt.clone()
            } else {
                Receipt::Rejected(Reason::ReusedRequest)
            });
        }
        let result = (|| {
            use Receipt::*;
            let Some(actor) = view.space.devices.get(device).filter(|d| d.allowed) else {
                return Ok(Rejected(Reason::Device));
            };
            let Some(a) = view.space.assignments.get(&change.assignment) else {
                return Ok(Rejected(Reason::Ownership));
            };
            if a.person != actor.person
                || a.document != change.document
                || view.catalog.document != a.document
                || !view
                    .space
                    .granted
                    .get(&change.assignment)
                    .is_some_and(|g| g.contains_key(&change.object))
            {
                return Ok(Rejected(Reason::Ownership));
            }
            if !view.issued.contains(&change.base) {
                return Ok(Rejected(Reason::UnknownBase));
            }
            let original = verified(blobs, &change.base)?;
            let original = std::str::from_utf8(&original).map_err(io::Error::other)?;
            let threads = view.space.kept.get(&a.document);
            let kept_story = threads.and_then(|m| m.get(&change.object)).is_some_and(|t| t.ranges.contains_key(&change.assignment));
            let permission = if kept_story { Permission::Text } else { a.permission };
            if let Err(reason) = inspect(original, &change.xml, &change.object, permission, view.resources, blobs) {
                return Ok(Rejected(reason));
            }
            if kept_story && !super::thread::tracking::preserves(original, &change.xml) {
                return Ok(Rejected(Reason::Permission));
            }
            if !own_references(original, &change.xml, actor) {
                return Ok(Rejected(Reason::Xml(xml::XmlError::Link)));
            }
            let pages = view.catalog.objects.get(&change.object);
            let owner = view
                .space
                .owners
                .get(&a.document)
                .and_then(|objects| objects.get(&change.object));
            // 16-23: a kept story is shared by the assignments that hold its ranges; a kept
            // frame is owned as usual but its thread links are locked. `within_assignment`
            // puts the range back (or checks the links) and refuses any other change.
            let kept = kept_story || threads.is_some_and(|m| m.values().any(|t| t.ranges.get(&change.assignment).is_some_and(|r| r.frames.contains(&change.object))));
            let home = if kept_story { a.pages.clone() } else { view.catalog.home(&change.object) };
            let conflict = if !a.active() {
                Some(ConflictKind::AssignmentEnded)
            } else if !view.space.granted[&change.assignment][&change.object]
                .is_subset(&view.catalog.pages)
            {
                Some(ConflictKind::DeletedPage)
            } else if view.current.is_none()
                && (owner == Some(&change.assignment) || (owner.is_none() && pages.is_none()))
            {
                Some(ConflictKind::DeletedObject)
            } else if !kept_story
                && (owner != Some(&change.assignment)
                    || !(view.catalog.visible(&change.object, &a.pages)
                        || view.catalog.writable(&change.object, &a.pages)))
            {
                return Ok(Rejected(Reason::Ownership));
            } else if (a.permission == Permission::Layout || kept) && !within_assignment(&change.xml) {
                return Ok(Rejected(Reason::Permission));
            } else if view.space.locked(
                &change.assignment,
                &a.document,
                &change.object,
                &home,
            ) {
                Some(ConflictKind::Locked)
            } else {
                None
            };
            let incoming = Digest::of(change.xml.as_bytes());
            let conflict = match conflict {
                Some(kind) => Some(kind),
                None if view.current.as_ref() == Some(&incoming) => {
                    if change.base != incoming {
                        view.space
                            .transition(&change.assignment, Event::Edit)
                            .map_err(io::Error::other)?;
                    }
                    return Ok(Already(incoming));
                }
                None if !view.review_overlap && view.current.as_ref() == Some(&change.base) => None,
                None => Some(ConflictKind::Concurrent),
            };
            let saved = blobs.put(change.xml.as_bytes())?;
            if saved != incoming {
                return Err(io::Error::other("blobHashMismatch"));
            }
            if let Some(kind) = conflict {
                if let Some(digest) = &view.current {
                    verified(blobs, digest)?;
                }
                self.conflicts.insert(
                    key.clone(),
                    Conflict {
                        layout: Some(false),
                        document: a.document.clone(),
                        object: change.object.clone(),
                        assignment: change.assignment.clone(),
                        device: device.into(),
                        kind,
                        base: change.base.clone(),
                        host: view.current,
                        incoming,
                    },
                );
                return Ok(Pending {
                    conflict: key.clone(),
                });
            }
            apply(&change.xml)?;
            view.space
                .transition(&change.assignment, Event::Edit)
                .map_err(io::Error::other)?;
            Ok(Accepted(incoming))
        })()?;
        self.receipts.insert(
            key,
            Recorded {
                fingerprint,
                receipt: result.clone(),
            },
        );
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting_an_issued_image_preserves_the_frame() {
        let base = r#"<Rectangle Self="u1" ItemTransform="1 0 0 1 0 0"><FrameFittingOption FittingOnEmptyFrame="Proportionally"/><Image EffectivePpi="276 276" ItemTransform="1 0 0 1 3 4"/></Rectangle>"#;
        let fit = base.replace("276", "203").replace("Proportionally", "FillProportionally")
            .replace("1 0 0 1 3 4", "2 0 0 2 5 6");
        let check = |xml: &str, permission| inspect(
            base, xml, "u1", permission, &Resources::default(),
            &crate::store::blobs::MemoryBlobs::default(),
        );
        assert!(check(&fit, Permission::TextImages).is_ok());
        assert!(check(&fit, Permission::Text).is_err());
        assert!(check(&fit.replace("1 0 0 1 0 0", "1 0 0 1 5 6"), Permission::TextImages).is_err());
        assert!(check(&fit.replace("203", "-1"), Permission::TextImages).is_err());
    }

    #[test]
    fn a_new_link_names_the_sending_device_range_or_a_host_reference() {
        let mut space = Space::default();
        space.people.insert("p".into(), Default::default());
        for d in ["one", "two"] {
            space.register_device(d, "p", d.into(), "test".into(), 0, true).unwrap();
        }
        let (one, two) = (&space.devices["one"], &space.devices["two"]);
        let at = |n: u64| format!(r#"<Rectangle Self="u1"><Image><Link LinkResourceURI="folio:ref/r{n:x}"/></Image></Rectangle>"#);
        let base = at(0x1a);
        let mine = at(*one.ids().start() + 2);
        let theirs = at(*two.ids().start() + 2);
        assert!(own_references(&base, &mine, one) && names_new_version(&base, &mine));
        assert!(!own_references(&base, &theirs, one) && own_references(&base, &theirs, two));
        // Undoing back to a host reference stays the earlier rule and is no new version.
        assert!(own_references(&mine, &base, one) && !names_new_version(&mine, &base));
        assert!(!own_references(&base, &base.replace("r1a", "rzz"), one));
        assert!(!own_references(&base, &base.replace("r1a", "r1ffffffffffffffff"), one));
    }
}
