//! Inventory of the saved project. A quick pass uses recorded facts; verification reads file contents.
use crate::{RelPath, format::RefKind, hash, manifest, paths};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod manage;
mod ordered_hash;
pub mod merge;
mod sources;
pub use manage::{AssetLease, trash_lease, trash_lease_before};

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub document: String,
    pub reference: String,
    pub named: bool,
    pub object: Option<String>,
    pub graphic: Option<String>,
    pub page: Option<String>,
    pub kind: RefKind,
    pub sha256: Option<String>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub key: String,
    pub path: Option<String>,
    pub name: String,
    pub kind: RefKind,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub status: &'static str,
    pub uses: Vec<Usage>,
    pub duplicate: bool,
}

#[derive(Debug, Serialize)]
pub struct Inventory {
    pub assets: Vec<Asset>,
    pub duplicates: Vec<Vec<String>>,
    pub issues: Vec<String>,
}

use std::sync::atomic::{AtomicBool, Ordering};

type Rows = BTreeMap<String, Asset>;

fn entry(rows: &mut Rows, path: Option<&str>, name: &str, usage: Usage) {
    let key = path
        .map(str::to_owned)
        .unwrap_or_else(|| format!("?{}:{}", usage.document, usage.reference));
    let key = if usage.named { format!("named:{key}") } else { key };
    let row = rows.entry(key.clone()).or_insert_with(|| Asset {
        key,
        path: path.map(str::to_owned),
        name: name.to_owned(),
        kind: usage.kind,
        sha256: usage.sha256.clone(),
        bytes: usage.bytes,
        status: "missing",
        uses: Vec::new(),
        duplicate: false,
    });
    row.uses.push(usage);
}

struct Files {
    containers: Vec<(String, PathBuf)>,
    disk: BTreeMap<String, (PathBuf, u64)>,
    issues: Vec<String>,
}

