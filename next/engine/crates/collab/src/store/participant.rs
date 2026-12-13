use super::{
    blobs::{BlobStore, Digest},
    journal::{child, decode, encode, immutable, write},
};
use crate::model::{
    layout::Request,
    receive::{Change, Receipt},
    replica::Replica,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

/// Independent of the transport. Only a matching authenticated host receipt
/// releases the queued bytes. Putting a message into a relay never changes this state.
#[derive(Default, Serialize, Deserialize)]
pub struct Participant {
    pub replica: Replica,
    #[serde(default)]
    pub last_host: Option<crate::model::recovery::Revision>,
    /// The receipt identifies the exact conflict and bytes submitted from this device.
    #[serde(default)]
    pub(crate) reviews: BTreeMap<String, (Digest, Digest)>,
    /// Accepted objects may have been reverted on the host before our next projection.
    #[serde(default)]
    pub(crate) refresh: std::collections::BTreeSet<String>,
    outgoing: BTreeMap<String, Change>,
    #[serde(default)]
    layout_outgoing: BTreeMap<String, Request>,
    #[serde(default)]
    pub layout_heads: BTreeMap<String, BTreeMap<String, Digest>>,
}
impl Participant {
    /// A regressed host suspends synchronization. Only explicit recovery can
    /// adopt that checkpoint. Neither branch changes pending local edits.
    pub fn observe_host(
        &mut self,
        revision: crate::model::recovery::Revision,
        confirm_recovery: bool,
    ) -> bool {
        if !confirm_recovery
            && self
                .last_host
                .as_ref()
                .is_some_and(|r| revision.regressed_from(r))
        {
            return false;
        }
        self.last_host = Some(revision);
        true
    }
    pub fn queue(&mut self, request: &str, change: Change) -> io::Result<()> {
        if self.layout_outgoing.contains_key(request) {
            return Err(io::Error::other("requestAlreadyQueued"));
        }
        if let Some(old) = self.outgoing.get(request) {
            if serde_json::to_vec(old)? != serde_json::to_vec(&change)? {
                return Err(io::Error::other("requestAlreadyQueued"));
            }
        } else {
            self.outgoing.insert(request.into(), change);
        }
        Ok(())
    }
    pub fn queue_layout(&mut self, request: &str, edit: Request) -> io::Result<Digest> {
        let bytes = serde_json::to_vec(&edit)?;
        if self.outgoing.contains_key(request) {
            return Err(io::Error::other("requestAlreadyQueued"));
        }
        if let Some(old) = self.layout_outgoing.get(request) {
            if serde_json::to_vec(old)? != bytes {
                return Err(io::Error::other("requestAlreadyQueued"));
            }
        } else {
            self.layout_outgoing.insert(request.into(), edit);
        }
        Ok(Digest::of(&bytes))
    }
    pub fn pending_layout(&self) -> impl Iterator<Item = (&String, &Request)> {
        self.layout_outgoing.iter()
    }
    pub fn confirm_layout(
        &mut self,
        request: &str,
        sent: &Digest,
        receipt: &Receipt,
    ) -> io::Result<bool> {
        let Some(edit) = self.layout_outgoing.get(request) else {
            return Ok(false);
        };
        if Digest::of(&serde_json::to_vec(edit)?) != *sent {
            return Ok(false);
        }
        match receipt {
            Receipt::Accepted(head) | Receipt::Already(head) => {
                let heads = self
                    .layout_heads
                    .entry(edit.assignment.clone())
                    .or_default();
                if heads.get(&edit.page).is_none_or(|old| *old == edit.base) {
                    heads.insert(edit.page.clone(), head.clone());
                }
            }
            Receipt::Pending { .. } => {
                self.replica.waiting.insert(edit.operation.id().to_owned());
            }
            Receipt::Rejected(_) => return Ok(false),
        }
        self.layout_outgoing.remove(request);
        Ok(true)
    }
    pub fn pending(&self) -> impl Iterator<Item = (&String, &Change)> {
        self.outgoing.iter()
    }
    pub fn confirm(&mut self, request: &str, sent: &Digest, receipt: &Receipt) -> bool {
        let Some(change) = self.outgoing.get(request) else {
            return false;
        };
        if &Digest::of(change.xml.as_bytes()) != sent {
            return false;
        }
        match receipt {
            Receipt::Accepted(head) | Receipt::Already(head) if head == sent => {
                self.refresh.insert(change.object.clone());
                self.replica
                    .acknowledge(&change.object, &change.base, head.clone());
            }
            Receipt::Pending { conflict } => {
                self.reviews.insert(change.object.clone(), (conflict.clone(), sent.clone()));
                self.replica.waiting.insert(change.object.clone());
            }
            Receipt::Rejected(_) => return false, // the editor can export or correct this edit
            _ => return false,
        }
        self.outgoing.remove(request);
        true
    }
}

/// Participant-only state. The project manifest binds the space, so an incoming
/// message cannot select another project's storage directory.
pub struct ParticipantStore {
    root: PathBuf,
    blobs: PathBuf,
    recovery: PathBuf,
}
impl ParticipantStore {
    pub fn open(project: &Path) -> io::Result<Self> {
        let manifest = folio_project::manifest::load(project).map_err(io::Error::other)?;
        let identity = manifest
            .file
            .extra
            .get("collab")
            .ok_or_else(|| io::Error::other("missingCollaborationIdentity"))?;
        let space = identity["space"]
            .as_str()
            .filter(|_| identity["role"] == "participant")
            .ok_or_else(|| io::Error::other("invalidParticipantIdentity"))?;
        let internal = child(project, ".folio", true)?;
        let collab = child(&internal, "collab", true)?;
        let root = child(&collab, space, true)?;
        let blobs = child(&root, "blobs", true)?;
        // Keep the last acknowledged state beside the collaboration directory. This also
        // preserves queued operations and their request IDs across metadata loss.
        let copies = child(&internal, "copy-recovery", true)?;
        let recovery = child(&copies, Digest::of(manifest.id().as_bytes()).as_str(), false)?;
        Ok(Self { root, blobs, recovery })
    }
    pub fn save(&mut self, state: &Participant) -> io::Result<()> {
        let file = child(&self.root, "participant.json", false)?;
        let next = encode(state)?;
        match fs::read(&file) {
            Ok(old) if old != next && decode::<Participant>(&old).is_ok() => {
                write(&child(&self.root, "participant.json.prev", false)?, &old)?
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        write(&self.recovery, &next)?;
        write(&file, &next)
    }
    pub fn load(&self) -> io::Result<Participant> {
        let read = |n| decode(&fs::read(child(&self.root, n, false)?)?);
        read("participant.json").or_else(|primary| match read("participant.json.prev") {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(primary),
            other => other,
        })
    }
    pub(crate) fn checkpoint(&self) -> io::Result<Participant> {
        decode(&fs::read(&self.recovery)?)
    }
    pub(crate) fn rebuild(&mut self, original: Replica) -> io::Result<Participant> {
        match self.load() {
            Ok(state) => return Ok(state),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let state = match fs::read(&self.recovery) {
            Ok(bytes) => decode(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Participant {
                replica: original,
                ..Default::default()
            },
            Err(e) => return Err(e),
        };
        self.save(&state)?;
        Ok(state)
    }
}
impl BlobStore for ParticipantStore {
    fn put(&mut self, bytes: &[u8]) -> io::Result<Digest> {
        let key = Digest::of(bytes);
        immutable(&child(&self.blobs, key.as_str(), false)?, bytes)?;
        Ok(key)
    }
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>> {
        fs::read(child(&self.blobs, key.as_str(), false)?)
    }
}
