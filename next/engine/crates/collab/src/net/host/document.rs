//! Only the engine's document queue can publish a received edit.
pub(super) mod asset;
pub(super) mod copy;
mod layout;
pub(super) use layout::{entry as inbox_entry, assignment as inbox_assignment, identity as inbox_identity};
pub(super) mod review;
mod chat_capture;
use super::{Shared, field, missing, now};
use crate::model::{catalog::Catalog, permission::Resources, replica, thread::{self, KeptObject}, xml};
use crate::store::{
    blobs::{BlobStore, Digest},
    state::{InboxEntry, Incoming},
};
use folio_edit::{Editor, object_index::ObjectIndex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io,
    path::Path,
    sync::{Arc, mpsc},
    time::Duration,
};

/// A host restore uses the same durable document transaction as a received edit.
#[derive(Clone)]
pub struct RestoreHost(Arc<Shared>);

impl super::Running {
    pub(crate) fn restore_host(&self) -> RestoreHost { RestoreHost(self.shared.clone()) }
}

impl RestoreHost {
    pub fn publish(&self, root: &Path, file: &Path, document: &str, revision: u64, version: &str,
        parts: Vec<(String, Option<Digest>)>, publish: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let same = root.canonicalize()? == self.0.root.canonicalize()?;
        let mut storage = self.0.storage()?;
        storage.usable()?;
        if !same || storage.record.closing || storage.record.revision != revision || parts.is_empty() {
            return Err(io::Error::other("협업 공간이 변경되었습니다. 다시 시도하십시오."));
        }
        let mut next = storage.record.for_update()?;
        let host = next.state.space.host.clone();
        next.log(&host,"versionRestored",version);
        next.advance(0)?;
        next.stage_history(&storage.vault().device(None)?,None)?;
        let digest = Digest::of(&serde_json::to_vec(&parts)?);
        next.saved_part = Some(SavedPart {
            file: folio_project::paths::relative_to_root(root,file).map_err(io::Error::other)?.as_str().into(),
            document: document.into(), part: String::new(), related: parts.into_iter().map(|(p,_)|p).collect()
        });
        storage.healthy = false;
        storage.journal.commit_document(&host,next.revision,0,&digest,&next,publish)?;
        storage.install(next)?;
        drop(storage);
        if let Some(send) = self.0.notify.lock().map_err(|_|missing())?.as_ref() {
            send(json!({"event":"collab.document.changed","document":document,"version":version}));
        }
        Ok(())
    }
}