fn walk(root: &Path, dir: &Path, files: &mut Files, reuse_directory: bool) -> Result<(), String> {
    let parent = if reuse_directory && dir != root {
        Some(paths::relative_to_root(root, dir).map_err(|e| e.to_string())?)
    } else {
        None
    };
    for item in dir.read_dir().map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let ty = item.file_type().map_err(|e| e.to_string())?;
        let path = item.path();
        if matches!(
            item.file_name()
                .to_str()
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some(".folio" | ".git")
        ) {
            continue;
        }
        let relative = match &parent {
            Some(parent) => parent.join(&item.file_name().to_string_lossy()),
            None => paths::relative_to_root(root, &path),
        }.map_err(|e| e.to_string())?;
        let rel = relative.as_str();
        if ty.is_symlink()
            || is_reparse(&path)?
            || !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(root)
        {
            files.issues.push(rel.to_owned());
        } else if ty.is_dir() {
            if !path.join(manifest::PROJECT_FILE).exists() {
                walk(root, &path, files, reuse_directory)?;
            }
        } else if ty.is_file() {
            if matches!(
                rel.to_ascii_lowercase().rsplit('.').next(),
                Some("folio" | "foliobook" | "foliolibrary")
            ) {
                files.containers.push((rel.to_owned(), path.clone()));
            }
            let len = item.metadata().map_err(|e| e.to_string())?.len();
            if files.disk.insert(rel.to_owned(), (path, len)).is_some() {
                return Err(format!("ambiguous path: {rel}"));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    Recorded,
    PerFile,
    ReuseBuffer,
    ReuseBufferAndDirectory,
    ParallelLocal(usize),
}

impl From<bool> for Verification {
    fn from(verify: bool) -> Self {
        if verify { Self::PerFile } else { Self::Recorded }
    }
}

/// `pages` resolves frame ownership for all rows, or only the selected row when `detail` is set.
pub fn inspect(
    root: &Path,
    verify: impl Into<Verification>,
    pages: bool,
    detail: Option<&str>,
) -> Result<Inventory, String> {
    inspect_files(root, verify.into(), pages, detail, None, true)
}

/// Return project facts without reading machine-local external folders.
pub fn inspect_project_only(root: &Path, verify: impl Into<Verification>, pages: bool, detail: Option<&str>) -> Result<Inventory, String> {
    inspect_files(root, verify.into(), pages, detail, None, false)
}

pub fn verify_background(root: &Path, cancel: &AtomicBool) -> Result<Inventory, String> {
    inspect_files(root, Verification::PerFile, false, None, Some(cancel), true)
}

fn inspect_files(root: &Path, verification: Verification, pages: bool, detail: Option<&str>, cancel: Option<&AtomicBool>, allow_named: bool) -> Result<Inventory, String> {
    let verify = verification != Verification::Recorded;
    let never_cancelled = AtomicBool::new(false);
    let flag = cancel.unwrap_or(&never_cancelled);
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let project = manifest::load(&root).map_err(|e| e.to_string())?;
    let settings = &project.file.settings;
    let assets = format!(
        "{}/",
        RelPath::parse(&settings.assets_folder)
            .map_err(|e| e.to_string())?
            .as_str()
    );
    let fonts = format!(
        "{}/",
        RelPath::parse(&settings.fonts_folder)
            .map_err(|e| e.to_string())?
            .as_str()
    );
    let mut files = Files {
        containers: Vec::new(),
        disk: BTreeMap::new(),
        issues: Vec::new(),
    };
    let reuse_directory = matches!(verification, Verification::ReuseBufferAndDirectory | Verification::ParallelLocal(_));
    walk(&root, &root, &mut files, reuse_directory)?;
    files.containers.sort();
    let mut rows = Rows::new();
    for (rel, path) in &files.containers {
        if flag.load(Ordering::Relaxed) { return Err("cancelled".into()); }
        if sources::collect(&root, rel, path, &mut rows, &files.disk).is_err() {
            files.issues.push(rel.clone());
        }
    }
    // A spelling alias can refer to the same native file on a case-insensitive volume.
    let mut spellings = BTreeMap::new();
    for path in files.disk.keys() {
        if spellings
            .insert(paths::collision_key(path), path.clone())
            .is_some()
        {
            files.issues.push(path.clone());
        }
    }
    for key in rows.keys().cloned().collect::<Vec<_>>() {
        if files.disk.contains_key(&key) || key.starts_with(['?', '@']) {
            continue;
        }
        if let Some(actual) = spellings.get(&paths::collision_key(&key)) {
            files.issues.push(key.clone());
            if root.join(&key).is_file() {
                let mut alias = rows.remove(&key).unwrap();
                alias.key = actual.clone();
                alias.path = Some(actual.clone());
                if let Some(row) = rows.get_mut(actual) {
                    row.uses.extend(alias.uses);
                } else {
                    rows.insert(actual.clone(), alias);
                }
            }
        }
    }
    for rel in files
        .disk
        .keys()
        .filter(|rel| rel.starts_with(&assets) || rel.starts_with(&fonts))
    {
        rows.entry(rel.clone()).or_insert_with(|| {
            let kind = if rel.starts_with(&fonts) {
                RefKind::Font
            } else if rel.contains("/previews/") {
                RefKind::Preview
            } else if rel.contains("/embedded/") {
                RefKind::Embedded
            } else {
                RefKind::File
            };
            Asset {
                key: rel.clone(),
                path: Some(rel.clone()),
                name: basename(rel).to_owned(),
                kind,
                bytes: None,
                sha256: None,
                uses: Vec::new(),
                duplicate: false,
                status: "unused",
            }
        });
    }
    let mut hashes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut hash_buffer = None;
    let mut hash_file = |path: &Path| {
        if reuse_directory || verification == Verification::ReuseBuffer {
            hash::sha256_file_with_buffer(path, flag, &mut hash_buffer)
        } else {
            hash::sha256_file_cancellable(path, flag)
        }
    };
    let bindings = if allow_named { Some(crate::named_locations::load(&project).map_err(|e| e.to_string())?) } else { None };
    let mut local_hashes = match verification {
        Verification::ParallelLocal(workers) => ordered_hash::local(&rows, &files, workers.clamp(1, 8), flag),
        _ => None,
    };
    for row in rows.values_mut() {
        if flag.load(Ordering::Relaxed) { return Err("cancelled".into()); }
        if cancel.is_some() && row.uses.is_empty() { continue; }
        let Some(path) = row.path.as_deref() else {
            continue;
        };
        if row.uses.iter().any(|u| u.named) {
            let Some(bindings) = bindings.as_ref() else { row.status = "named"; continue; };
            row.status = match bindings.resolve(path) {
                Err(reason) => reason,
                Ok(file) if verify => match hash_file(&file) {
                    Ok((digest, bytes)) => {
                        let changed = row.uses.iter().any(|u| u.sha256.as_ref() != Some(&digest) || u.bytes != Some(bytes));
                        row.sha256 = Some(digest);
                        row.bytes = Some(bytes);
                        if changed { "changed" } else { "ok" }
                    }
                    Err(_) => "missing",
                },
                Ok(_) => "pending",
            };
            continue;
        }
        if path.starts_with('@') && !files.disk.contains_key(path) {
            row.status = "named";
            continue;
        }
        let Some((native, size)) = files.disk.get(path) else {
            continue;
        };
        row.bytes = Some(*size);
        let changed_size = row.uses.iter().any(|u| u.bytes.is_some_and(|b| b != *size));
        if verify {
            let result = match &mut local_hashes {
                Some(hashes) => hashes.next().expect("one hash per local row"),
                None => hash_file(native),
            };
            let (digest, bytes) = match result {
                Ok(result) => result,
                Err(_) if cancel.is_some() => { row.status = "missing"; continue; }
                Err(_) => return Err(format!("cannot verify {path}")),
            };
            if bytes != *size {
                if cancel.is_some() {
                    row.sha256 = Some(digest);
                    row.bytes = Some(bytes);
                    row.status = "changed";
                    continue;
                }
                return Err(format!("size changed during verification: {path}"));
            }
            let changed = changed_size
                || row
                    .uses
                    .iter()
                    .any(|u| u.sha256.as_ref().is_some_and(|h| h != &digest));
            row.status = if row.uses.is_empty() {
                "unused"
            } else if changed {
                "changed"
            } else {
                "ok"
            };
            hashes
                .entry(digest.clone())
                .or_default()
                .push(path.to_owned());
            row.sha256 = Some(digest);
        } else if !row.uses.is_empty() {
            row.status = if changed_size { "changed" } else { "pending" };
        }
    }
    drop(local_hashes);
    let duplicates: Vec<_> = hashes
        .into_values()
        .filter(|paths| paths.len() > 1)
        .collect();
    for path in duplicates.iter().flatten() {
        rows.get_mut(path).unwrap().duplicate = true;
    }
    if pages {
        let docs: BTreeSet<_> = rows
            .values()
            .filter(|r| detail.is_none_or(|k| k == r.key))
            .flat_map(|r| &r.uses)
            .filter(|u| u.object.is_some() && u.document.to_ascii_lowercase().ends_with(".folio"))
            .map(|u| u.document.clone())
            .collect();
        for rel in docs {
            let Some((path, _)) = files.disk.get(&rel) else {
                continue;
            };
            let Ok(doc) = folio_idml::read_package(path, None) else {
                files.issues.push(rel);
                continue;
            };
            let owners: BTreeMap<_, _> = folio_preflight::item_pages(&doc, &Default::default())
                .into_iter()
                .map(|(id, page, _, _)| (id, page))
                .collect();
            for usage in rows
                .values_mut()
                .flat_map(|r| &mut r.uses)
                .filter(|u| u.document == rel)
            {
                usage.page = usage
                    .object
                    .as_ref()
                    .and_then(|id| owners.get(id))
                    .cloned()
                    .flatten();
            }
        }
    }
    files.issues.sort();
    files.issues.dedup();
    Ok(Inventory {
        assets: rows.into_values().collect(),
        duplicates,
        issues: files.issues,
    })
}

#[cfg(windows)]
fn is_reparse(path: &Path) -> Result<bool, String> {
    use std::os::windows::fs::MetadataExt;
    Ok(path
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .file_attributes()
        & 0x400
        != 0)
}
#[cfg(not(windows))]
fn is_reparse(_: &Path) -> Result<bool, String> {
    Ok(false)
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}
