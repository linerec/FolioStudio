//! Local participant identity and the single owner of its encrypted connection.
pub mod access;
pub mod archive;
pub mod batch;
mod files;
mod incoming;
mod new_version;
mod outgoing;
pub mod projection;
mod reconnect;
mod route;
use super::{
    host::{field, hex_bytes, missing, random},
    vault::{Secrets, Vault},
};
use crate::{model::versions::Submission, store::journal::child};
use folio_collab_proto::{device::DeviceKeys, login::enrollment_key};
use outgoing::Outgoing;
pub use route::RegionalRelays;
use route::{Link, Route};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, timeout},
};
pub type Notify = Arc<dyn Fn(Value) + Send + Sync>;
enum Request {
    Command {
        body: Value,
        delivery: Option<[u8; 16]>,
        answer: oneshot::Sender<io::Result<Value>>,
    },
    Archive {
        body: Value,
        answer: oneshot::Sender<io::Result<Vec<u8>>>,
    },
}
pub struct Running {
    notify: Notify,
    settings: PathBuf,
    pub root: PathBuf,
    runtime: Handle,
    route: Arc<Route>,
    keys: Arc<DeviceKeys>,
    outgoing: Arc<Mutex<Outgoing>>,
    snapshot: Arc<Mutex<Value>>,
    sender: mpsc::Sender<Request>,
    task: JoinHandle<()>,
    inbound: JoinHandle<()>,
    files: Arc<files::Copies>,
    watcher: JoinHandle<()>,
    batch: Option<JoinHandle<()>>,
    replica: Option<JoinHandle<()>>,
    /// The engine's document queue for working copy installs and the participant's own relinks.
    replica_queue: Option<projection::Queue>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
        self.watcher.abort();
        if let Some(t) = &self.batch {
            t.abort()
        }
        if let Some(t) = &self.replica {
            t.abort()
        }
        self.inbound.abort()
    }
}
impl Running {
    pub fn join(
        rt: &Handle,
        root: &Path,
        settings: &Path,
        secrets: &dyn Secrets,
        req: &Value,
        relay: Option<RegionalRelays>,
        notify: Notify,
    ) -> io::Result<Self> {
        let v = &req["invite"];
        let route = Route::parse(v, relay)?;
        let space = super::host::space_name(&route.invite.space);
        let who = folio_project::util::hex(&route.invite.person);
        let enrollment = super::working_copy::enrollment(root, &space, &who);
        let root = enrollment.as_deref().unwrap_or(root);
        let project = folio_project::manifest::load(root).map_err(io::Error::other)?;
        let digest = folio_project::hash::sha256_bytes(project.id().as_bytes());
        let project = hex_bytes::<16>(&digest[..32])?;
        let vault = Vault::new(secrets, &project, &route.invite.space);
        let person = route.invite.person;
        fs::create_dir_all(settings)?;
        let directory = child(settings, "collab-participants", true)?;
        let scope = format!(
            "{}-{}-{}",
            folio_project::util::hex(&project),
            field(v, "space")?,
            folio_project::util::hex(&person)
        );
        let location = child(&directory, &scope, true)?;
        let lease = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(child(&location, "device.lock", false)?)?;
        lease
            .try_lock()
            .map_err(|_| io::Error::other("다른 엔진이 이 작업 사본을 사용 중입니다."))?;
        let pin = child(&location, "host.pin", false)?;
        let confirmed = match fs::read(&pin) {
            Ok(bytes) if bytes == route.host.fingerprint() => true,
            Ok(_) => {
                return Err(io::Error::other(
                    "저장된 호스트 인증 정보가 초대와 다릅니다.",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        let (keys, exists) = match vault.device(Some(&person)) {
            Ok(keys) => (keys, true),
            Err(e) if !confirmed && e.kind() == io::ErrorKind::NotFound => {
                (vault.create_device(Some(&person))?, false)
            }
            Err(e) => return Err(e),
        };
        let connect = || rt.block_on(route.connect(&keys, None));
        let cache = child(&location, "last-sync.json", false)?;
        let mut removed = false;
        let mut link = if confirmed {
            match connect() {
                Ok(link) => Some(link),
                Err(e) => { removed = super::connection::removed(&e); None }
            }
        } else {
            let resumed = if exists { connect().ok() } else { None };
            Some(if let Some(link) = resumed {
                link
            } else {
                let key = enrollment_key(
                    field(req, "password")?.as_bytes(),
                    &route.invite.space,
                    &person,
                )?;
                rt.block_on(route.connect(&keys, Some(&key)))?
            })
        };
        let initial = if let Some(socket) = link.as_mut() {
            let mut fresh = rt.block_on(socket.request(&json!({"cmd":"sync"})))?;
            fresh["route"] = json!(socket.name());
            if confirmed {
                match fs::read(&cache) {
                    Ok(bytes) => {
                        let previous = serde_json::from_slice(&bytes)?;
                        incoming::check_head(&previous, &fresh)?;
                        access::retain(&previous, &mut fresh)?;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                }
            }
            save_snapshot(&cache, &fresh)?;
            folio_project::atomic::write_bytes(&pin, &route.host.fingerprint())?;
            secrets.write(&format!("v1/participant-ticket/{scope}"), &route.ticket)?;
            if fresh["closed"] == true {
                super::working_copy::release_fonts(root, &space, &who)?;
                let _ = rt.block_on(socket.request(&json!({"cmd":"fonts.released"})));
            }
            fresh["connected"] = json!(fresh["closed"] != true);
            fresh
        } else {
            let mut previous: Value = serde_json::from_slice(&fs::read(&cache)?)?;
            if removed {
                previous = access::removed(&previous)?;
                save_snapshot(&cache,&previous)?;
                super::working_copy::release_fonts(root,&space,&who)?;
            }
            previous["connected"] = json!(false);
            previous
        };
        let outgoing = Arc::new(Mutex::new(Outgoing::open(
            root,
            field(v, "space")?,
            &folio_project::util::hex(&keys.pin().fingerprint()),
            &who,
        )?));
        let snapshot = Arc::new(Mutex::new(initial));
        let (sender, rx) = mpsc::channel(16);
        let route = Arc::new(route);
        let keys = Arc::new(keys);
        let cache = Arc::new(incoming::Cache::new(
            root,
            cache,
            &route,
            snapshot.clone(),
            notify.clone(),
        ));
        let inbound = rt.spawn(incoming::run(route.clone(), keys.clone(), cache.clone()));
        let files = Arc::new(files::Copies::new(
            root.into(),
            route.clone(),
            keys.clone(),
            snapshot.clone(),
            child(&location, "uploaded.json", false)?,
        )?);
        let watcher = rt.spawn(files.clone().watch(notify.clone(), outgoing.clone()));
        let worker_route = route.clone();
        let worker_keys = keys.clone();
        let worker_root = root.to_owned();
        let pending = outgoing.clone();
        let data = snapshot.clone();
        let download_notify = notify.clone();
        let task = rt.spawn(async move {
            let _lease = lease;
            run(
                worker_root,
                worker_route,
                worker_keys,
                link,
                rx,
                data,
                notify,
                cache,
                pending,
            )
            .await;
        });
        Ok(Self {
            notify: download_notify,
            settings: settings.into(),
            root: root.into(),
            runtime: rt.clone(),
            route,
            keys,
            outgoing,
            snapshot,
            sender,
            task,
            inbound,
            files,
            watcher,
            batch: None,
            replica: None,
            replica_queue: None,
        })
    }
    pub fn observe(&mut self, read: batch::Read, notify: Notify) {
        let worker = batch::Worker {
            root: self.root.clone(),
            route: self.route.clone(),
            keys: self.keys.clone(),
            queue: self.outgoing.clone(),
            snapshot: self.snapshot.clone(),
            sender: self.sender.clone(),
            read,
            notify,
        };
        self.batch = Some(self.runtime.spawn(worker.run()));
    }
    pub fn receive_edits(
        &mut self,
        queue: projection::Queue,
        active: super::host::Version,
        notify: Notify,
    ) {
        self.replica_queue = Some(queue.clone());
        self.files.set_editor(queue.clone());
        self.replica = Some(self.runtime.spawn(projection::run(
            self.root.clone(),
            self.route.clone(),
            self.keys.clone(),
            self.snapshot.clone(),
            self.outgoing.clone(),
            active,
            queue,
            notify,
        )));
    }
    pub(super) fn local_versions(&self, root: &Path, document: &str, assignment: &str, editor: &folio_edit::Editor) -> io::Result<Value> {
        let space = super::host::space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        if !super::working_copy::installed(&self.root, root, &space, &person) {
            return Err(io::Error::other("제출할 문서의 작업 사본을 여십시오."));
        }
        let state = self.snapshot.lock().map_err(|_| missing())?.clone();
        if state["assignments"][assignment]["document"] != document { return Err(missing()); }
        let index = folio_edit::object_index::ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut versions = serde_json::Map::new();
        let owners = state["ownership"][document].as_object();
        let rows: std::collections::BTreeMap<_,_> = index.entries().map(|row| (&row.id, &row.sha256)).collect();
        for (object, owner) in owners.into_iter().flatten() {
            if owner == assignment {
                let hash = rows.get(object).ok_or_else(|| io::Error::other("할당된 개체를 찾을 수 없습니다. 동기화 상태를 확인하십시오."))?;
                versions.insert(object.clone(), json!(hash));
            }
        }
        Ok(Value::Object(versions))
    }

    pub fn owns(&self, root: &Path) -> bool {
        root == self.root
            || super::working_copy::installed(
                &self.root,
                root,
                &super::host::space_name(&self.route.invite.space),
                &folio_project::util::hex(&self.route.invite.person),
            )
    }
    fn send_asset(&self, source: &Path, inspect: Option<super::host::InspectAsset>, req: &Value, online: bool) -> io::Result<Value> {
        let required=req.get("requiredBleedMm").map(|v| v.as_f64().filter(|mm| mm.is_finite() && *mm >= 0.0).ok_or_else(missing)).transpose()?;
        self.upload_asset(source, inspect, req, online, None, required, None)
    }
    fn upload_asset(&self, source: &Path, inspect: Option<super::host::InspectAsset>, req: &Value, online: bool, name: Option<&str>, required: Option<f64>,
        version: Option<new_version::PendingVersion>) -> io::Result<Value> {
        use super::mail_asset::Transfer;
        let mut transfer=Transfer::snapshot(&self.root,source,req)?;
        if let Some(name) = name { transfer.offer.name = name.to_owned(); }
        let inspection=inspect.map(|f| transfer.path(&self.root).map(|p| f(&p,required))).transpose()?;
        let direct=if online {
            self.runtime.block_on(async {
                let mut link=self.route.connect(&self.keys,None).await?;
                link.upload_snapshot(&self.root,&transfer).await
            })
        } else { Err(io::ErrorKind::NotConnected.into()) };
        let mut receipt=match direct {
            Ok(sent)=>sent,
            Err(e) if matches!(e.kind(),io::ErrorKind::NotConnected|io::ErrorKind::ConnectionReset|io::ErrorKind::ConnectionRefused|io::ErrorKind::ConnectionAborted|io::ErrorKind::TimedOut|io::ErrorKind::BrokenPipe|io::ErrorKind::UnexpectedEof)=>{
                let key=match req.get("request") {Some(k)=>k.clone(),None=>json!(folio_project::util::hex(&random::<16>()?))};
                let body=json!({"cmd":"asset.queued","request":key,"transfer":transfer});
                let entry=self.outgoing.lock().map_err(|_|missing())?.add_asset(&self.route,&self.keys,body,version)?;
                let mut sent=transfer.receipt();
                sent["queued"]=json!(true);
                sent["request"]=json!(folio_project::util::hex(&entry.id));
                sent
            }
            Err(e)=>return Err(e),
        };
        self.files.remember(req,&transfer)?;
        if let Some(facts)=inspection {receipt["preflight"]=facts;}
        Ok(receipt)
    }
    #[cfg(test)]
    pub fn command(&self, name: &str, req: &Value) -> io::Result<Value> {
        self.command_at(&self.root, None, name, req)
    }
    pub(super) fn command_at(&self, source: &Path, inspect: Option<super::host::InspectAsset>, name: &str, req: &Value) -> io::Result<Value> {
        let mut state = self.snapshot.lock().map_err(|_| missing())?.clone();
        state["space"] = json!(super::host::space_name(&self.route.invite.space));
        state["outgoing"] = self.outgoing.lock().map_err(|_| missing())?.status();
        if state["accessRemoved"] == true && !matches!(name, "collab.join" | "collab.status" | "collab.leave" | "collab.assignments" | "collab.conflict.list" | "collab.presence.list" | "collab.submissions") {
            return Err(io::Error::other("참여 권한이 해제되었습니다."));
        }
        if state["hostChanged"].is_string() && !matches!(name, "collab.host.confirm" | "collab.join" | "collab.status" | "collab.leave") {
            return Err(io::Error::other("계속하려면 호스트 기기 변경을 확인하십시오."));
        }
        if state["projectRestored"] == true && !matches!(name, "collab.status" | "collab.leave" | "collab.join") {
            return Err(super::rollback());
        }
        if state["closed"] == true
            && !matches!(name, "collab.join" | "collab.status" | "collab.leave" | "collab.chat.rooms" | "collab.chat.list")
        {
            return Err(io::Error::other("종료된 협업 공간입니다."));
        }
        match name {
            "collab.chat.rooms" if state["connected"] != true => Ok(state["rooms"].clone()),
            "collab.chat.list" if state["connected"] != true => {
                let room = field(req, "room")?;
                let mut history = state["posts"].get(room).ok_or_else(missing)?.clone();
                let after = req
                    .get("after")
                    .map(|v| v.as_u64().ok_or_else(missing))
                    .transpose()?
                    .unwrap_or(0);
                history["posts"]
                    .as_array_mut()
                    .ok_or_else(missing)?
                    .retain(|p| p["seq"].as_u64().is_some_and(|s| s > after) && (req["pinned"] != true || p["post"]["pinned"] == true && p["post"]["resolved"] != true && p["post"]["text"].is_string()));
                Ok(history)
            }
            "collab.join" | "collab.status" => Ok(state),
            "collab.history.list" | "collab.history.get" => self.archive(source,&state,name,req),
            "collab.files.check" | "collab.files.recover" => {
                if name == "collab.files.recover" && req.get("observedHash").is_some() {
                    let document = field(req, "document")?;
                    let reference = field(req, "reference")?;
                    let host_hash = serde_json::from_value(req["hash"].clone())?;
                    let observed = serde_json::from_value(req["observedHash"].clone())?;
                    self.runtime.block_on(self.files.revert(document, reference, &host_hash, &observed))?;
                    return Ok(json!({"restored":true}));
                }
                let rows = self.runtime.block_on(self.files.scan(
                    req["document"].as_str(),
                    req["reference"].as_str(),
                    name == "collab.files.recover",
                    false,
                ))?;
                Ok(json!({"files":rows}))
            }
            "collab.workingCopy.remove" => {
                let outgoing = self.outgoing.lock().map_err(|_| missing())?;
                if req["confirm"] != true || req["expectedPending"].as_u64() != Some(0) || outgoing.status()["pending"].as_u64() != Some(0) {
                    return Err(io::Error::other("전송 대기가 0건인지 확인한 후 작업 사본 삭제를 확인하십시오."));
                }
                super::working_copy::remove_local(&self.root, source, &super::host::space_name(&self.route.invite.space),
                    &folio_project::util::hex(&self.route.invite.person), field(req, "document")?)?;
                Ok(json!({"removed":true}))
            }
            "collab.workingCopy.get" => {
                let document = field(req, "document")?;
                let path = self.runtime.block_on(async {
                let space = super::host::space_name(&self.route.invite.space);
                let person = folio_project::util::hex(&self.route.invite.person);
                let progress = |received: u64, total: u64| (self.notify)(json!({
                    "event":"collab.download.progress","document":document,"received":received,"total":total
                }));
                progress(0, 0);
                let result = async {
                    let mut link = self.route.connect(&self.keys, None).await?;
                    link.download(&self.root, &space, &person, document, None, super::working_copy::Replacement::Missing, progress).await
                }.await;
                (self.notify)(json!({"event":"collab.download.progress","document":document,"finished":true}));
                let (path, _) = result?;
                Ok::<_, io::Error>(path)
                })?;
                let mut result = json!({"path":path.join("document.folio")});
                if let Some(previous) = req.get("previousCopy") {
                    result["reconnected"] = self.reconnect(&path, document, Path::new(previous.as_str().ok_or_else(missing)?))?;
                }
                Ok(result)
            }
            "collab.assets.send" => self.send_asset(source,inspect,req,state["connected"] == true),
            "collab.assets.sendVersion" => self.send_version(source, req, &state),
            "collab.leave" => {
                if let Some(expected) = req.get("expectedPending") {
                    if expected.as_u64().is_none() || expected != &state["outgoing"]["pending"] {
                        return Err(io::Error::other("전송 대기 건수가 변경되었습니다. 다시 확인하십시오."));
                    }
                }
                super::working_copy::release_fonts(
                    &self.root,
                    &super::host::space_name(&self.route.invite.space),
                    &folio_project::util::hex(&self.route.invite.person),
                )?;
                if state["connected"] == true {
                    let (tx, rx) = oneshot::channel();
                    if self
                        .sender
                        .try_send(Request::Command {
                            body: json!({"cmd":"fonts.released"}),
                            delivery: None,
                            answer: tx,
                        })
                        .is_ok()
                    {
                        let _ = rx.blocking_recv();
                    }
                }
                Ok(json!({"connected":false}))
            }
            "collab.assignments" => {
                let mut out = state["assignments"].clone();
                if let (Some(rows), Some(kept)) = (out.as_object_mut(), state["keptThreads"].as_object()) {
                    for (key, list) in kept {
                        if let Some(row) = rows.get_mut(key).and_then(Value::as_object_mut) {
                            row.insert("keptThreads".into(), list.clone());
                        }
                    }
                }
                Ok(out)
            }
            _ => {
                let body = if name == "collab.submit" {
                    signed_submission(&self.route, &self.keys, req)?
                } else {
                    req.clone()
                };
                let pending = matches!(
                    name,
                    "collab.changes.send" | "collab.chat.send" | "collab.chat.markRead" | "collab.submit"
                );
                let entry = if pending {
                    Some(self.outgoing.lock().map_err(|_| missing())?.add(
                        &self.route,
                        &self.keys,
                        body.clone(),
                    )?)
                } else {
                    None
                };
                if state["connected"] != true {
                    return entry
                        .map(|e| queued(e.id))
                        .ok_or_else(|| io::Error::other("호스트에 연결한 후 다시 시도하십시오."));
                }
                let (tx, rx) = oneshot::channel();
                self.sender
                    .try_send(Request::Command {
                        body: entry.as_ref().map_or(body, |e| e.body.clone()),
                        delivery: entry.map(|e| e.id),
                        answer: tx,
                    })
                    .map_err(|_| missing())?;
                rx.blocking_recv().map_err(|_| missing())?
            }
        }
    }
}
fn queued(id: [u8; 16]) -> Value {
    json!({"queued":true,"request":folio_project::util::hex(&id)})
}

fn save_snapshot(path: &Path, value: &Value) -> io::Result<()> {
    let mut durable = value.clone();
    durable
        .as_object_mut()
        .ok_or_else(missing)?
        .remove("presence");
    durable
        .as_object_mut()
        .ok_or_else(missing)?
        .remove("documentVersion");
    durable.as_object_mut().ok_or_else(missing)?.remove("openDocuments");
    durable
        .as_object_mut()
        .ok_or_else(missing)?
        .remove("missingAssets");
    if let Some(rooms) = durable["rooms"].as_array_mut() {
        for room in rooms {
            if let Some(r) = room.as_object_mut() {
                r.remove("typing");
            }
        }
    }
    let bytes = serde_json::to_vec(&durable)?;
    if fs::read(path).ok().as_ref() != Some(&bytes) {
        folio_project::atomic::write_bytes(path, &bytes)?
    }
    Ok(())
}

async fn run(
    root:PathBuf,
    route: Arc<Route>,
    keys: Arc<DeviceKeys>,
    initial: Option<Link>,
    mut requests: mpsc::Receiver<Request>,
    snapshot: Arc<Mutex<Value>>,
    notify: Notify,
    cache: Arc<incoming::Cache>,
    outgoing: Arc<Mutex<Outgoing>>,
) {
    let mut link = initial;
    let mut delay = 1u64;
    let mut next = Instant::now() + Duration::from_millis(500);
    loop {
        if cache.closed() {
            return;
        }
        if link.is_none() {
            let mail = outgoing.lock().ok().and_then(|q| q.first(true));
            if let Some(entry) = mail {
                if matches!(
                    timeout(Duration::from_secs(8), route.deposit(&entry,&root,&keys)).await,
                    Ok(Ok(()))
                ) {
                    if let Ok(mut q) = outgoing.lock() {
                        let _ = q.deposited(entry.id);
                    }
                    notify(json!({"event":"collab.outgoing.changed"}));
                }
            }
            let unknown = outgoing.lock().ok().and_then(|mut q| q.next_expiry());
            if let Some(id) = unknown
                && let Ok(Ok(expires)) = timeout(Duration::from_secs(2), route.expiry(id)).await
            {
                if let Ok(mut q) = outgoing.lock() {
                    q.set_expiry(id, expires);
                }
                notify(json!({"event":"collab.outgoing.changed"}));
            }
            let jitter = u16::from_le_bytes(random().unwrap_or_default()) as u64 % 501;
            let until = Instant::now() + Duration::from_millis(delay * 1000 + jitter);
            while let Ok(req) = tokio::time::timeout_at(until, requests.recv()).await {
                let Some(req) = req else { return };
                match req {
                    Request::Command { answer, delivery, .. } => {
                        let _ = answer.send(delivery.map(queued).ok_or_else(missing));
                    }
                    Request::Archive { answer, .. } => {
                        let _ = answer.send(Err(io::ErrorKind::NotConnected.into()));
                    }
                }
            }
            match route.connect(&keys, None).await {
                Ok(c) => {
                    link = Some(c);
                    next = Instant::now();
                    delay = 1;
                }
                Err(e) if super::connection::removed(&e) => {
                    if cache.remove_access().is_ok() { return; }
                    continue;
                }
                Err(_) => {
                    delay = (2 * delay).min(60);
                    continue;
                }
            }
        }
        let socket = link.as_mut().unwrap();
        let result = if Instant::now() >= next {
            next = Instant::now() + Duration::from_millis(500);
            let seen = match snapshot.lock() {
                Ok(s) => json!({"revision":s["revision"],"checkpoint":s["checkpoint"],"closed":s["closed"],"historyHeads":s["historyHeads"]}),
                Err(_) => return,
            };
            let pending = match outgoing.lock() {
                Ok(queue) => queue.pending(),
                Err(_) => return,
            };
            match socket.request(&json!({"cmd":"sync","ack":seen["revision"],"pending":pending})).await {
                Ok(mut latest) => {
                    if let Err(error) = incoming::check_head(&seen, &latest) {
                        if let Ok(mut s) = snapshot.lock() {
                            s["connected"] = json!(false);
                            s["projectRestored"] = json!(true);
                        }
                        notify(json!({"event":"collab.status.changed","projectRestored":true,"message":error.to_string()}));
                        return;
                    }
                    latest["route"] = json!(socket.name());
                    let waiting = latest["hostChanged"].is_string();
                    if cache.merge(latest, true).is_err() {
                        return;
                    }
                    if cache.closed() {
                        let _ = socket.request(&json!({"cmd":"fonts.released"})).await;
                        return;
                    }
                    let entry = if waiting { None } else { outgoing.lock().ok().and_then(|q| q.first(false)) };
                    if let Some(entry) = entry {
                        let r = match entry.asset() {
                            Ok(Some(transfer)) => socket.upload_snapshot(&root,&transfer).await,
                            Ok(None) => request_signed(socket, &entry.body, &keys, &route).await,
                            Err(e) => Err(e),
                        };
                        finish(&outgoing, entry.id, &r);
                        notify(json!({"event":"collab.outgoing.changed"}));
                        r.map(|_| ()).or_else(|e| {
                            if e.kind() == io::ErrorKind::PermissionDenied {
                                Ok(())
                            } else {
                                Err(e)
                            }
                        })
                    } else {
                        Ok(())
                    }
                }
                Err(e) => Err(e),
            }
        } else {
            match timeout(
                next.saturating_duration_since(Instant::now()),
                requests.recv(),
            )
            .await
            {
                Err(_) => continue,
                Ok(None) => return,
                Ok(Some(Request::Archive { body, answer })) => {
                    let result = timeout(Duration::from_secs(120), archive::request(socket, &body)).await
                        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
                    let disconnected = result.as_ref().is_err_and(|e| e.kind() != io::ErrorKind::PermissionDenied);
                    let _ = answer.send(result);
                    if disconnected { Err(missing()) } else { Ok(()) }
                }
                Ok(Some(Request::Command { body, delivery, answer })) => {
                    let r = request_signed(socket, &body, &keys, &route).await;
                    let disconnected = r
                        .as_ref()
                        .err()
                        .is_some_and(|e| e.kind() != io::ErrorKind::PermissionDenied);
                    if let Some(id) = delivery {
                        finish(&outgoing, id, &r);
                        let _ = answer.send(if disconnected { Ok(queued(id)) } else { r });
                    } else {
                        let _ = answer.send(r);
                    }
                    if disconnected { Err(missing()) } else { Ok(()) }
                }
            }
        };
        if result.is_err() {
            link = None;
            if let Ok(mut s) = snapshot.lock() {
                s["connected"] = json!(false)
            }
            notify(json!({"event":"collab.connection.changed","connected":false}));
        }
    }
}

fn finish(queue: &Mutex<Outgoing>, id: [u8; 16], reply: &io::Result<Value>) {
    let accepted = match reply {
        Ok(v) => v["receipt"].get("Rejected").is_none(),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => false,
        Err(_) => return,
    };
    if let Ok(mut q) = queue.lock() {
        let _ = q.confirm(
            id,
            accepted,
            reply.as_ref().ok().and_then(|v| v.get("receipt")),
        );
    }
}

async fn request_signed(socket:&mut Link, req:&Value, keys:&DeviceKeys, route:&Route)->io::Result<Value>{
    use folio_history::{Revision,VersionKind,VERSION_DOMAIN,signing_bytes};
    let reply=socket.request(req).await?;
    if req["cmd"]!="collab.submit" || reply.get("challenge").is_none(){return Ok(reply);}
    let rev:Revision=serde_json::from_value(reply["challenge"].clone())?;
    let submission:Submission=serde_json::from_value(req["submission"].clone())?;
    let doc=field(req,"document")?;
    let space=super::host::space_name(&route.invite.space);
    let key=submission.receipt_id(&space,doc)?;
    if rev.format!=1 || rev.meta.kind!=VersionKind::Submit || rev.meta.document!=doc ||
       rev.meta.authors!=[folio_project::util::hex(&keys.pin().fingerprint())] ||
       rev.meta.name!=key.as_str() || reply["version"]!=key.as_str() || rev.meta.note!=submission.memo {
        return Err(missing());
    }
    let signature=keys.sign(&signing_bytes(VERSION_DOMAIN,&rev)?).to_vec();
    socket.request(&json!({"cmd":"history.seal","version":key,"signature":signature})).await
}

fn signed_submission(route: &Route, keys: &DeviceKeys, req: &Value) -> io::Result<Value> {
    let document = field(req, "document")?;
    let mut submission = Submission {
        assignment: field(req, "assignment")?.into(),
        device: folio_project::util::hex(&keys.pin().fingerprint()),
        versions: serde_json::from_value(req["versions"].clone())?,
        memo: req
            .get("memo")
            .map(|v| v.as_str().ok_or_else(missing))
            .transpose()?
            .unwrap_or("")
            .into(),
        signature: Vec::new(),
    };
    submission.signature = keys
        .sign(&submission.signed_bytes(&super::host::space_name(&route.invite.space), document)?)
        .to_vec();
    Ok(json!({"cmd":"collab.submit","document":document,"submission":submission}))
}
