//! Typed contents of the host checkpoint, kept separately from document XML.
use super::{
    blobs::{BlobStore, Digest},
    journal::Journal,
};
use crate::model::{
    catalog::Catalog,
    permission::Resources,
    receive::{Change, HostView, Ledger, Receipt},
    recovery::{AssetHistory, Revision},
    space::{Lock, Space},
    versions::{Decisions, Submissions},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Serialize, Deserialize)]
pub struct Incoming {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_overlap: bool,
    pub device: String,
    pub request: String,
    pub change: Change,
}
#[derive(Serialize, Deserialize)]
pub struct IncomingLayout {
    pub device: String,
    pub request: String,
    pub layout: crate::model::layout::Request,
}
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum InboxEntry {
    Object(Incoming),
    Layout(IncomingLayout),
}
#[derive(Serialize, Deserialize)]
pub struct Activity {
    pub time: u64,
    pub actor: String,
    pub event: String,
    pub target: String,
}
#[derive(Default, Serialize, Deserialize)]
pub struct HostState {
    pub space: Space,
    pub ledger: Ledger,
    #[serde(default)]
    pub layout: crate::model::layout::LayoutBook,
    pub submissions: Submissions,
    pub decisions: Decisions,
    pub asset_history: AssetHistory,
    pub last_checkpoint: Option<Revision>,
    pub activity: Vec<Activity>,
    #[serde(default)]
    pub rooms: BTreeMap<String, crate::model::chat::Room>,
    /// device → document → object → versions the host actually sent.
    issued: BTreeMap<String, BTreeMap<String, BTreeMap<String, BTreeSet<Digest>>>>,
}
impl HostState {
    /// A revision binds the inbox watermark, document version and collaboration
    /// state to the preceding revision. An unsuccessful save can be retried.
    pub fn checkpoint(
        &mut self,
        journal: &mut Journal,
        watermark: u64,
        document: &Digest,
        save_document: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Revision> {
        let sequence = self
            .last_checkpoint
            .as_ref()
            .map_or(Some(1), |r| r.sequence.checked_add(1))
            .ok_or_else(|| io::Error::other("sequenceExhausted"))?;
        let version = Digest::of(&serde_json::to_vec(&(
            sequence, watermark, document, &*self,
        ))?);
        let revision = Revision { sequence, version };
        let previous = self.last_checkpoint.replace(revision.clone());
        if let Err(e) = journal.commit_document(
            &self.space.host,
            sequence,
            watermark,
            document,
            self,
            save_document,
        ) {
            self.last_checkpoint = previous;
            return Err(e);
        }
        Ok(revision)
    }
    pub fn issued_heads(&self, device:&str, document:&str, heads:&BTreeMap<String,Digest>)->bool {
        let rows=self.issued.get(device).and_then(|d|d.get(document));
        heads.iter().all(|(id,hash)|rows.and_then(|r|r.get(id)).is_some_and(|old|old.contains(hash)))
    }
    pub fn issue(
        &mut self,
        device: &str,
        catalog: &Catalog,
        heads: &BTreeMap<String, Digest>,
    ) -> io::Result<BTreeMap<String, Digest>> {
        let d = self
            .space
            .devices
            .get(device)
            .filter(|d| d.allowed)
            .ok_or_else(|| io::Error::other("deviceUnavailable"))?;
        let visible =
            crate::model::replica::visible_versions(&self.space, &d.person, catalog, heads);
        let rows = self
            .issued
            .entry(device.into())
            .or_default()
            .entry(catalog.document.clone())
            .or_default();
        for (id, hash) in &visible {
            rows.entry(id.clone()).or_default().insert(hash.clone());
        }
        Ok(visible)
    }
    /// The caller holds the host's sole document write queue. Write-ahead entries
    /// remain until Journal::checkpoint saves both document and host state.
    pub fn receive(
        &mut self,
        journal: &mut Journal,
        seq: u64,
        msg: &Incoming,
        time: u64,
        catalog: &Catalog,
        resources: &Resources,
        current: Option<Digest>,
        blobs: &mut dyn BlobStore,
        placement: impl FnOnce(&str) -> bool,
        apply: impl FnOnce(&str) -> io::Result<()>,
    ) -> io::Result<Receipt> {
        journal.enqueue(seq, msg)?;
        let identifier = Digest::of(&serde_json::to_vec(&(
            &self.space.id,
            &msg.device,
            &msg.request,
        ))?);
        if self.layout.ledger.receipts.contains_key(&identifier) {
            return Ok(Receipt::Rejected(
                crate::model::receive::Reason::ReusedRequest,
            ));
        }
        let empty = BTreeSet::new();
        let issued = self
            .issued
            .get(&msg.device)
            .and_then(|s| s.get(&msg.change.document))
            .and_then(|d| d.get(&msg.change.object))
            .unwrap_or(&empty);
        let count = self.ledger.receipts.len();
        let result = self.ledger.receive(
            &msg.device,
            &msg.request,
            &msg.change,
            HostView {
                review_overlap: msg.review_overlap,
                space: &mut self.space,
                catalog,
                resources,
                current,
                issued,
            },
            blobs,
            placement,
            apply,
        )?;
        if let Receipt::Accepted(hash) | Receipt::Already(hash) = &result {
            self.issued
                .entry(msg.device.clone())
                .or_default()
                .entry(msg.change.document.clone())
                .or_default()
                .entry(msg.change.object.clone())
                .or_default()
                .insert(hash.clone());
        }
        if self.ledger.receipts.len() != count {
            self.log_receipt(time, &msg.device, &msg.request, &result);
        }
        Ok(result)
    }
    pub fn receive_layout(
        &mut self,
        journal: &mut Journal,
        seq: u64,
        msg: &IncomingLayout,
        time: u64,
        ed: &mut folio_edit::Editor,
        catalog: &Catalog,
        resources: &Resources,
        blobs: &mut dyn BlobStore,
        measure: impl FnOnce(&folio_edit::Editor) -> io::Result<Catalog>,
    ) -> io::Result<Receipt> {
        journal.enqueue(seq, msg)?;
        let identifier = Digest::of(&serde_json::to_vec(&(
            &self.space.id,
            &msg.device,
            &msg.request,
        ))?);
        if self.ledger.receipts.contains_key(&identifier) {
            return Ok(Receipt::Rejected(
                crate::model::receive::Reason::ReusedRequest,
            ));
        }
        let count = self.layout.ledger.receipts.len();
        let result = self.layout.receive(
            &mut self.space,
            &msg.device,
            &msg.request,
            &msg.layout,
            ed,
            catalog,
            resources,
            blobs,
            measure,
        )?;
        if self.layout.ledger.receipts.len() != count {
            self.log_receipt(time, &msg.device, &msg.request, &result);
        }
        Ok(result)
    }
    fn log_receipt(&mut self, time: u64, device: &str, request: &str, result: &Receipt) {
        if self.record_invalid_change(time, device, request, result) { return; }
        let event = match result {
            Receipt::Already(_) => "alreadyReceived",
            Receipt::Accepted(_) => "received",
            Receipt::Pending { .. } => "conflict",
            Receipt::Rejected(_) => "rejected",
        };
        self.activity.push(Activity {
            time,
            actor: device.into(),
            event: event.into(),
            target: request.into(),
        });
    }
    pub fn lock(&mut self, actor: &str, time: u64, lock: Lock, enabled: bool) -> io::Result<()> {
        if actor != self.space.host {
            return Err(io::Error::other("hostRequired"));
        }
        let target = serde_json::to_string(&lock)?;
        let changed = if enabled {
            self.space.locks.insert(lock)
        } else {
            self.space.locks.remove(&lock)
        };
        if changed {
            self.activity.push(Activity {
                time,
                actor: actor.into(),
                event: if enabled { "locked" } else { "unlocked" }.into(),
                target,
            });
        }
        Ok(())
    }
}
