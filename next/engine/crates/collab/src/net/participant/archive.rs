//! Store the projected document in the working copy's content-addressed history.
use super::*;
use crate::net::working_copy;
use folio_history::{Hash, Metadata, Part, Snapshot, Store, VersionKind};
use std::collections::BTreeMap;

fn stream(state: &Value, doc: &str) -> io::Result<String> {
    if state["closed"] == true || state["projectRestored"] == true {
        return Err(missing());
    }
    let token: Hash =
        serde_json::from_value(state["historyScopes"][doc].clone()).map_err(|_| missing())?;
    Ok(format!("archive-{token}"))
}
fn cached(store: &Store, key: &str) -> io::Result<BTreeMap<Hash, (Hash, Value)>> {
    let mut versions = BTreeMap::new();
    for (_, id) in store.referenced_versions(key)? {
        let meta = store.version(&id)?.revision.meta;
        let row: Value = serde_json::from_str(&meta.note)?;
        let host: Hash = serde_json::from_value(row["id"].clone())?;
        versions.insert(host, (id, row));
    }
    Ok(versions)
}
/// Resolve an external version reference against the most recent authenticated
/// permissions, including updates delivered by the encrypted offline mailbox.
pub fn resolve(
    root: &Path,
    settings: &Path,
    doc: &str,
    host: &Hash,
    store: &Store,
) -> io::Result<Hash> {
    let project = folio_project::manifest::load(root).map_err(io::Error::other)?;
    let info = project.file.extra.get("collab").ok_or_else(missing)?;
    if info["document"] != doc {
        return Err(missing());
    }
    let state = super::access::read(&super::access::snapshot_path(root, settings, info)?)?;
    cached(store, &stream(&state, doc)?)?
        .remove(host)
        .map(|p| p.0)
        .ok_or_else(missing)
}
impl Running {
    pub(super) fn archive(
        &self,
        root: &Path,
        state: &Value,
        name: &str,
        req: &Value,
    ) -> io::Result<Value> {
        let doc = field(req, "document")?;
        let space = super::super::host::space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        if !working_copy::installed(&self.root, root, &space, &person)
            || root.file_name().and_then(|n| n.to_str())
                != Some(&folio_project::hash::sha256_bytes(doc.as_bytes()))
        {
            return Err(missing());
        }
        let key = stream(state, doc)?;
        let scope = &state["historyScopes"][doc];
        if req.get("scope").is_some_and(|s| s != scope) {
            return Err(missing());
        }
        let store = Store::open(root, &self.settings)?;
        let list = name == "collab.history.list";
        let host = if list {
            None
        } else {
            Some(serde_json::from_value::<Hash>(req["version"].clone())?)
        };
        let existing = cached(&store, &key)?;
        let online = state["connected"] == true;
        if !online {
            if let Some(h) = host {
                let (_, row) = existing.get(&h).ok_or_else(missing)?;
                return Ok(json!({"row":row,"online":false}));
            }
            let mut rows: Vec<_> = existing.into_values().map(|(_, r)| r).collect();
            rows.sort_by_key(|v| std::cmp::Reverse(v["sequence"].as_u64()));
            return Ok(json!({"versions":rows,"online":false}));
        }
        let known = host.as_ref().is_some_and(|id| existing.contains_key(id));
        let request =
            json!({"cmd":name,"document":doc,"scope":scope,"version":host,"cached":known});
        let (answer, reply) = oneshot::channel();
        self.sender
            .try_send(Request::Archive {
                body: request,
                answer,
            })
            .map_err(io::Error::other)?;
        let bytes = self.runtime.block_on(reply).map_err(io::Error::other)??;

        let guard = self.snapshot.lock().map_err(|_| missing())?;
        if stream(&guard, doc)? != key {
            return Err(missing());
        }
        if let Some(h) = host {
            let crate::model::working_copy::archive::Packet {
                row,
                parts,
                assets: files,
            } = ciborium::from_reader(bytes.as_slice()).map_err(io::Error::other)?;
            if row["id"] != h.as_str() {
                return Err(missing());
            }
            // Concurrent downloads may have completed while this response was in transit.
            if !known && !cached(&store, &key)?.contains_key(&h) {
                let mut assets = BTreeMap::new();
                for (path, data) in files {
                    let data = data.into_bytes().map_err(|_| missing())?;
                    let hash = Hash::of(&data);
                    if path != format!("assets/{hash}") {
                        return Err(missing());
                    }
                    assets.insert(path, store.archive_blob(&data)?);
                }
                let parents = store
                    .referenced_versions(&key)?
                    .pop()
                    .map(|(_, id)| id)
                    .into_iter()
                    .collect();
                let meta = Metadata {
                    document: key,
                    utc_seconds: super::super::host::now() as i64,
                    offset_minutes: 0,
                    authors: vec![],
                    kind: VersionKind::Auto,
                    name: String::new(),
                    note: row.to_string(),
                    release: None,
                    changes: vec![],
                };
                store.save(
                    &Snapshot {
                        meta,
                        parents,
                        parts: parts
                            .into_iter()
                            .map(|(k, s)| (k, Part::Bytes(s.into_bytes().into())))
                            .collect(),
                        assets,
                        fonts: vec![],
                    },
                    None,
                )?;
            }
            return Ok(json!({"row":row,"online":true}));
        }
        let mut reply: Value = serde_json::from_slice(&bytes)?;
        reply["online"] = json!(true);
        Ok(reply)
    }
}
pub(super) async fn request(link: &mut Link, req: &Value) -> io::Result<Vec<u8>> {
    match link {
        Link::Direct(c) => projection::request(c, req).await,
        Link::Relay(c) => projection::request(c, req).await,
    }
}
