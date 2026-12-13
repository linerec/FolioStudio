//! An authenticated host sends only changed portions of this participant's view.
//! Installation runs on the ordinary document queue and rechecks the saved base.
use super::{Link, Notify, Outgoing, Route, missing};
use crate::{
    model::working_copy::Delta,
    net::{connection::Channel, host::Version, working_copy},
    store::{
        blobs::{BlobStore, Digest},
        participant::ParticipantStore,
    },
};
use folio_collab_proto::{device::DeviceKeys, frame::CHUNK_BYTES, transport::Transport};
use folio_edit::Editor;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

const MAX_BYTES: usize = 64 * 1024 * 1024;
pub(crate) async fn send<T: Transport>(
    c: &mut Channel<T>,
    bytes: &[u8],
    allowed: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err(missing());
    }
    allowed()?;
    c.send(&serde_json::to_vec(
        &json!({"bytes":bytes.len(),"hash":Digest::of(bytes)}),
    )?)
    .await?;
    for part in bytes.chunks(CHUNK_BYTES) {
        allowed()?;
        c.send(part).await?;
    }
    allowed()?;
    c.send(b"ready").await
}
async fn next<T: Transport>(c: &mut Channel<T>) -> io::Result<Vec<u8>> {
    c.receive()
        .await?
        .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}
