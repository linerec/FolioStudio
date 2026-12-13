use super::{Files, inspect, is_reparse, walk};
use crate::{format, lock, manifest, paths};
use std::path::{Path, PathBuf};

pub(super) fn file(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.starts_with('@') || rel.split('/').any(|p| p.starts_with('.')) {
        return Err("protected path".into());
    }
    let path = paths::checked_project_path(root, rel)?;
    let mut component = root.to_owned();
    for part in crate::RelPath::parse(rel)
        .map_err(|e| e.to_string())?
        .as_str()
        .split('/')
    {
        component.push(part);
        if component
            .symlink_metadata()
            .map_err(|e| e.to_string())?
            .is_symlink()
            || is_reparse(&component)?
        {
            return Err("linked path".into());
        }
    }
    if !path.is_file() {
        return Err("missing file".into());
    }
    Ok(path)
}

pub struct AssetLease(Vec<lock::LockGuard>);

impl AssetLease {
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        manifest::load(root).map_err(|e| e.to_string())?;
        for dir in [root.join(".folio"), root.join(".folio/locks")] {
            if let Ok(m) = dir.symlink_metadata() {
                if m.is_symlink() || !m.is_dir() || is_reparse(&dir)? {
                    return Err("unsafe lock directory".into());
                }
            }
        }
        let mut lease = Self(Vec::new());
        lease.take(root, "project-asset-management", "folio.project")?;
        Ok(lease)
    }
    fn take(&mut self, root: &Path, id: &str, rel: &str) -> Result<(), String> {
        let safe: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let lock_path = root.join(".folio/locks").join(format!("{safe}.json"));
        if lock_path.symlink_metadata().is_ok_and(|m| m.is_symlink())
            || (lock_path.exists() && is_reparse(&lock_path)?)
        {
            return Err("unsafe lock file".into());
        }
        match lock::acquire(root, id, rel).map_err(|e| e.to_string())? {
            lock::Acquired::Held { guard, .. } => {
                self.0.push(guard);
                Ok(())
            }
            lock::Acquired::HeldBy { .. } => Err(format!("document in use: {rel}")),
        }
    }
    pub(super) fn document(&mut self, root: &Path, rel: &str) -> Result<(), String> {
        let (m, _) = format::read_manifest(&file(root, rel)?).map_err(|e| e.to_string())?;
        self.take(root, &m.id, rel)
    }
}

/// Retain document locks until the native trash call finishes.
pub fn trash_lease(root: &Path, rel: &str, owned: Option<&Path>) -> Result<AssetLease, String> {
    trash_lease_before(root, rel, owned, |_, _| Ok(()))
}

pub fn trash_lease_before(root: &Path, rel: &str, owned: Option<&Path>,
    before: impl FnOnce(&super::Asset, &Path) -> Result<(), String>) -> Result<AssetLease, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    file(&root, rel)?;
    let mut lease = AssetLease::new(&root)?;
    let mut files = Files {
        containers: vec![],
        disk: Default::default(),
        issues: vec![],
    };
    walk(&root, &root, &mut files, false)?;
    if !files.issues.is_empty() {
        return Err("incomplete inventory".into());
    }
    for (doc, path) in &files.containers {
        if doc == rel {
            return Err("protected container".into());
        }
        if doc.to_ascii_lowercase().ends_with(".folio") && Some(path.as_path()) != owned {
            lease.document(&root, doc)?;
        }
    }
    let inventory = inspect(&root, true, false, None)?;
    let row = inventory
        .assets
        .iter()
        .find(|r| r.key == rel)
        .ok_or("unknown asset")?;
    if !inventory.issues.is_empty()
        || row.status != "unused"
        || matches!(
            row.kind,
            format::RefKind::Embedded | format::RefKind::Preview
        )
        || inventory.assets.iter().any(|r| {
            r.status == "missing"
                && r.uses.iter().any(|u| {
                    (u.sha256.is_some() && u.sha256 == row.sha256)
                        || (u.sha256.is_none() && r.name.eq_ignore_ascii_case(&row.name))
                })
        })
    {
        return Err("asset protected or in use".into());
    }
    before(row, &file(&root, rel)?)?;
    Ok(lease)
}
