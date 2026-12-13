use super::*;
use crate::{
    model::space::Permission,
    net::{assets, connection::Channel},
};
use folio_collab_proto::transport::Transport;
use folio_project::format::Reference;

async fn ask(shared: Arc<Shared>, device: String, req: Value) -> io::Result<Value> {
    tokio::task::spawn_blocking(move || submit(&shared, &device, &req)).await?
}

pub(in crate::net::host) async fn upload<T: Transport>(
    channel: &mut Channel<T>,
    shared: Arc<Shared>,
    device: &str,
    request: &Value,
) -> io::Result<()> {
    let Ok((req, reference)) = authorize(shared.clone(), device, request).await else {
        return channel.send(br#"{"ok":false}"#).await;
    };
    channel.send(br#"{"ok":true}"#).await?;
    let root = shared.root.clone();
    let monitor = shared.files.clone();
    assets::receive(channel, &root, &reference, request["bytes"].as_u64().ok_or_else(missing)?,
        |receiver, reference| monitor.finish_transfer(receiver, reference),
        |updated| commit(shared, device, req, updated)).await
}

// Construct internal engine requests here for both live and mailbox transfers.
pub(in crate::net::host) async fn authorize(shared:Arc<Shared>,device:&str,request:&Value)->io::Result<(Value,Reference)>{
    let req=json!({"cmd":"asset.authorize","document":request["document"],"assignment":request["assignment"],
        "object":request["object"],"reference":request["reference"],"hash":request["hash"],"bytes":request["bytes"],
        "replaces":request["replaces"]});
    let reference=ask(shared,device.into(),req.clone()).await?;
    Ok((req,serde_json::from_value(reference)?))
}
pub(in crate::net::host) async fn commit(shared:Arc<Shared>,device:&str,mut req:Value,updated:Reference)->io::Result<()>{
    let mut target = shared.storage()?.journal.blobs()?;
    let source = folio_project::paths::checked_project_path(&shared.root,updated.path.as_ref().ok_or_else(missing)?.as_str())
        .map_err(io::Error::other)?;
    let hash=Digest::try_from(updated.sha256.clone().ok_or_else(missing)?).map_err(io::Error::other)?;
    let count=updated.bytes.ok_or_else(missing)?;
    tokio::task::spawn_blocking(move || {
        if target.contains_verified(&hash) {
            let (actual, bytes) = folio_project::hash::sha256_file(&source)?;
            if actual != hash.as_str() || bytes != count {
                return Err(io::Error::new(io::ErrorKind::InvalidData, missing()));
            }
        } else {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(source)?.take(count.saturating_add(1)).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != count || Digest::of(&bytes) != hash {
                return Err(io::Error::new(io::ErrorKind::InvalidData, missing()));
            }
            target.put(&bytes)?;
        }
        Ok::<_,io::Error>(())
    }).await??;
    req["cmd"]=json!("asset.commit");
    req["updated"]=serde_json::to_value(updated)?;
    ask(shared,device.into(),req).await?;
    Ok(())
}

impl Job {
    /// The object an asset request is for.
    pub fn object(&self) -> Option<&str> {
        self.request["object"].as_str()
    }
    pub fn is_asset(&self) -> bool {
        matches!(
            self.request["cmd"].as_str(),
            Some("asset.authorize" | "asset.commit")
        )
    }
    pub fn asset(
        &self,
        catalog: &Catalog,
        references: &[Reference],
        replaced: Option<&str>,
        publish: impl FnOnce(Reference) -> io::Result<()>,
    ) -> io::Result<Value> {
        let store = self.shared.storage()?;
        store.usable()?;
        let space = &store.record.state.space;
        let req = &self.request;
        let id = field(req, "reference")?;
        let slot = id
            .strip_prefix('r')
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or_else(missing)?;
        let device = space
            .devices
            .get(&self.device)
            .filter(|d| d.allowed && d.ids().contains(&slot))
            .ok_or_else(missing)?;
        let assignment = field(req, "assignment")?;
        let object = field(req, "object")?;
        let a = space.assignments.get(assignment).ok_or_else(missing)?;
        if id != format!("r{slot:x}")
            || a.person != device.person
            || !a.active()
            || a.permission == Permission::Text
            || a.document != catalog.document
            || field(req, "document")? != catalog.document
            || !(catalog.visible(object, &a.pages) || catalog.writable(object, &a.pages))
            || space
                .owners
                .get(&a.document)
                .and_then(|v| v.get(object))
                .map(String::as_str)
                != Some(assignment)
        {
            return Err(missing());
        }
        let hash = field(req, "hash")?;
        Digest::try_from(hash.to_owned()).map_err(|_| missing())?;
        let size = req["bytes"]
            .as_u64()
            .filter(|v| *v <= 512 * 1024 * 1024)
            .ok_or_else(missing)?;
        let existing = references.iter().find(|r| r.id == id);
        if existing.and_then(|r| r.path.as_ref()).and_then(|p| store.record.deleted_assets.get(p.as_str())).is_some_and(|d| d.as_str() == hash) { return Err(missing()); }
        if existing.is_none()
            && space.locked(assignment, &a.document, object, &catalog.objects[object])
            || existing.is_some_and(|r| r.sha256.as_deref() != Some(hash) || r.bytes != Some(size))
        {
            return Err(missing());
        }
        if req["cmd"] == "asset.authorize" {
            return match existing {
                Some(r) => Ok(serde_json::to_value(r)?),
                None => {
                    // 8.9: a new version of a host picture is stored under that picture's name.
                    let stem = replaced
                        .filter(|old| req["replaces"].as_str() == Some(old))
                        .and_then(|old| references.iter().find(|r| r.id == old))
                        .and_then(|r| r.path.as_ref()?.file_name().rsplit_once('.').map(|(s, _)| s.to_owned()))
                        .filter(|s| !s.is_empty());
                    Ok(json!({"id":id,"kind":"link","sha256":hash,"bytes":size,"originalName":stem}))
                }
            };
        }
        let updated: Reference = serde_json::from_value(req["updated"].clone())?;
        if updated.id != id
            || updated.sha256.as_deref() != Some(hash)
            || updated.bytes != Some(size)
        {
            return Err(missing());
        }
        if let Some(old) = existing {
            if old.path != updated.path {
                return Err(missing());
            }
        } else {
            publish(updated.clone())?;
        }
        let mut registered = references.to_vec();
        if existing.is_none() {
            registered.push(updated);
        }
        self.shared.files.register(&catalog.document, &registered)?;
        Ok(json!({"stored":true}))
    }
}