async fn receive<T: Transport>(
    c: &mut Channel<T>,
    document: &str,
    known: &BTreeMap<String, Digest>,
    reviews: &[&Digest],
    refresh: &std::collections::BTreeSet<String>,
) -> io::Result<Delta> {
    let bytes = request(
        c,
        &json!({"cmd":"replica.update","document":document,"parts":known,"reviews":reviews,"refresh":refresh}),
    )
    .await?;
    Ok(serde_json::from_slice(&bytes)?)
}
pub(super) async fn request<T: Transport>(c: &mut Channel<T>, req: &Value) -> io::Result<Vec<u8>> {
    c.send(&serde_json::to_vec(req)?).await?;
    let header: Value = serde_json::from_slice(&next(c).await?)?;
    if header["unavailable"] == true {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "현재 할당에서 이 버전 기록을 열 수 없습니다.",
        ));
    }
    let size = header["bytes"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= MAX_BYTES as u64)
        .ok_or_else(missing)? as usize;
    let mut bytes = Vec::with_capacity(size);
    while bytes.len() < size {
        let part = next(c).await?;
        if part.len() != CHUNK_BYTES.min(size - bytes.len()) {
            return Err(missing());
        }
        bytes.extend_from_slice(&part);
    }
    if next(c).await? != b"ready" || header["hash"] != Digest::of(&bytes).as_str() {
        return Err(missing());
    }
    Ok(bytes)
}
pub type Queue = Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>;
pub struct Job {
    root: PathBuf,
    document: String,
    work: Work,
    guard: Arc<Mutex<Outgoing>>,
    answer: oneshot::Sender<io::Result<()>>,
}
enum Work {
    /// A host projection, installed as one external change.
    Delta {
        known: BTreeMap<String, Digest>,
        bases: BTreeMap<String, Digest>,
        delta: Delta,
    },
    /// The participant's own frames switch to a new picture version (8.9).
    Relink(super::new_version::Relink),
}
/// Shown while a change waits for a picture file it needs.
pub const WAITING_FOR_ASSET: &str = "그림 파일을 받는 중입니다.";
impl Job {
    pub(super) fn relink(
        root: PathBuf,
        document: String,
        relink: super::new_version::Relink,
        guard: Arc<Mutex<Outgoing>>,
        answer: oneshot::Sender<io::Result<()>>,
    ) -> Self {
        Self { root, document, work: Work::Relink(relink), guard, answer }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn document(&self) -> &str {
        &self.document
    }
    /// Asset records the document must register in the same save as the parts.
    pub fn references(&self) -> io::Result<Vec<folio_project::format::Reference>> {
        Ok(match &self.work {
            Work::Delta { delta, .. } => delta.assets()?.into_iter().map(|(_, r)| r).collect(),
            Work::Relink(r) => vec![r.reference().clone()],
        })
    }
    pub fn finish(self, f: impl FnOnce(&Self) -> io::Result<()>) {
        let result = f(&self);
        let _ = self.answer.send(result);
    }
    pub fn apply(
        &self,
        editor: &mut Editor,
        save: impl FnOnce(&Editor) -> io::Result<()>,
    ) -> io::Result<()> {
        let (known, bases, delta) = match &self.work {
            Work::Delta { known, bases, delta } => (known, bases, delta),
            Work::Relink(relink) => {
                let _guard = self.guard.lock().map_err(|_| missing())?;
                relink.apply(&self.root, editor)?;
                return save(editor);
            }
        };
        if !delta.assets_ready(&self.root)? {
            return Err(io::Error::other(WAITING_FOR_ASSET));
        }
        let _guard = self.guard.lock().map_err(|_| missing())?;
        let mut store = ParticipantStore::open(&self.root)?;
        let mut state = store.load()?;
        if state.replica.part_heads != *known || state.replica.base != *bases {
            return Err(missing());
        }
        let index =
            folio_edit::object_index::ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
        // A decision releases only the exact submitted object. Later local edits still block
        // replacement and keep their receipt until the user reconciles them.
        let mut released = false;
        for row in index.entries() {
            let Some((key, submitted)) = state.reviews.get(&row.id) else { continue };
            if delta.decided.contains(key) && submitted.as_str() == row.sha256
                && !state.pending().any(|(_, change)| change.object == row.id)
            {
                state.replica.base.insert(row.id.clone(), submitted.clone());
                state.replica.waiting.remove(&row.id);
                state.reviews.remove(&row.id);
                released = true;
            }
        }
        // A quick undo can reproduce the last projected part while its previous edit is in flight.
        // Keep it until the host has acknowledged the object's newest local state.
        if index.entries().any(|row| {
            delta.replaces(editor, &row.part)
                && (state
                    .replica
                    .base
                    .get(&row.id)
                    .is_some_and(|h| h.as_str() != row.sha256)
                    || state.pending().any(|(_, c)| c.object == row.id))
        }) {
            return Err(io::Error::other("작업 사본의 편집을 전송 중입니다."));
        }
        // A local part the host has already acknowledged as a whole is the host's version, not
        // a local edit: nothing waits to be sent and every object in it is at the version the
        // host's receipt named. A host change that came before this copy fetched the projection
        // of its own accepted change then replaces it instead of blocking forever (collab-c16).
        if state.pending().next().is_none() && state.pending_layout().next().is_none() {
            let mut acknowledged: BTreeMap<&str, bool> = BTreeMap::new();
            for row in index.entries() {
                let known = state.replica.base.get(&row.id).is_some_and(|h| h.as_str() == row.sha256);
                *acknowledged.entry(row.part.as_str()).or_insert(true) &= known;
            }
            for (part, whole) in acknowledged {
                let Some(local) = editor.part(part) else { continue };
                let local = Digest::of(local.as_bytes());
                if whole && delta.replaces(editor, part) && state.replica.part_heads.get(part) != Some(&local) {
                    state.replica.part_heads.insert(part.to_owned(), local);
                }
            }
        }
        let before = editor.version();
        if !delta.apply(editor, &mut state.replica)?.is_empty() {
            return Err(io::Error::other(
                "작업 사본의 편집을 확인한 후 최신 변경을 적용합니다.",
            ));
        }
        if !released && state.refresh.is_empty() && state.replica.part_heads == *known && before == editor.version() {
            return Ok(());
        }
        let index =
            folio_edit::object_index::ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
        state.refresh.clear();
        for row in index.entries().filter(|r| {
            state
                .replica
                .base
                .get(&r.id)
                .is_some_and(|h| h.as_str() == r.sha256)
        }) {
            let xml = editor
                .part(&row.part)
                .and_then(|s| s.get(row.bytes.clone()))
                .ok_or_else(missing)?;
            store.put(xml.as_bytes())?;
        }
        if before != editor.version() {
            save(editor)?;
        }
        store.save(&state)
    }
}
pub(super) async fn run(
    root: PathBuf,
    route: Arc<Route>,
    keys: Arc<DeviceKeys>,
    state: Arc<Mutex<Value>>,
    guard: Arc<Mutex<Outgoing>>,
    active: Version,
    queue: Queue,
    notify: Notify,
) {
    let space = super::super::host::space_name(&route.invite.space);
    let person = folio_project::util::hex(&route.invite.person);
    let mut last = None;
    let mut last_error = None;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let Some(crate::net::host::ActiveDocument::Open(doc, _)) = active() else {
            last = None;
            continue;
        };
        let token = {
            let Ok(snapshot) = state.lock() else { return };
            if snapshot["closed"] == true {
                return;
            }
            if snapshot["connected"] != true || snapshot["documentVersion"]["document"] != doc {
                continue;
            }
            (
                doc.clone(),
                snapshot["documentVersion"]["token"].clone(),
                snapshot["assignments"].clone(),
                snapshot["locks"].clone(),
                snapshot["conflictCount"].clone(),
                guard.lock().map(|q| q.acknowledged()).unwrap_or_default(),
            )
        };
        let result = async {
            let dir = working_copy::parent(&root, &space, &person)?
                .join(folio_project::hash::sha256_bytes(doc.as_bytes()));
            if last.as_ref() == Some(&token) && dir.join(".folio/collab").join(&space).join("participant.json").is_file() {
                return Ok(());
            }
            if !working_copy::installed(&root, &dir, &space, &person) {
                return Err(missing());
            }
            let local = {
                let _g = guard.lock().map_err(|_| missing())?;
                let mut store = ParticipantStore::open(&dir)?;
                store.load().or_else(|e| {
                    if e.kind() != io::ErrorKind::NotFound { return Err(e); }
                    let state = store.checkpoint()?;
                    store.save(&state)?;
                    Ok(state)
                })
            };
            let local = match local {
                Ok(state) => state,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let copy = folio_project::manifest::load(&dir).map_err(io::Error::other)?;
                    let req = json!({"cmd":"replica.update","document":doc,"parts":{},"recoverCopy":copy.id()});
                    let bytes = match route.connect(&keys, None).await? {
                        Link::Direct(mut c) => request(&mut c, &req).await?,
                        Link::Relay(mut c) => request(&mut c, &req).await?,
                    };
                    let basis = serde_json::from_slice(&bytes)?;
                    let _g = guard.lock().map_err(|_| missing())?;
                    ParticipantStore::open(&dir)?.rebuild(basis)?
                }
                Err(e) => return Err(e),
            };
            let reviews: Vec<_> = local.reviews.values().map(|(key, _)| key).collect();
            let replica = local.replica;
            let known = replica.part_heads;
            let mut link = route.connect(&keys, None).await?;
            let delta = match &mut link {
                Link::Direct(c) => receive(c, &doc, &known, &reviews, &local.refresh).await?,
                Link::Relay(c) => receive(c, &doc, &known, &reviews, &local.refresh).await?,
            };
            drop(link);
            // Fetch every announced picture before the parts may be installed. Without the
            // file the whole change waits; nothing is applied halfway.
            for (hash, r) in delta.assets()? {
                let path = r.path.as_ref().ok_or_else(missing)?.to_native(&dir);
                if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && Some(m.len()) == r.bytes) {
                    continue;
                }
                let bytes = r.bytes.ok_or_else(missing)?;
                let fetched = async {
                    route
                        .connect(&keys, None)
                        .await?
                        .download(&root, &space, &person, &doc, Some(&hash), working_copy::Replacement::Announced(bytes), |_, _| {})
                        .await
                }
                .await;
                if fetched.is_err() {
                    return Err(io::Error::other(WAITING_FOR_ASSET));
                }
            }
            let (answer, rx) = oneshot::channel();
            queue(Job {
                root: dir,
                document: doc,
                work: Work::Delta { known, bases: replica.base, delta },
                guard: guard.clone(),
                answer,
            })?;
            rx.await.map_err(|_| missing())?
        };
        match tokio::time::timeout(Duration::from_secs(120), result).await {
            Ok(Ok(())) => {
                last = Some(token);
                last_error = None;
            }
            Ok(Err(e)) => {
                if e.to_string() == WAITING_FOR_ASSET {
                    // A failed file fetch reconnects; give the host room instead of retrying twice a second.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                if last_error.as_ref() != Some(&e.to_string()) {
                    last_error = Some(e.to_string());
                    notify(json!({"event":"collab.replica.changed","error":e.to_string()}));
                }
            }
            _ => {}
        }
    }
}
