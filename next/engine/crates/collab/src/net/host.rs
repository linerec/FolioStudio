mod admin;
mod cleanup;
pub use cleanup::clean_closed_assets;
mod archive;
mod chat;
mod delivery;
mod deadlines;
pub mod document;
pub(super) mod files;
mod history;
mod milestone;
mod mail;
pub(super) mod late;
mod late_assets;
mod presence;
mod pending;
mod relay;
mod state;
mod transfer;
mod recovery;
pub(crate) use state::{random, space_name};
pub use state::history_space;

use super::{
    connection::{Access, Admission, Hint, Host, PrivateListener},
    vault::Secrets,
};
use crate::model::catalog::Catalog;
use folio_collab_proto::{device::DevicePin, login::InvitationLogins};
use serde_json::{Value, json};
use state::Storage;
use std::{
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Handle,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

pub enum ActiveDocument {
    Closed,
    Open(String, String),
}
/// No observation is available while the editor is busy.
pub type Version = Arc<dyn Fn() -> Option<ActiveDocument> + Send + Sync>;
pub type InspectAsset = fn(&Path, Option<f64>) -> Value;
pub type CloseRelease = Box<dyn Fn(&folio_history::Store, &folio_history::Revision) -> io::Result<folio_history::Release> + Send>;
pub type ArchiveCatalog = fn(&str, &folio_edit::Editor) -> io::Result<Catalog>;
pub struct Project {
    pub archive_catalog: ArchiveCatalog,
    pub close_release: Option<CloseRelease>,
    pub lock_document: Option<(PathBuf, folio_edit::Editor)>,
    pub inspect_asset: Option<InspectAsset>,
    pub version: Option<Version>,
    pub replica: Option<super::participant::projection::Queue>,
    pub root: PathBuf,
    pub catalog: Option<Catalog>,
    pub document: String,
    pub references: Vec<folio_project::format::Reference>,
    pub queue: Option<document::Queue>,
    pub read_local: Option<super::participant::batch::Read>,
}
pub(crate) fn missing() -> io::Error {
    io::Error::other("협업 공간 또는 요청한 항목을 사용할 수 없습니다.")
}
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub(crate) fn hex_bytes<const N: usize>(s: &str) -> io::Result<[u8; N]> {
    if !s.is_ascii() || s.len() != 2 * N {
        return Err(missing());
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| missing())?;
    }
    Ok(out)
}
pub(crate) fn field<'a>(v: &'a Value, k: &str) -> io::Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty() && s.len() <= 2048)
        .ok_or_else(missing)
}
struct Shared {
    pending: Mutex<pending::Pending>,
    archive_catalog: Mutex<Option<ArchiveCatalog>>,
    version: Mutex<Option<Version>>,
    settings: PathBuf,
    root: PathBuf,
    delivered: Mutex<std::collections::BTreeMap<String, u64>>,
    files: Arc<files::Monitor>,
    document: Mutex<Option<document::Queue>>,
    store: Mutex<Storage>,
    notify: Mutex<Option<super::participant::Notify>>,
    typing: Mutex<chat::Typing>,
    presence: Mutex<presence::Presence>,
}
impl Shared {
    fn storage(&self) -> io::Result<std::sync::MutexGuard<'_, Storage>> {
        self.store.lock().map_err(|_| missing())
    }
    fn access(store: &Storage, hint: &Hint) -> io::Result<Access> {
        store.usable()?;
        let person = folio_project::util::hex(&hint.person);
        let id = folio_project::util::hex(&hint.fingerprint);
        let space = &store.record.state.space;
        if !space.people.contains_key(&person) {
            if hint.resume && space.devices.get(&id).is_some_and(|d| d.person == person && !d.allowed) {
                return Ok(Access::Removed(store.pin(&id)?));
            }
            return Err(missing());
        }
        match space.devices.get(&id) {
            Some(d) if hint.resume && d.allowed && d.person == person => {
                Ok(Access::Resume(store.pin(&id)?))
            }
            None if !hint.resume && !store.record.closing => Ok(Access::Enroll(
                store.vault().load_invitation(&hint.person)?.0,
            )),
            _ => Err(missing()),
        }
    }
    fn peer(self: &Arc<Self>, person: &str, id: &str, req: &Value) -> io::Result<Value> {
        let mut store = self.storage()?;
        store.usable()?;
        let space = &store.record.state.space;
        if !space.people.contains_key(person)
            || !space
                .devices
                .get(id)
                .is_some_and(|d| d.person == person && d.allowed)
        {
            return Err(missing());
        }
        let cmd = field(req, "cmd")?;
        if cmd == "collab.host.confirm" {
            return transfer::confirm(&mut store, id, req);
        }
        if store.record.host_change(id).is_some() {
            return if cmd == "sync" { delivery::view(&store.record, person, id) } else { Err(missing()) };
        }
        if cmd == "fonts.released" {
            if store.record.font_devices.contains(id) {
                store.update(|r| {
                    r.font_devices.remove(id);
                    Ok(())
                })?;
            }
            return Ok(json!({}));
        }
        if cmd == "sync" {
            if let Some(n) = req["pending"].as_u64().and_then(|n| u32::try_from(n).ok()) {
                self.pending.lock().map_err(|_| missing())?.report(id, n);
            }
            let mut v = delivery::view(&store.record, person, id)?;
            if !store.record.closing {
                v["missingAssets"] = json!(self.files.requests(space, id)?);
                if let Some(current) = self
                    .version
                    .lock()
                    .map_err(|_| missing())?
                    .as_ref()
                    .and_then(|read| read())
                {
                    v["openDocuments"] = json!([]);
                    if let ActiveDocument::Open(doc, token) = current {
                        if !space.visible(person, &doc).is_empty() {
                            v["openDocuments"] = json!([doc]);
                            v["documentVersion"] = json!({"document":doc,"token":token});
                        }
                    }
                }
                v["rooms"] = chat::rooms(
                    &store.record,
                    person,
                    &mut *self.typing.lock().map_err(|_| missing())?,
                );
                v["presence"] = self.presence.lock().map_err(|_| missing())?.apply(
                    space,
                    person,
                    id,
                    &json!({"cmd":"collab.presence.list"}),
                    None,
                )?;
            }
            if let Some(ack) = req["ack"].as_u64().filter(|v| *v <= store.record.revision) {
                self.delivered
                    .lock()
                    .map_err(|_| missing())?
                    .entry(id.to_owned())
                    .and_modify(|old| *old = (*old).max(ack))
                    .or_insert(ack);
            }
            return Ok(v);
        }
        if store.record.closing {
            return Err(missing());
        }
        if matches!(
            cmd,
            "collab.changes.fetch" | "collab.changes.send" | "collab.submit" | "collab.chat.capture"
        ) {
            drop(store);
            return document::submit(self, id, req);
        }
        if cmd == "history.seal" {
            let public=store.pin(id)?.signing();
            return store.update(|r| milestone::finish(r,id,&public,req));
        }
        let before = store.record.revision;
        let result = match cmd {
            name if name.starts_with("collab.chat.") => chat::command(
                &mut store,
                person,
                name,
                req,
                &mut *self.typing.lock().map_err(|_| missing())?,
            ),
            "collab.presence.list"
            | "collab.presence.follow"
            | "collab.presence.unfollow"
            | "collab.presence.update" => self
                .presence
                .lock()
                .map_err(|_| missing())?
                .apply(space, person, id, req, None),
            _ => Err(missing()),
        };
        let new_post = cmd == "collab.chat.send" && store.record.revision > before;
        drop(store);
        if result.is_ok() {
            let event = match cmd {
                "collab.chat.list" | "collab.chat.rooms" | "collab.chat.thumbnail" => None,
                n if n.starts_with("collab.chat.") => Some("collab.chat.changed"),
                "collab.presence.update"
                    if result.as_ref().ok().and_then(|v| v["sent"].as_bool()) == Some(true) =>
                {
                    Some("collab.presence.changed")
                }
                _ => None,
            };
            if let Some(event) = event {
                if let Some(notify) = self.notify.lock().map_err(|_| missing())?.as_ref() {
                    notify(json!({"event":event}));
                    if new_post {
                        if let Ok(reply) = &result {
                            notify(json!({"event":"collab.chat.notification","room":req["room"],"post":reply["sequence"]}));
                        }
                    }
                }
            }
        }
        result
    }
}
impl Admission for Shared {
    fn lookup(&self, h: &Hint) -> io::Result<Access> {
        Self::access(&*self.storage()?, h)
    }
    fn confirm(&self, h: &Hint, peer: DevicePin, original: &Access) -> io::Result<()> {
        let mut store = self.storage()?;
        match (original, Self::access(&store, h)?) {
            (Access::Resume(a), Access::Resume(b)) if *a == b && b == peer => (),
            (Access::Enroll(a), Access::Enroll(b)) if *a == b => (),
            _ => return Err(missing()),
        }
        if store.record.closing {
            return Ok(());
        }
        let id = folio_project::util::hex(&peer.fingerprint());
        let person = folio_project::util::hex(&h.person);
        store.update(|r| {
            if h.resume {
                r.state
                    .space
                    .devices
                    .get_mut(&id)
                    .ok_or_else(missing)?
                    .last_seen = now();
            } else {
                r.state
                    .space
                    .register_device(&id, &person, String::new(), String::new(), now(), true)
                    .map_err(io::Error::other)?;
                r.pins.insert(id.clone(), (peer.exchange(), peer.signing()));
            }
            r.log(&id, "connected", &person);
            Ok(())
        })
    }
}
async fn serve<T: folio_collab_proto::transport::Transport + Send>(
    p: [u8; 16],
    mut channel: super::connection::Channel<T>,
    service: Arc<Shared>,
) {
    let person = folio_project::util::hex(&p);
    let id = folio_project::util::hex(&channel.peer.fingerprint());
    loop {
        let Ok(Ok(Some(bytes))) = timeout(Duration::from_secs(90), channel.receive()).await else {
            break;
        };
        let Ok(req) = serde_json::from_slice::<Value>(&bytes) else {
            break;
        };
        let registered = || service.storage().is_ok_and(|s| {
            s.record.state.space.devices.get(&id)
                .is_some_and(|device| device.allowed && device.person == person)
        });
        if !registered() {
            let _ = channel.send(br#"{"ok":false,"error":"deviceRevoked"}"#).await;
            break;
        }
        if !matches!(req["cmd"].as_str(), Some("sync" | "collab.host.confirm"))
            && !service.storage().is_ok_and(|s| s.usable().is_ok() && s.record.host_change(&id).is_none()) {
            if channel.send(br#"{"ok":false,"error":"hostChanged"}"#).await.is_err() { break; }
            continue;
        }
        if matches!(req["cmd"].as_str(), Some("collab.history.list" | "collab.history.get")) {
            match timeout(Duration::from_secs(120), archive::send(&mut channel, &service, &person, &id, req)).await {
                Ok(Ok(())) => continue,
                Ok(Err(_)) if channel.send(br#"{"unavailable":true}"#).await.is_ok() => continue,
                _ => break,
            }
        }
        if req["cmd"] == "replica.update" {
            let _ = timeout(
                Duration::from_secs(120),
                document::copy::update(&mut channel, service.clone(), &id, &req),
            )
            .await;
            break;
        }
        if req["cmd"] == "collab.workingCopy.get" {
            if !matches!(
                timeout(
                    Duration::from_secs(120),
                    document::copy::transfer(&mut channel, service.clone(), &id, &req)
                )
                .await,
                Ok(Ok(()))
            ) {
                break;
            }
            continue;
        }
        if req["cmd"] == "collab.assets.send" {
            if !matches!(
                timeout(
                    Duration::from_secs(120),
                    document::asset::upload(&mut channel, service.clone(), &id, &req)
                )
                .await,
                Ok(Ok(()))
            ) {
                break;
            }
            continue;
        }
        let actor = service.clone();
        let identity = id.clone();
        let who = person.clone();
        let response = tokio::task::spawn_blocking(move || actor.peer(&who, &identity, &req)).await;
        let reply = match response {
            Ok(Ok(v)) => json!({"ok":true,"result":v}),
            _ => json!({"ok":false,"error":"협업 요청을 처리할 수 없습니다."}),
        };
        // A rejection can revoke this session. Deliver its receipt before closing.
        let revoked_by_change = reply["result"]["receipt"].get("Rejected").is_some() && !registered();
        if channel.send(reply.to_string().as_bytes()).await.is_err() || revoked_by_change {
            break;
        }
    }
}
/// Dropping the listener also cancels its owned sessions and releases the project lease.
pub struct Running {
    shared: Arc<Shared>,
    pub root: PathBuf,
    addr: SocketAddr,
    port_maps: Mutex<super::reach::mapping::PortMaps>,
    task: JoinHandle<()>,
    watcher: Option<JoinHandle<()>>,
    deadlines: Option<JoinHandle<()>>,
    host: Arc<Host>,
    relay: Option<relay::Worker>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.shared.files.stop();
        if let Some(watcher) = self.watcher.take() {
            watcher.abort()
        }
        if let Some(task)=self.deadlines.take(){task.abort()}
        self.task.abort();
    }
}
impl Running {
    #[cfg(test)]
    pub fn start(
        rt: &Handle,
        root: &Path,
        settings: &Path,
        secrets: Arc<dyn Secrets>,
        create: Option<&str>,
        addr: SocketAddr,
    ) -> io::Result<Self> {
        Self::open(rt, root, settings, secrets, create, addr, false, None)
    }
    pub(super) fn open(
        rt: &Handle, root: &Path, settings: &Path, secrets: Arc<dyn Secrets>,
        create: Option<&str>, addr: SocketAddr, reopen: bool, key: Option<(&Path, &str)>,
    ) -> io::Result<Self> {
        let listener = Arc::new(rt.block_on(PrivateListener::bind(
            addr,
            vec!["localhost".into(), addr.ip().to_string()],
        ))?);
        let addr = listener.socket.local_addr()?;
        let (store, keys) = Storage::open(root, settings, secrets, create, reopen, key)?;
        let space = store.record.space;
        let files = Arc::new(files::Monitor::with_history(store.journal.blobs()?, store.record.deleted_assets.clone()));
        let shared = Arc::new(Shared {
            archive_catalog: Mutex::new(None),
            pending: Mutex::default(),
            settings: settings.into(),
            store: Mutex::new(store),
            root: root.into(),
            version: Mutex::default(),
            document: Mutex::default(),
            delivered: Mutex::default(),
            files,
            presence: Mutex::default(),
            notify: Mutex::default(),
            typing: Mutex::default(),
        });
        let host = Arc::new(Host {
            keys: Arc::new(keys),
            space,
            logins: InvitationLogins::default(),
            admission: shared.clone(),
        });
        let service = shared.clone();
        let listener_host = host.clone();
        let task = rt.spawn(async move {
            let mut sessions = JoinSet::new();
            loop {
                while sessions.try_join_next().is_some() {}
                let Ok((stream, _)) = listener.socket.accept().await else {
                    break;
                };
                if sessions.len() >= 32 {
                    continue;
                }
                let listener = listener.clone();
                let host = listener_host.clone();
                let service = service.clone();
                sessions.spawn(async move {
                    let Ok(Ok((p, channel))) =
                        timeout(Duration::from_secs(45), listener.accept(stream, &host)).await
                    else {
                        return;
                    };
                    serve(p, channel, service).await;
                });
            }
        });
        Ok(Self {
            host,
            port_maps: Mutex::default(),
            relay: None,
            watcher: None,
            deadlines: None,
            root: root.into(),
            shared,
            task,
            addr,
        })
    }
    pub(super) fn register_files(&self, document: &str, references: &[folio_project::format::Reference]) -> io::Result<()> {
        self.shared.files.register(document, references)
    }
    pub fn monitor(
        &mut self,
        rt: &Handle,
        p: &Project,
        notify: super::participant::Notify,
    ) -> io::Result<()> {
        *self.shared.archive_catalog.lock().map_err(|_| missing())? = Some(p.archive_catalog);
        *self.shared.version.lock().map_err(|_| missing())? = p.version.clone();
        if let Some(inspect) = p.inspect_asset { let _ = self.shared.files.inspect.set(inspect); }
        self.shared.files.register(&p.document, &p.references)?;
        if self.watcher.is_none() {
            self.deadlines=Some(deadlines::spawn(rt,self.shared.clone(),notify.clone()));
            self.watcher = Some(self.shared.files.spawn(self.root.clone(), rt, notify))
        }
        Ok(())
    }
    pub fn connect_relays(
        &mut self,
        rt: &Handle,
        endpoints: std::collections::BTreeMap<String, String>,
        tls: Arc<rustls::ClientConfig>,
    ) {
        if !endpoints.is_empty() {
            self.relay = Some(relay::Worker::start(
                rt,
                self.shared.clone(),
                self.host.clone(),
                endpoints,
                tls,
            ))
        }
    }
    pub fn set_queue(&self, queue: document::Queue) -> io::Result<()> {
        let mut current = self.shared.document.lock().map_err(|_| missing())?;
        if current.is_none() {
            document::resume(&self.shared, &queue)?
        }
        *current = Some(queue);
        Ok(())
    }
    pub fn observe(&self, callback: super::participant::Notify) -> io::Result<()> {
        *self.shared.notify.lock().map_err(|_| missing())? = Some(callback);
        Ok(())
    }
    pub fn prepare_close(&self, rt: &Handle, expected: Option<&Value>) -> io::Result<bool> {
        let (revision, relay_required, devices) = {
            let mut store = self.shared.storage()?;
            if !store.record.closing {
                if let Some(expected) = expected {
                    if *expected != self.shared.pending.lock().map_err(|_| missing())?.summary(&store.record.state.space) {
                        return Err(io::Error::other("참여자의 전송 대기 상태가 바뀌었습니다. 다시 확인하십시오."));
                    }
                }
                store.update(|r| {
                    if r.migration.is_some() {
                        return Err(io::Error::other(
                            "지역 이동이 끝난 후 협업 공간을 종료하십시오.",
                        ));
                    }
                    r.closing = true;
                    Ok(())
                })?;
            }
            (
                store.record.revision,
                store.record.relay_used,
                store.record.state.space.devices.values().any(|d| d.allowed),
            )
        };
        if !devices {
            return Ok(true);
        }
        // Let live peers cache the terminal state even in a personal-server-only space.
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(900)).await });
        if !relay_required {
            let store = self.shared.storage()?;
            return Ok(store.record.font_devices.iter().all(|id| {
                !store
                    .record
                    .state
                    .space
                    .devices
                    .get(id)
                    .is_some_and(|d| d.allowed)
            }));
        }
        let Some(worker) = &self.relay else {
            return Ok(false);
        };
        let start = std::time::Instant::now();
        while worker.published() < revision && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(worker.published() >= revision)
    }
    pub fn command(&self, name: &str, req: &Value, catalog: Option<&Catalog>) -> io::Result<Value> {
        self.command_with_document(name,req,catalog,None,None)
    }
    pub(super) fn command_with_document(&self, name:&str, req:&Value,catalog:Option<&Catalog>, source:Option<(&Path,&folio_edit::Editor)>, close_release: Option<&CloseRelease>)->io::Result<Value>{
        if name == "collab.net.portMap" {
            use super::reach::mapping::{Operation, port_map};
            let op: Operation = serde_json::from_value(req["operation"].clone())?;
            if let Operation::Open { request, .. } = &op {
                if request.internal_port.get() != self.addr.port() {
                    return Err(io::Error::other(
                        "현재 협업 연결에 사용 중인 포트를 지정하십시오.",
                    ));
                }
            }
            let mut maps = self.port_maps.lock().map_err(|_| missing())?;
            return Ok(json!({"mapping":port_map(&mut maps, op)?}));
        }
        if name == "collab.net.firewallAllow" {
            let consent = serde_json::from_value(req["consent"].clone())?;
            let port = std::num::NonZeroU16::new(self.addr.port()).ok_or_else(missing)?;
            super::reach::firewall::firewall_allow(port, consent)?;
            return Ok(json!({"port":port}));
        }
        let mut store = self.shared.storage()?;
        store.usable()?;
        if store.record.closing
            && !matches!(
                name,
                "collab.status" | "collab.space.close" | "collab.space.open"
            )
        {
            return Err(io::Error::other("협업 공간을 종료하고 있습니다."));
        }
        if matches!(name, "collab.assets.cleanupPreview" | "collab.assets.cleanup") {
            let mode = if name.ends_with("Preview") { folio_history::AssetSweep::Preview }
                else { folio_history::AssetSweep::Confirm(field(req, "token")?) };
            return self.shared.files.with_registered_assets(|mut keep| {
                cleanup::record_roots(&store.record, &store.journal, &mut keep)?;
                Ok(serde_json::to_value(store.journal.history.sweep_assets(keep, mode, now() as i64)?)?)
            });
        }
        if name == "collab.files.receivedAgain" {
            return Ok(store.recovery.list(&store.record, field(req,"document")?));
        }
        if matches!(name, "collab.files.markDeleted" | "collab.files.undoDeletion") {
            let mark = name == "collab.files.markDeleted";
            let hash = serde_json::from_value(req["hash"].clone())?;
            self.shared.files.set_deleted(field(req,"document")?, field(req,"reference")?, &hash, mark, |next| {
                store.update(|record| { record.deleted_assets = next.clone(); Ok(()) })
            })?;
            return Ok(json!({"excluded":mark}));
        }
        if matches!(name, "collab.files.check" | "collab.files.recover") {
            if name == "collab.files.recover" && req.get("observedHash").is_some() {
                store.usable()?;
                self.shared.files.recover_version(&self.root, field(req,"document")?, field(req,"reference")?,
                    &serde_json::from_value(req["hash"].clone())?, &serde_json::from_value(req["observedHash"].clone())?)?;
                return Ok(json!({"restored":true}));
            }
            drop(store);
            let reference = req
                .get("reference")
                .map(|_| field(req, "reference"))
                .transpose()?;
            return Ok(
                json!({"files":self.shared.files.scan(&self.root,reference,name=="collab.files.recover",false)?}),
            );
        }
        if matches!(
            name,
            "collab.conflict.preview" | "collab.conflict.resolve" | "collab.submission.restore" | "collab.chat.capture"
        ) {
            let host = store.record.state.space.host.clone();
            drop(store);
            return document::submit(&self.shared, &host, req);
        }
        if name.starts_with("collab.chat.") {
            let who = store.record.state.space.host.clone();
            return chat::command(
                &mut store,
                &who,
                name,
                req,
                &mut *self.shared.typing.lock().map_err(|_| missing())?,
            );
        }
        if name.starts_with("collab.presence.") {
            let space = &store.record.state.space;
            return self.shared.presence.lock().map_err(|_| missing())?.apply(
                space,
                &space.host,
                &space.host,
                req,
                catalog,
            );
        }
        if name == "collab.space.moveRegion" {
            let worker = self
                .relay
                .as_ref()
                .ok_or_else(|| io::Error::other("이용 가능한 중계 서버가 없습니다."))?;
            let dest = field(req, "region")?;
            if !worker.supports(dest)
                || !worker.supports(&store.record.region)
                || store.record.region == dest
            {
                return Err(missing());
            }
            store.update(|r| {
                if r.migration
                    .as_deref()
                    .is_some_and(|pending| pending != dest)
                {
                    return Err(missing());
                }
                r.migration = Some(dest.into());
                Ok(())
            })?;
            return Ok(json!({"requestedRegion":dest,"pending":true}));
        }
        let mut result = admin::run(&mut store, self.addr, name, req, catalog,&self.root,source,close_release)?;
        if matches!(name, "collab.member.resetPassword" | "collab.member.remove") {
            self.host.logins.revoke(store.record.space, hex_bytes(field(req, "person")?)?);
        }
        if matches!(
            name,
            "collab.status" | "collab.space.create" | "collab.space.open" | "collab.host.importKey"
        ) {
            result["blockedDevices"] = json!(store.record.state.blocked_devices());
            result["pendingByPerson"] = self.shared.pending.lock().map_err(|_| missing())?.summary(&store.record.state.space);
            result["loginLocks"] = json!(self.host.logins.locked_people(store.record.space)
                .iter().map(|person| folio_project::util::hex(person)).collect::<Vec<_>>());
            result["relayConnected"] = json!(self.relay.as_ref().is_some_and(|w| w.connected()));
            result["mailRevision"] = json!(self.relay.as_ref().map(|w| w.published()));
            result["closing"] = json!(store.record.closing);
            result["requestedRegion"] = json!(store.record.migration);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod regional_tests;
