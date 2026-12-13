//! Access to the host's published history is bound to the current page grants.
use super::{Shared, field, missing};
use crate::{
    model::{space::Space, working_copy::archive},
    net::{connection::Channel, participant::projection},
};
use folio_collab_proto::transport::Transport;
use folio_history::{Hash, Store};
use folio_project::format;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub(super) fn scopes(space: &Space, person: &str) -> BTreeMap<String, String> {
    let mut docs: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (key, a) in &space.assignments {
        if a.person == person && a.active() && !a.pages.is_empty() {
            docs.entry(a.document.clone()).or_default().push((
                key,
                &a.pages,
                &a.reference_pages,
                &a.permission,
            ));
        }
    }
    docs.into_iter()
        .map(|(doc, rows)| {
            let token = Hash::of(
                &serde_json::to_vec(&(&space.id, person, &doc, rows)).expect("serializable grant"),
            );
            (doc, token.to_string())
        })
        .collect()
}
fn authorize(
    space: &Space,
    person: &str,
    device: &str,
    doc: &str,
    scope: &str,
) -> io::Result<BTreeSet<String>> {
    if !space.people.contains_key(person)
        || !space
            .devices
            .get(device)
            .is_some_and(|d| d.allowed && d.person == person)
        || scopes(space, person).get(doc).map(String::as_str) != Some(scope)
    {
        return Err(missing());
    }
    Ok(space
        .assignments
        .values()
        .filter(|a| a.person == person && a.document == doc && a.active())
        .flat_map(|a| a.pages.iter().cloned())
        .collect())
}
pub(super) async fn send<T: Transport>(
    channel: &mut Channel<T>,
    shared: &Shared,
    person: &str,
    device: &str,
    req: Value,
) -> io::Result<()> {
    let doc = field(&req, "document")?;
    let token = field(&req, "scope")?;
    let check = || {
        let storage = shared.storage()?;
        storage.usable()?;
        if storage.record.closing || storage.record.closed {
            return Err(missing());
        }
        let pages = authorize(&storage.record.state.space, person, device, doc, token)?;
        let head = storage
            .record
            .milestones
            .heads
            .get(doc)
            .cloned()
            .ok_or_else(missing)?;
        Ok((pages, head))
    };
    let (pages, (_, head)) = check()?;
    let store = Store::open(&shared.root, &shared.settings)?;
    let catalog = shared
        .archive_catalog
        .lock()
        .map_err(|_| missing())?
        .ok_or_else(missing)?;
    let wanted = req.get("version").and_then(Value::as_str);
    let get = field(&req, "cmd")? == "collab.history.get";
    if get && wanted.is_none() {
        return Err(missing());
    }
    let mut rows = Vec::new();
    let mut packet = None;
    let mut spread_pages = BTreeMap::new();
    for (id, version) in store.retained_ancestors(doc, &head)? {
        let rev = version.revision;
        if get && wanted != Some(id.as_str()) {
            continue;
        }
        let tree = store.tree(&rev.tree)?;
        let mut visible = BTreeSet::new();
        for (path, blob) in &tree.parts {
            if !path.starts_with("Spreads/") || !path.ends_with(".xml") {
                continue;
            }
            if !spread_pages.contains_key(blob) {
                let bytes = store.read_blob(blob)?;
                let xml = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
                let ix = folio_edit::xml::Index::scan(xml).map_err(io::Error::other)?;
                let ids = (0..ix.nodes.len())
                    .filter(|&n| ix.local(xml, n) == "Page")
                    .filter_map(|n| ix.value(xml, n, "Self"))
                    .filter(|id| pages.contains(id))
                    .collect::<BTreeSet<_>>();
                spread_pages.insert(blob.clone(), ids);
            }
            visible.extend(spread_pages[blob].iter().cloned());
        }
        if visible.is_empty() {
            continue;
        }
        let row = json!({"id":id,"sequence":rev.sequence,"utc_seconds":rev.meta.utc_seconds,"offset_minutes":rev.meta.offset_minutes,
            "kind":rev.meta.kind,"name":"","note":"","authors":[],"parents":[],"pages":visible,"host":true});
        if !get {
            rows.push(row);
            continue;
        }
        if req["cached"] == true {
            packet = Some(archive::Packet {
                row,
                parts: Default::default(),
                assets: Default::default(),
            });
            break;
        }
        let mut raw = store.restore(&id)?;
        let manifest = raw.remove(format::MANIFEST_PART).ok_or_else(missing)?;
        let xml = raw
            .into_iter()
            .filter(|(k, _)| k.ends_with(".xml"))
            .map(|(k, v)| {
                String::from_utf8(v)
                    .map(|s| (k, s))
                    .map_err(io::Error::other)
            })
            .collect::<io::Result<_>>()?;
        let editor = folio_edit::Editor::new(xml);
        let cat = catalog(doc, &editor)?;
        if !visible.is_subset(&cat.pages) {
            return Err(missing());
        }
        let mut projection = archive::parts(&editor, &cat, &pages)?;
        let mut m: format::DocManifest = serde_json::from_slice(&manifest)?;
        if m.id != doc {
            return Err(missing());
        }
        m.source = None;
        m.pins.clear();
        m.saved_lines = None;
        m.import_report = None;
        m.extra.clear();
        m.graphics.retain(|g| {
            projection.elements.contains(&g.self_id)
                && g.frame
                    .as_ref()
                    .is_none_or(|f| projection.elements.contains(f))
        });
        for g in &m.graphics {
            projection.references.extend(
                [&g.link, &g.preview, &g.embedded]
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
        }
        m.references.retain(|r| {
            projection.references.contains(&r.id)
                && matches!(
                    r.kind,
                    format::RefKind::Link | format::RefKind::Embedded | format::RefKind::Preview
                )
        });
        let mut assets = BTreeMap::new();
        for r in &mut m.references {
            r.hint = None;
            r.original_name = None;
            r.extra.clear();
            r.font = None;
            r.path = None;
            if let Some((path, hash)) = tree
                .assets
                .iter()
                .find(|(_, id)| Some(id.as_str()) == r.sha256.as_deref())
            {
                let dest = format!("assets/{hash}");
                r.path = Some(folio_project::RelPath::parse(&dest).map_err(io::Error::other)?);
                if !assets.contains_key(&dest) {
                    assets.insert(dest, ciborium::Value::Bytes(store.asset(path, hash)?));
                }
            }
        }
        projection
            .parts
            .insert(format::MANIFEST_PART.into(), serde_json::to_string(&m)?);
        packet = Some(archive::Packet {
            row,
            parts: projection.parts,
            assets,
        });
        break;
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["sequence"].as_u64()));
    let bytes = if get {
        let mut bytes = Vec::new();
        ciborium::into_writer(&packet.ok_or_else(missing)?, &mut bytes)
            .map_err(io::Error::other)?;
        bytes
    } else {
        serde_json::to_vec(&json!({"versions":rows}))?
    };
    projection::send(channel, &bytes, || check().map(|_| ())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::space::{Assignment, Permission, Phase};

    #[test]
    fn archive_requests_recheck_device_revocation_and_scope_changes() {
        let mut space = Space::default();
        space.id = "room".into();
        space.people.insert("p".into(), Default::default());
        space
            .register_device("device", "p", String::new(), String::new(), 0, true)
            .unwrap();
        let pages = BTreeSet::from(["one".to_string()]);
        let assignment = Assignment {
            person: "p".into(),
            document: "doc".into(),
            pages: pages.clone(),
            reference_pages: BTreeSet::from(["reference-only".into()]),
            permission: Permission::Layout,
            deadline: None,
            phase: Phase::Ready,
            edited_since_submission: false,
        };
        space.assignments.insert("grant".into(), assignment.clone());
        let scope = scopes(&space, "p")["doc"].clone();
        let request = |s: &Space| authorize(s, "p", "device", "doc", &scope);
        assert_eq!(request(&space).unwrap(), pages);
        assert_eq!(request(&space).unwrap(), pages);
        space
            .assignments
            .get_mut("grant")
            .unwrap()
            .pages
            .insert("two".into());
        assert!(request(&space).is_err());
        space
            .assignments
            .insert("grant".into(), assignment.clone())
            .unwrap();
        space.devices.get_mut("device").unwrap().allowed = false;
        assert!(request(&space).is_err());
        space.devices.get_mut("device").unwrap().allowed = true;
        space.assignments.get_mut("grant").unwrap().phase = Phase::Revoked;
        assert!(request(&space).is_err());
        space.assignments.insert("new-grant".into(), assignment);
        assert!(request(&space).is_err());
    }
}
