//! One cancellable content check for the project currently on screen.
use crate::{Out, send};
use folio_project::{assets, format::Reference, manifest, named_locations, open::Opened};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Instant;

struct Finding {
    path: Option<String>,
    sha256: Option<String>,
    bytes: Option<u64>,
    status: &'static str,
}

#[derive(Default)]
struct Scan {
    root: PathBuf,
    sequence: u64,
    cancel: Arc<AtomicBool>,
    findings: HashMap<(String, String), Finding>,
    progress: Value,
}

pub(super) fn next_sequence() -> u64 {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

fn current() -> &'static Mutex<Scan> {
    static SCAN: OnceLock<Mutex<Scan>> = OnceLock::new();
    SCAN.get_or_init(Default::default)
}

pub fn status(root: &Path) -> Value {
    let scan = current().lock().unwrap();
    if root.canonicalize().ok().as_ref() == Some(&scan.root) {
        scan.progress.clone()
    } else {
        json!({"phase":"idle"})
    }
}

pub fn finding(root: &Path, doc: &Opened, reference: &Reference) -> Option<&'static str> {
    let scan = current().lock().unwrap();
    if scan.root != root {
        return None;
    }
    let item = scan.findings.get(&(doc.rel.to_string(), reference.id.clone()))?;
    (item.path.as_deref() == named_locations::recorded_path(reference)
        && item.sha256 == reference.sha256
        && item.bytes == reference.bytes)
        .then_some(item.status)
}

pub fn apply(root: &Path, inventory: &mut assets::Inventory) -> u64 {
    let root = root.canonicalize().ok();
    let scan = current().lock().unwrap();
    if root.as_ref() != Some(&scan.root) {
        return 0;
    }
    for row in inventory.assets.iter_mut().filter(|row| row.status == "pending") {
        let mut status = "ok";
        for usage in &row.uses {
            let item = scan.findings.get(&(usage.document.clone(), usage.reference.clone()));
            match item.filter(|f| f.path == row.path && f.sha256 == usage.sha256 && f.bytes == usage.bytes) {
                Some(f) if f.status != "ok" => {
                    status = f.status;
                    break;
                }
                Some(_) => {}
                None => status = "pending",
            }
        }
        row.status = status;
    }
    scan.sequence
}

pub fn restart_active(root: &Path, out: &Out) {
    if status(root)["phase"] != "idle" {
        start(Some(root), out, true);
    }
}

pub fn start(root: Option<&Path>, out: &Out, force: bool) {
    let root = root.and_then(|p| p.canonicalize().ok()).unwrap_or_default();
    let mut scan = current().lock().unwrap();
    if !force && root == scan.root {
        return;
    }
    scan.cancel.store(true, Ordering::Relaxed);
    *scan = Scan {
        root: root.clone(),
        sequence: next_sequence(),
        progress: json!({"phase":"running"}),
        ..Default::default()
    };
    let cancel = scan.cancel.clone();
    drop(scan);
    if root.as_os_str().is_empty() {
        return;
    }
    let out = out.clone();
    std::thread::spawn(move || {
        folio_package::fsops::lower_thread_priority();
        let started = Instant::now();
        let result = manifest::load(&root).map_err(|e| e.to_string()).and_then(|p| {
            let settings = named_locations::load(&p).map_err(|e| e.to_string())?;
            if settings.background_verify {
                assets::verify_background(&root, &cancel).map(Some)
            } else {
                Ok(None)
            }
        });
        let mut findings = HashMap::new();
        let progress = match result {
            Ok(Some(inventory)) => {
                let mut files = 0;
                let mut bytes = 0;
                for row in inventory.assets.into_iter().filter(|a| !a.uses.is_empty()) {
                    if matches!(row.status, "ok" | "changed") {
                        files += 1;
                        bytes += row.bytes.unwrap_or(0);
                    }
                    for usage in row.uses {
                        let status = if matches!(row.status, "ok" | "changed") {
                            if usage.sha256.as_ref().is_some_and(|v| Some(v) != row.sha256.as_ref())
                                || usage.bytes.is_some_and(|v| Some(v) != row.bytes)
                            {
                                "changed"
                            } else {
                                "ok"
                            }
                        } else {
                            row.status
                        };
                        findings.insert(
                            (usage.document, usage.reference),
                            Finding {
                                path: row.path.clone(),
                                sha256: usage.sha256,
                                bytes: usage.bytes,
                                status,
                            },
                        );
                    }
                }
                json!({"phase":"done","files":files,"bytes":bytes,"elapsedMs":started.elapsed().as_millis()})
            }
            Ok(None) => json!({"phase":"disabled"}),
            Err(error) => json!({"phase":"error","error":error}),
        };
        let mut scan = current().lock().unwrap();
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        scan.findings = findings;
        scan.progress = progress;
        drop(scan);
        send(&out, json!({"event":"project-assets-verified"}), &[]);
    });
}
