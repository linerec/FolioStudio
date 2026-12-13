//! The relay never releases a local edit. Only the pinned host can confirm it.
use super::{Route, field, missing, random};
use crate::store::journal::child;
use folio_collab_proto::{
    device::DeviceKeys,
    envelope::Address,
    relay::mail::OWNER_MAILBOX,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub id: [u8; 16],
    pub body: Value,
    pub wire: Option<Vec<u8>>,
    pub deposited: bool,
    #[serde(skip)]
    expires_at: Option<i64>,
    #[serde(skip)]
    expiry_checked: Option<std::time::Instant>,
    pub blocked: bool,
    #[serde(default)]
    automatic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<super::new_version::PendingVersion>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    accepted: bool,
}
impl Entry {
    pub fn asset(&self)->io::Result<Option<super::super::mail_asset::Transfer>> {
        self.body.get("transfer").filter(|_|self.body["cmd"]=="asset.queued").cloned()
            .map(serde_json::from_value).transpose().map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_edit_can_use_reserved_space_after_asset_is_refused() -> io::Result<()> {
        let base = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(folio_project::util::uuid_v4());
        let root = base.join("project");
        fs::create_dir_all(&root)?;
        let open = || Outgoing::open(&root, "space", "device", "person");
        let mut queue = open()?;
        let asset = Entry {
            id: [1; 16],
            body: json!({"cmd":"asset.queued"}),
            wire: None,
            deposited: false,
            expires_at: None,
            expiry_checked: None,
            blocked: false,
            automatic: false,
            accepted: false,
            version: None,
        };
        let edit = Entry {
            id: [2; 16],
            body: json!({"cmd":"collab.push"}),
            wire: Some(vec![7; 32]),
            ..asset.clone()
        };
        queue.replace(vec![asset.clone()])?;
        // The injected mailbox has 32 free bytes. A failed reservation never
        // acknowledges the local entry. A new edit arrives before the retry.
        let deposit = |entry: &Entry| {
            if entry.wire.as_ref().is_some_and(|wire| wire.len() <= 32) {
                Ok(())
            } else {
                Err(io::ErrorKind::StorageFull)
            }
        };
        assert_eq!(deposit(&queue.first(true).unwrap()), Err(io::ErrorKind::StorageFull));
        queue.replace(vec![asset.clone(), edit.clone()])?;
        drop(queue);
        let mut queue = open()?;
        let next = queue.first(true).unwrap();
        assert_eq!(next.id, edit.id);
        deposit(&next).unwrap();
        queue.deposited(next.id)?;
        assert_eq!(queue.next_expiry(), Some(next.id));
        queue.set_expiry(next.id, 1_800_000_000);
        assert_eq!(queue.status()["expiresAt"], 1_800_000_000);
        assert_eq!(queue.next_expiry(), None);
        assert_eq!(queue.first(true).unwrap().id, asset.id);
        assert!(queue.has(edit.id));
        queue.confirm(edit.id, true, None)?;
        assert!(queue.has(asset.id));
        assert!(!queue.has(edit.id));
        fs::remove_dir_all(base)
    }
}
pub(super) struct Outgoing {
    path: PathBuf,
    entries: Vec<Entry>,
    copies: PathBuf,
    /// Counts the host's acceptances of this device's own edits in this run. The host's
    /// projection of an accepted object can become known only after the acceptance, without
    /// another document change; the update loop asks again when this moves.
    acknowledged: u64,
}
impl Outgoing {
    pub fn open(root: &Path, space: &str, device: &str, person: &str) -> io::Result<Self> {
        let base = child(
            &child(&child(root, ".folio", true)?, "collab", true)?,
            space,
            true,
        )?;
        let path = child(&base, &format!("outgoing-{device}.json"), false)?;
        let entries = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Self { path, entries, copies: super::super::working_copy::parent(root,space,person)?, acknowledged: 0 })
    }
    fn replace(&mut self, entries: Vec<Entry>) -> io::Result<()> {
        folio_project::atomic::write_bytes(&self.path, &serde_json::to_vec(&entries)?)?;
        self.entries = entries;
        Ok(())
    }
    pub fn pending(&self) -> usize {
        self.entries.iter().filter(|entry| !entry.accepted).count()
    }
    pub fn acknowledged(&self) -> u64 {
        self.acknowledged
    }
    pub fn status(&self) -> Value {
        json!({"pending":self.pending(),"deposited":self.entries.iter().filter(|e|e.deposited && !e.accepted).count(),
            "expiresAt":self.entries.iter().filter_map(|e|e.expires_at).min(),
            "needsAttention":self.entries.iter().filter(|e|e.blocked).count()})
    }
    pub fn next_expiry(&mut self) -> Option<[u8; 16]> {
        let entry = self.entries.iter_mut()
            .filter(|e| e.deposited && !e.accepted && e.expires_at.is_none())
            .min_by_key(|e| e.expiry_checked)?;
        if entry.expiry_checked.is_some_and(|t| t.elapsed().as_secs() < 300) {
            return None;
        }
        entry.expiry_checked = Some(std::time::Instant::now());
        Some(entry.id)
    }
    pub fn set_expiry(&mut self, id: [u8; 16], expires: i64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.expires_at = Some(expires);
        }
    }
    pub fn first(&self, mail: bool) -> Option<Entry> {
        let available = self.entries.iter().filter(|e| !e.blocked && !e.accepted);
        if !mail {
            return available.into_iter().next().cloned();
        }
        let mut waiting = available.filter(|e| !e.deposited);
        // A full asset reservation must still leave the relay's small-message reserve usable.
        waiting.clone().find(|e|e.wire.is_some())
            .or_else(||waiting.find(|e|e.body["cmd"]=="asset.queued")).cloned()
    }
    pub fn has(&self,id:[u8;16])->bool {self.entries.iter().any(|e|e.id==id)}
    pub fn finished_versions(&self) -> Vec<([u8; 16], bool, super::new_version::PendingVersion)> {
        self.entries.iter().filter(|e| e.accepted || e.blocked)
            .filter_map(|e| Some((e.id, e.accepted, e.version.clone()?))).collect()
    }
    pub fn applied_version(&mut self, id: [u8; 16]) -> io::Result<()> {
        let mut next = self.entries.clone();
        if let Some(e) = next.iter_mut().find(|e| e.id == id && e.version.is_some()) {
            e.version = None;
            if e.accepted { next.retain(|e| e.id != id); }
            self.replace(next)?;
        }
        Ok(())
    }
    pub fn add_asset(&mut self, route:&Route, keys:&DeviceKeys, body:Value, version:Option<super::new_version::PendingVersion>) -> io::Result<Entry> {
        self.insert(route, keys, body, false, version)
    }
    pub fn add_copy(&mut self,route:&Route,keys:&DeviceKeys,body:Value)->io::Result<Entry> {
        self.insert(route,keys,body,true,None)
    }
    pub fn add(&mut self,route:&Route,keys:&DeviceKeys,body:Value)->io::Result<Entry> {
        self.insert(route,keys,body,false,None)
    }
    fn insert(&mut self, route: &Route, keys: &DeviceKeys, mut body: Value, automatic:bool, version:Option<super::new_version::PendingVersion>) -> io::Result<Entry> {
        let map = body.as_object_mut().ok_or_else(missing)?;
        map.remove("id");
        if matches!(map.get("cmd").and_then(Value::as_str), Some("collab.chat.send" | "collab.chat.markRead"))
            && !map.contains_key("request")
        {
            map.insert(
                "request".into(),
                json!(folio_project::util::hex(&random::<16>()?)),
            );
        }
        let id = if body["cmd"] == "collab.submit" {
            let digest = folio_project::hash::sha256_bytes(&serde_json::to_vec(&body)?);
            super::hex_bytes(&digest[..32])?
        } else {
            super::hex_bytes(field(&body, "request")?)?
        };
        if let Some(old) = self.entries.iter().find(|e| e.id == id) {
            if old.body != body {
                return Err(missing());
            }
            return Ok(old.clone());
        }
        let plaintext = serde_json::to_vec(&body)?;
        if self.entries.len() >= 256
            || plaintext.len() > folio_collab_proto::session::MAX_PLAINTEXT
            || self
                .entries
                .iter()
                .map(|e| {
                    e.wire
                        .as_ref()
                        .map_or_else(|| e.body.to_string().len(), Vec::len)
                })
                .sum::<usize>()
                + plaintext.len()
                > 16 * 1024 * 1024
        {
            return Err(io::Error::other("전송 대기 공간이 부족합니다."));
        }
        // A request larger than one envelope is mailed in sealed pieces (mail_pieces).
        let wire = if body["cmd"] != "asset.queued" && plaintext.len() <= super::super::mail_pieces::MAX_PLAINTEXT {
            let address = Address {
                space: route.invite.space,
                sender: route.invite.person,
                recipient: OWNER_MAILBOX,
                message: id,
            };
            Some(super::super::mail_pieces::seal(&address, keys, &route.host, &plaintext)?)
        } else {
            None
        };
        let entry = Entry {
            id,
            body,
            wire,
            deposited: false,
            expires_at: None,
            expiry_checked: None,
            blocked: false,
            automatic,
            version,
            accepted: false,
        };
        let mut entries = self.entries.clone();
        entries.push(entry.clone());
        self.replace(entries)?;
        Ok(entry)
    }
    pub fn deposited(&mut self, id: [u8; 16]) -> io::Result<()> {
        let mut entries = self.entries.clone();
        if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
            e.deposited = true
        }
        self.replace(entries)
    }
    pub fn confirm(&mut self, id: [u8; 16], accepted: bool, receipt: Option<&Value>) -> io::Result<()> {
        let mut entries = self.entries.clone();
        if accepted {
            if let Some(entry)=entries.iter().find(|e|e.id==id && e.automatic) {
                let document=field(&entry.body["change"],"document")?;
                let name=folio_project::hash::sha256_bytes(document.as_bytes());
                if !self.copies.join(&name).is_dir(){return Err(missing())}
                let root=child(&self.copies,&name,true)?;
                super::batch::acknowledge(&root,&entry.body,receipt.ok_or_else(missing)?)?;
                self.acknowledged += 1;
            }
            if let Some(e) = entries.iter_mut().find(|e| e.id == id && e.version.is_some()) {
                e.accepted = true;
                e.blocked = false;
                e.expires_at = None;
            } else {
                entries.retain(|e| e.id != id)
            }
        } else if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
            e.blocked = true
        }
        self.replace(entries)
    }
}
