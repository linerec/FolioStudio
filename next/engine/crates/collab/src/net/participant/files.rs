//! Verify installed working assets without replacing an edited local version.
use super::{Notify, Outgoing, Route, missing, new_version::PendingVersion, projection};
use crate::net::{
    host::{files::Monitor, space_name},
    working_copy,
};
use crate::store::blobs::Digest;
use folio_collab_proto::device::DeviceKeys;
use folio_project::format;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) struct Copies {
    root: PathBuf,
    route: Arc<Route>,
    keys: Arc<DeviceKeys>,
    state: Arc<Mutex<Value>>,
    receipt: PathBuf,
    uploads: Mutex<Vec<Value>>,
    editor: Mutex<Option<projection::Queue>>,
    policy: Mutex<Value>,
    monitors: Mutex<BTreeMap<PathBuf, Arc<Monitor>>>,
}

fn transfer_path_matches(
    root: &std::path::Path,
    t: &super::super::mail_asset::Transfer,
) -> io::Result<bool> {
    let path = t.path(root)?;
    if !path.is_file() {
        return Ok(false);
    }
    let (hash, bytes) = folio_project::hash::sha256_file(&path)?;
    Ok(hash == t.offer.hash.as_str() && bytes == t.offer.bytes)
}

impl Copies {
    pub fn new(
        root: PathBuf,
        route: Arc<Route>,
        keys: Arc<DeviceKeys>,
        state: Arc<Mutex<Value>>,
        receipt: PathBuf,
    ) -> io::Result<Self> {
        let uploads = match fs::read(&receipt) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            uploads: Mutex::new(uploads),
            editor: Mutex::default(),
            receipt,
            root,
            route,
            keys,
            state,
            policy: Mutex::default(),
            monitors: Mutex::default(),
        })
    }

    pub fn remember(
        &self,
        req: &Value,
        transfer: &super::super::mail_asset::Transfer,
    ) -> io::Result<()> {
        let sent = transfer.receipt();
        let receipt = json!({"transfer":transfer,"document":req["document"],"assignment":req["assignment"],"object":req["object"],
            "reference":sent["reference"],"path":req["path"],"expectedHash":sent["hash"]});
        let mut saved = self.uploads.lock().map_err(|_| missing())?;
        if saved.contains(&receipt) {
            return Ok(());
        }
        let mut next = saved.clone();
        next.retain(|r| {
            r["document"] != receipt["document"] || r["reference"] != receipt["reference"]
        });
        next.push(receipt);
        folio_project::atomic::write_bytes(&self.receipt, &serde_json::to_vec(&next)?)?;
        *saved = next;
        Ok(())
    }

    /// Reference ids this device has already sent, also those still in the outgoing queue.
    pub fn uploaded_references(&self) -> io::Result<Vec<String>> {
        Ok(self
            .uploads
            .lock()
            .map_err(|_| missing())?
            .iter()
            .filter_map(|r| r["reference"].as_str().map(str::to_owned))
            .collect())
    }

    async fn restore_host(&self) -> io::Result<()> {
        let requests = {
            let state = self.state.lock().map_err(|_| missing())?;
            if state["connected"] != true {
                return Ok(());
            }
            let saved = self.uploads.lock().map_err(|_| missing())?;
            state["missingAssets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| {
                    saved
                        .iter()
                        .find(|r| {
                            r["document"] == row["document"]
                                && r["reference"] == row["reference"]
                                && r["expectedHash"] == row["hash"]
                        })
                        .cloned()
                })
                .collect::<Vec<_>>()
        };
        for req in requests {
            let _ = tokio::time::timeout(Duration::from_secs(120), async {
                let mut link = self.route.connect(&self.keys, None).await?;
                if let Some(saved) = req.get("transfer") {
                    let transfer: super::super::mail_asset::Transfer =
                        serde_json::from_value(saved.clone())?;
                    let check = transfer.clone();
                    let root = self.root.clone();
                    if tokio::task::spawn_blocking(move || transfer_path_matches(&root, &check))
                        .await??
                    {
                        return link.upload_snapshot(&self.root, &transfer).await;
                    }
                }
                link.upload(&self.root, &req).await
            })
            .await;
        }
        Ok(())
    }

    fn inspect(
        &self,
        document: Option<&str>,
        reference: Option<&str>,
        restore: bool,
        background: bool,
    ) -> io::Result<Vec<Value>> {
        let space = space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        let folder = working_copy::parent(&self.root, &space, &person)?;
        let policy = {
            let s = self.state.lock().map_err(|_| missing())?;
            json!([s["connected"], s["assignments"], s["locks"], s["ownership"]])
        };
        let mut previous = self.policy.lock().map_err(|_| missing())?;
        if *previous != policy {
            self.monitors.lock().map_err(|_| missing())?.clear();
            *previous = policy;
        }
        drop(previous);
        let mut rows = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let root = entry.path();
            if !entry.file_type()?.is_dir()
                || !working_copy::installed(&self.root, &root, &space, &person)
            {
                continue;
            }
            let (manifest, _) =
                format::read_manifest(&root.join("document.folio")).map_err(io::Error::other)?;
            if document.is_some_and(|d| d != manifest.id) {
                continue;
            }
            let monitor = self
                .monitors
                .lock()
                .map_err(|_| missing())?
                .entry(root.clone())
                .or_default()
                .clone();
            monitor.register(&manifest.id, &manifest.references)?;
            let observed = monitor.scan(&root, reference, restore, background)?;
            if !restore && observed.iter().any(|r| r["state"] == "changed") {
                self.monitors.lock().map_err(|_| missing())?.remove(&root);
            }
            rows.extend(observed);
        }
        Ok(rows)
    }

    pub async fn revert(self: &Arc<Self>, document: &str, reference: &str, hash: &Digest, observed: &Digest) -> io::Result<()> {
        let rows = self.scan(Some(document), Some(reference), false, false).await?;
        let row = rows.iter().find(|r| r["document"] == document && r["reference"] == reference
            && r["hash"] == hash.as_str()).ok_or_else(missing)?;
        if row["state"] == "intact" { return Ok(()); }
        if row["state"] != "changed" || row["observedHash"] != observed.as_str() {
            return Err(io::Error::other("확인한 뒤 파일이 변경되었습니다. 다시 검사하십시오."));
        }
        let space = space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        let mut link = self.route.connect(&self.keys, None).await?;
        link.download(&self.root, &space, &person, document, Some(hash),
            working_copy::Replacement::Confirmed(observed), |_, _| {}).await?;
        Ok(())
    }

    pub async fn scan(
        self: &Arc<Self>,
        document: Option<&str>,
        reference: Option<&str>,
        restore: bool,
        background: bool,
    ) -> io::Result<Vec<Value>> {
        let me = self.clone();
        let doc = document.map(str::to_owned);
        let reference = reference.map(str::to_owned);
        let mut rows = tokio::task::spawn_blocking(move || {
            me.inspect(doc.as_deref(), reference.as_deref(), restore, background)
        })
        .await??;
        let space = space_name(&self.route.invite.space);
        let person = folio_project::util::hex(&self.route.invite.person);
        for row in &mut rows {
            let changed = row["state"] == "changed";
            if changed {
                row["action"] = json!("offerNewVersion");
            }
            if restore
                && (changed || row["state"] == "missing")
                && self.state.lock().is_ok_and(|s| s["connected"] == true)
            {
                let document = row["document"].as_str().ok_or_else(missing)?;
                let hash: Digest = serde_json::from_value(row["hash"].clone())?;
                let recovered = tokio::time::timeout(Duration::from_secs(120), async {
                    self.route
                        .connect(&self.keys, None)
                        .await?
                        .download(&self.root, &space, &person, document, Some(&hash), if changed { working_copy::Replacement::ReadOnly } else { working_copy::Replacement::Missing }, |_, _| {})
                        .await
                })
                .await;
                if !matches!(&recovered, Ok(Ok(_))) {
                    self.monitors.lock().map_err(|_| missing())?.remove(
                        &working_copy::parent(&self.root, &space, &person)?
                            .join(folio_project::hash::sha256_bytes(document.as_bytes())),
                    );
                }
                if matches!(recovered, Ok(Ok((_, true)))) {
                    if changed {
                        row["action"] = json!("restoredReadOnly");
                    }
                    row["state"] = json!("restored");
                }
            }
        }
        Ok(rows)
    }

    pub fn set_editor(&self, queue: projection::Queue) {
        if let Ok(mut editor) = self.editor.lock() { *editor = Some(queue); }
    }

    async fn finish_version(self: &Arc<Self>, mut plan: PendingVersion, accepted: bool,
        outgoing: &Arc<Mutex<Outgoing>>) -> io::Result<()> {
        let document = &plan.document;
        let reference = plan.relink.original();
        let folder = working_copy::parent(&self.root, &space_name(&self.route.invite.space),
            &folio_project::util::hex(&self.route.invite.person))?;
        let copy = folder.join(folio_project::hash::sha256_bytes(document.as_bytes()));
        // The old id keeps its host bytes after either decision. A later external edit is independent.
        let files = self.scan(Some(document), Some(reference), false, false).await?;
        let file = files.iter().find(|f| f["reference"] == reference).ok_or_else(missing)?;
        if file["state"] == "missing" {
            let restored = self.scan(Some(document), Some(reference), true, false).await?;
            if !restored.iter().any(|f| f["reference"] == reference
                && matches!(f["state"].as_str(), Some("intact" | "restored"))) {
                return Err(missing());
            }
        } else if file["state"] == "unavailable" {
            return Err(missing());
        }
        if file["state"] == "changed" && file["observedHash"] == plan.observed.as_str() {
            let (manifest, _) = format::read_manifest(&copy.join("document.folio")).map_err(io::Error::other)?;
            let local = Monitor::default();
            local.register(document, &manifest.references)?;
            if local.recover_version(&copy, document, reference, &plan.original_hash, &plan.observed).is_err() {
                self.revert(document, reference, &plan.original_hash, &plan.observed).await?;
            }
        }
        if accepted {
            plan.relink.deferred = true;
            let queue = self.editor.lock().map_err(|_| missing())?.clone().ok_or_else(missing)?;
            let (answer, rx) = tokio::sync::oneshot::channel();
            queue(projection::Job::relink(copy, plan.document, plan.relink, outgoing.clone(), answer))?;
            rx.await.map_err(|_| missing())??;
        }
        Ok(())
    }

    pub async fn watch(self: Arc<Self>, notify: Notify, outgoing: Arc<Mutex<Outgoing>>) {
        let mut previous = BTreeMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if self.state.lock().is_ok_and(|s| s["closed"] == true) {
                return;
            }
            let _ = self.restore_host().await;
            let plans = outgoing.lock().map(|queue| queue.finished_versions()).unwrap_or_default();
            for (id, accepted, plan) in plans {
                let result = json!({"event":"collab.assets.versionResult","accepted":accepted,
                    "document":plan.document,"reference":plan.relink.original(),"observedHash":plan.observed});
                if self.finish_version(plan, accepted, &outgoing).await.is_ok()
                    && outgoing.lock().is_ok_and(|mut queue| queue.applied_version(id).is_ok())
                {
                    notify(result);
                }
            }
            if let Ok(rows) = self.scan(None, None, true, true).await {
                for row in rows {
                    let key = (
                        row["document"].to_string(),
                        row.get("reference").unwrap_or(&row["path"]).to_string(),
                    );
                    let changed =
                        previous.insert(key, row["state"].clone()).as_ref() != Some(&row["state"]);
                    if changed && row["state"] != "intact" {
                        notify(json!({"event":"collab.files.changed","file":row}));
                    }
                }
            }
        }
    }
}