pub type Queue = Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>;
pub struct Job {
    shared: Arc<Shared>,
    device: String,
    request: Value,
    seq: Option<u64>,
    copy: Option<mpsc::SyncSender<copy::Source>>,
    reply: mpsc::SyncSender<io::Result<Value>>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedPart {
    file: String,
    document: String,
    part: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    related: Vec<String>,
}
impl SavedPart {
    pub(super) fn on_disk(&self, root: &Path) -> io::Result<Digest> {
        let file = folio_project::paths::checked_project_path(root, &self.file)
            .map_err(io::Error::other)?;
        let (manifest, _) =
            folio_project::format::read_manifest(&file).map_err(io::Error::other)?;
        if manifest.id != self.document {
            return Err(missing());
        }
        if !self.related.is_empty() {
            let mut heads = Vec::new();
            for name in &self.related {
                let bytes =
                    folio_project::format::read_part(&file, name).map_err(io::Error::other)?;
                heads.push((name, bytes.map(|b| Digest::of(&b))));
            }
            return Ok(Digest::of(&serde_json::to_vec(&heads)?));
        }
        Ok(Digest::of(
            &folio_project::format::read_part(&file, &self.part)
                .map_err(io::Error::other)?
                .ok_or_else(missing)?,
        ))
    }
}
pub(super) fn submit(shared: &Arc<Shared>, device: &str, req: &Value) -> io::Result<Value> {
    submit_job(shared, device, req, None)
}
fn submit_job(
    shared: &Arc<Shared>,
    device: &str,
    req: &Value,
    copy: Option<mpsc::SyncSender<copy::Source>>,
) -> io::Result<Value> {
    let queue = shared
        .document
        .lock()
        .map_err(|_| missing())?
        .clone()
        .ok_or_else(missing)?;
    let (reply, wait) = mpsc::sync_channel(1);
    {
        let mut store = shared.storage()?;
        store.usable()?;
        if store.record.closing {
            return Err(missing());
        }
        let seq = if req["cmd"] == "collab.changes.send" {
            let msg = layout::entry(device, req)?;
            let assignment = layout::assignment(&msg);
            let allowed = store
                .record
                .state
                .space
                .devices
                .get(device)
                .filter(|d| d.allowed)
                .ok_or_else(missing)?;
            let a = store
                .record
                .state
                .space
                .assignments
                .get(assignment)
                .ok_or_else(missing)?;
            if a.person != allowed.person
                || matches!(&msg,InboxEntry::Object(m) if m.change.document!=a.document)
            {
                return Err(missing());
            }
            let mut last = store.record.revision;
            let mut found = None;
            let mut count = 0;
            store.journal.replay::<InboxEntry>(|seq, old| {
                count += 1;
                last = last.max(seq);
                if layout::identity(&old) == layout::identity(&msg) {
                    if serde_json::to_value(&old)? != serde_json::to_value(&msg)? {
                        return Err(missing());
                    }
                    found = Some(seq);
                }
                Ok(())
            })?;
            if found.is_none() && count >= 64 {
                return Err(io::Error::other(
                    "처리를 기다리는 변경이 많습니다. 잠시 후 다시 시도하십시오.",
                ));
            }
            let seq = found.unwrap_or(last.checked_add(1).ok_or_else(missing)?);
            store.journal.enqueue(seq, &msg)?;
            Some(seq)
        } else {
            None
        };
        queue(Job {
            shared: shared.clone(),
            device: device.into(),
            request: req.clone(),
            seq,
            copy,
            reply,
        })?;
    }
    wait.recv_timeout(Duration::from_secs(30))
        .map_err(|_| io::Error::other("문서 응답을 기다리는 시간이 지났습니다."))?
}

fn incoming(device: &str, req: &Value) -> io::Result<Incoming> {
    Ok(Incoming {
        review_overlap: req["reviewOverlap"] == true,
        device: device.to_owned(),
        request: field(req, "request")?.into(),
        change: serde_json::from_value(req["change"].clone())?,
    })
}
pub(super) fn resume(shared: &Arc<Shared>, queue: &Queue) -> io::Result<()> {
    let store = shared.storage()?;
    store.journal.replay::<InboxEntry>(|seq, msg| {
        let (device, payload) = layout::wire(msg);
        let (reply, _) = mpsc::sync_channel(1);
        queue(Job {
            shared: shared.clone(),
            device,
            request: payload,
            seq: Some(seq),
            copy: None,
            reply,
        })
    })
}
/// The host's undo label for an accepted new picture version.
const NEW_VERSION_STEP: &str = "새 그림 버전 받기";
/// The host's undo label for a received kept-thread range (16-23).
const KEPT_STEP: &str = "연결된 글 받기";
impl Job {
    pub fn may_save_document(&self) -> bool {
        matches!(self.request["cmd"].as_str(), Some("collab.changes.send" | "collab.conflict.resolve" | "collab.submission.restore" | "asset.commit"))
    }
    pub fn root(&self) -> &Path {
        &self.shared.root
    }
    pub fn finish(self, run: impl FnOnce(&Self) -> io::Result<Value>) {
        let result = run(&self);
        let _ = self.reply.send(result);
    }
    pub fn execute(
        &self,
        editor: &mut Editor,
        index: &ObjectIndex,
        catalog: &Catalog,
        file: &Path,
        resources: &Resources,
        measure: impl Fn(&Editor) -> io::Result<Catalog>,
        publish: impl FnOnce(&Editor) -> io::Result<()>,
    ) -> io::Result<Value> {
        let mut store = self.shared.storage()?;
        store.usable()?;
        if store.record.closing {
            return Err(missing());
        }
        let measure_again = &measure;
        copy::follow_kept(&mut store, editor, catalog)?;
        let state = &store.record.state;

        let req = &self.request;
        let cmd = field(req, "cmd")?;
        if cmd == "collab.changes.send" && req.get("layout").is_some() {
            return self.apply_layout(
                &mut store, editor, catalog, file, resources, measure, publish,
            );
        }
        if matches!(cmd, "collab.changes.fetch" | "collab.submit") {
            if field(req, "document")? != catalog.document {
                return Err(missing());
            }
            let device = state
                .space
                .devices
                .get(&self.device)
                .filter(|d| d.allowed && state.space.people.contains_key(&d.person))
                .ok_or_else(missing)?;
            if cmd == "collab.changes.fetch" && req.get("page").is_some() {
                let mut blobs = store.journal.blobs()?;
                return store.update(|r| {
                    let base = r.state.layout.issue(
                        &r.state.space,
                        &self.device,
                        field(req, "assignment")?,
                        field(req, "page")?,
                        editor,
                        catalog,
                        &mut blobs,
                    )?;
                    Ok(json!({"base":base}))
                });
            }
            let pages = state.space.visible(&device.person, &catalog.document);
            let mut heads = replica::Fingerprints::new();
            let mut selected = None;
            let mut blobs = store.journal.blobs()?;
            for row in index.entries().filter(|r| catalog.shown_to(&r.id, &pages, &state.space, &device.person)) {
                let s = editor
                    .part(&row.part)
                    .and_then(|p| p.get(row.bytes.clone()))
                    .ok_or_else(missing)?;
                let shown = thread::project(&state.space, &catalog.document, &device.person, &row.id, s).map_err(io::Error::other)?;
                let s = shown.as_deref().unwrap_or(s);
                // A submission also covers visible objects with read-only XML features. The
                // version is of the working copy's form; only path-checked XML leaves the host.
                let held = crate::model::working_copy::shown_object(s)?;
                heads.insert(row.id.clone(), blobs.put(held.as_bytes())?);
                if req["object"] == row.id
                    && let Ok(ix) = folio_edit::xml::Index::scan(&held)
                    && xml::validate(&held, &row.id, &resources.assets, Some((&held, &ix))).is_ok()
                {
                    selected = Some(held)
                }
            }
            if cmd == "collab.submit" {
                let submission: crate::model::versions::Submission =
                    serde_json::from_value(req["submission"].clone())?;
                if submission.device != self.device
                    || !state
                        .space
                        .assignments
                        .get(&submission.assignment)
                        .is_some_and(|a| {
                            a.person == device.person && a.document == catalog.document
                        })
                {
                    return Err(missing());
                }
                let signing = store.pin(&self.device)?.signing();
                return store.update_journal(|next,journal| {
                    let count = next.state.submissions.entries.len();
                    let key = next.state.submissions.record(
                        &mut next.state.space,
                        &submission,
                        &heads,
                        &signing,
                        now(),
                        Default::default(),
                        Vec::new(),
                        &mut blobs,
                    )?;
                    if next.state.submissions.entries.len() != count {
                        next.assignment_post(&submission.assignment, "submitted", None, None)?;
                        next.log(&self.device, "submitted", key.as_str());
                    }
                    let number=next.state.submissions.entries[&key].number;
                    let new=next.state.submissions.entries.len()!=count;
                    super::milestone::submit(next,&journal.history,self.root(),file,editor,&catalog.document,&submission,key.as_str(),number,new)
                });
            }
            return store.update(|next| {
                let versions = next.state.issue(&self.device, catalog, &heads)?;
                let ownership: std::collections::BTreeMap<_,_> = next.state.space.owners
                    .get(&catalog.document).into_iter().flatten().filter(|(id,_)| versions.contains_key(*id)).collect();
                Ok(json!({"document":catalog.document,"versions":versions,"assignments":ownership,"xml":selected}))
            });
        }
        let msg = incoming(&self.device, req)?;
        if msg.change.document != catalog.document {
            return Err(missing());
        }
        let mut next = store.record.for_update()?;
        let seq = self.seq.ok_or_else(missing)?;
        let revision = next.advance(seq)?;
        let mut rows = index.entries().filter(|r| r.id == msg.change.object);
        let row = rows.next();
        if rows.next().is_some() {
            return Err(missing());
        }
        let mut blobs = store.journal.blobs()?;
        let raw = row.and_then(|r| editor.part(&r.part)?.get(r.bytes.clone())).map(str::to_owned);
        let raw_digest = raw.as_ref().map(|s| Digest::of(s.as_bytes()));
        // 16-23: a kept story or frame is compared and merged in the form the participant holds.
        let kept = match &raw {
            Some(xml) => KeptObject::find(&next.state.space, &catalog.document, &msg.change.assignment, &msg.change.object, xml)
                .map_err(io::Error::other)?,
            None => None,
        };
        // The host's object as the participant holds it: kept range, then the working copy's
        // form. A change comes in that form; what the working copy left out is put back.
        let unstripped = match (&kept, &raw) {
            (Some(k), Some(xml)) => Some(k.shown(xml).map_err(io::Error::other)?),
            (None, Some(xml)) => Some(xml.clone()),
            _ => None,
        };
        let current = match &unstripped {
            Some(xml) => Some(blobs.put(crate::model::working_copy::shown_object(xml)?.as_bytes())?),
            None => None,
        };
        let complete = |replacement: &str| match &unstripped {
            Some(xml) => crate::model::working_copy::restore_stripped(xml, replacement),
            None => replacement.to_owned(),
        };
        let mut spliced = None;
        let version = editor.version();
        // 8.9: a change that switches a frame to a newly uploaded reference becomes one host
        // undo step, so the host can return to the previous picture version.
        let new_version = row
            .and_then(|r| editor.part(&r.part)?.get(r.bytes.clone()))
            .is_some_and(|before| crate::model::receive::names_new_version(before, &msg.change.xml));
        let proposed = next
            .state
            .space
            .assignments
            .get(&msg.change.assignment)
            .filter(|a| a.permission == crate::model::space::Permission::Layout)
            .filter(|_| !matches!(kept, Some(KeptObject::Story { .. })))
            .map(|a| (editor.clone(), a.pages.clone()));
        let receipt = next.state.receive(
            &mut store.journal,
            seq,
            &msg,
            now(),
            catalog,
            resources,
            current.clone(),
            &mut blobs,
            |replacement| {
                let replacement = &complete(replacement);
                let host = match &kept {
                    Some(k) => match k.restore(replacement) {
                        Ok((xml, _)) => xml,
                        Err(_) => return false,
                    },
                    None => replacement.to_owned(),
                };
                let Some((mut candidate, pages)) = proposed else { return kept.is_some() };
                row.zip(raw_digest.as_ref()).is_some_and(|(r, hash)| {
                    replica::replace(&mut candidate, r, hash, &host).is_ok()
                        && measure(&candidate).is_ok_and(|c| c.writable(&r.id, &pages))
                })
            },
            |replacement| {
                let replacement = &complete(replacement);
                let (row, current) = (row.ok_or_else(missing)?, raw_digest.as_ref().ok_or_else(missing)?);
                if let Some(k) = &kept {
                    let (host, range) = k.restore(replacement).map_err(io::Error::other)?;
                    match range {
                        Some(range) => {
                            replica::replace_as_step(editor, row, current, &host, KEPT_STEP).map_err(io::Error::other)?;
                            spliced = Some(range);
                        }
                        None => {
                            replica::replace(editor, row, current, &host).map_err(io::Error::other)?;
                        }
                    }
                    return Ok(());
                }
                if new_version {
                    replica::replace_as_step(editor, row, current, replacement, NEW_VERSION_STEP)
                } else {
                    replica::replace(editor, row, current, replacement)
                }
                .map_err(io::Error::other)?;
                Ok(())
            },
        )?;
        if let Some(range) = spliced {
            // The merged range takes exactly the received paragraphs; other ranges of the
            // story follow the new paragraphs.
            let now = row
                .and_then(|r| editor.part(&r.part))
                .and_then(|x| thread::Story::parse(x).ok())
                .map(|s| s.fingerprints())
                .ok_or_else(missing)?;
            if let Some(t) = next.state.space.kept.get_mut(&catalog.document).and_then(|m| m.get_mut(&msg.change.object)) {
                t.advance(now);
                if let Some(r) = t.ranges.get_mut(&msg.change.assignment) {
                    r.set_sections(range);
                }
            }
            if let Ok(measured) = measure_again(editor)
                && let Some(kept) = thread::followed(&next.state.space, editor, &measured)
            {
                next.state.space.kept.insert(catalog.document.clone(), kept);
            }
        }
        store.recovery.received(&mut next, &msg.device, &msg.request, &catalog.document, &msg.change.object, &receipt, false)?;
        let detail = (version != editor.version()).then(|| super::history::Accepted {
            document: &catalog.document, actor: &self.device, object: &msg.change.object,
            kind: if row.is_some_and(|r| r.kind == folio_edit::object_index::ObjectKind::Story) { "Story" } else { "PageItem" },
            category: if row.is_some_and(|r| r.kind == folio_edit::object_index::ObjectKind::Story) { folio_history::Category::Text } else if new_version { folio_history::Category::Image } else { folio_history::Category::Other },
            pages: catalog.objects.get(&msg.change.object).into_iter().flatten().cloned().collect(),
            before: &msg.change.base, receipt: &receipt,
        });
        next.stage_history(&store.vault().device(None)?, detail)?;
        if version != editor.version() {
            let part = &row.ok_or_else(missing)?.part;
            let digest = Digest::of(editor.part(part).ok_or_else(missing)?.as_bytes());
            next.saved_part = Some(SavedPart {
                file: folio_project::paths::relative_to_root(self.root(), file)
                    .map_err(io::Error::other)?
                    .as_str()
                    .into(),
                document: catalog.document.clone(),
                part: part.clone(),
                related: Vec::new(),
            });
            store.healthy = false;
            store.journal.commit_entry(
                &next.state.space.host,
                revision,
                seq,
                &digest,
                &next,
                || publish(editor),
            )?;
        } else {
            store.healthy = false;
            store
                .journal
                .finish_entry(&next.state.space.host, revision, seq, &next)?;
        }
        store.install(next)?;
        drop(store);
        if let Some(send) = self.shared.notify.lock().map_err(|_| missing())?.as_ref() {
            send(
                json!({"event":"collab.document.changed","document":catalog.document,"object":msg.change.object,"receipt":receipt}),
            );
        }
        Ok(json!({"receipt":receipt}))
    }
}
