use super::{AssetLease, inspect, manage::file};
use crate::{atomic, format, hash};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

struct Change {
    relative: String,
    before: Vec<u8>,
    after: Vec<u8>,
}
pub struct Receipt {
    root: PathBuf,
    changes: Vec<Change>,
    paths: Vec<String>,
    digest: String,
}

fn package(bytes: &[u8], losers: &BTreeSet<&str>, keep: &str) -> Result<Vec<u8>, String> {
    let mut src = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut dest = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut count = 0;
    for i in 0..src.len() {
        if src
            .by_index_raw(i)
            .map_err(|e| e.to_string())?
            .name()
            .map_err(|e| e.to_string())?
            != format::MANIFEST_PART
        {
            dest.raw_copy_file(src.by_index_raw(i).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            continue;
        }
        let mut data = Vec::new();
        src.by_index(i)
            .map_err(|e| e.to_string())?
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        let mut m: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        for field in ["references", "pins"] {
            for r in m
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if r["path"].as_str().is_some_and(|p| losers.contains(p)) {
                    r["path"] = keep.into();
                    count += 1;
                }
            }
        }
        dest.start_file(
            format::MANIFEST_PART,
            zip::write::SimpleFileOptions::default(),
        )
        .map_err(|e| e.to_string())?;
        dest.write_all(&serde_json::to_vec(&m).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    if count == 0 {
        return Err("references changed".into());
    }
    Ok(dest.finish().map_err(|e| e.to_string())?.into_inner())
}

impl Receipt {
    fn apply(&self, reverse: bool) -> Result<(), String> {
        let mut destinations = Vec::new();
        for c in &self.changes {
            let path = file(&self.root, &c.relative)?;
            let expected = if reverse { &c.after } else { &c.before };
            if std::fs::read(&path).map_err(|e| e.to_string())? != *expected {
                return Err(format!("file changed: {}", c.relative));
            }
            destinations.push(path);
        }
        for (i, (c, path)) in self.changes.iter().zip(&destinations).enumerate() {
            if let Err(err) = atomic::write_bytes(path, if reverse { &c.before } else { &c.after })
            {
                for (previous, target) in self.changes[..i].iter().zip(&destinations[..i]).rev() {
                    atomic::write_bytes(
                        target,
                        if reverse {
                            &previous.after
                        } else {
                            &previous.before
                        },
                    )
                    .map_err(|e| format!("rollback failed for {}: {e}", previous.relative))?;
                }
                return Err(err.to_string());
            }
        }
        Ok(())
    }
    pub fn undo(
        &self,
        owned: Option<&str>,
        refresh: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut lease = AssetLease::new(&self.root)?;
        for c in &self.changes {
            if c.relative.to_ascii_lowercase().ends_with(".folio")
                && Some(c.relative.as_str()) != owned
            {
                lease.document(&self.root, &c.relative)?;
            }
        }
        self.verify_targets()?;
        self.finish(true, owned, refresh)
    }
    fn finish(
        &self,
        reverse: bool,
        owned: Option<&str>,
        refresh: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.apply(reverse)?;
        if self
            .changes
            .iter()
            .any(|c| Some(c.relative.as_str()) == owned)
        {
            if let Err(e) = refresh() {
                self.apply(!reverse)?;
                return Err(e);
            }
        }
        Ok(())
    }
    fn verify_targets(&self) -> Result<(), String> {
        for p in &self.paths {
            if hash::sha256_file(&file(&self.root, p)?)
                .map_err(|e| e.to_string())?
                .0
                != self.digest
            {
                return Err(format!("file changed: {p}"));
            }
        }
        Ok(())
    }
    pub fn changed(&self) -> usize {
        self.changes.len()
    }
}

pub fn consolidate(
    root: &Path,
    keep: &str,
    owned: Option<&str>,
    refresh: impl FnOnce() -> Result<(), String>,
) -> Result<Receipt, String> {
    consolidate_before(root, keep, owned, |_, _| Ok(()), refresh)
}

pub fn consolidate_before(root: &Path, keep: &str, owned: Option<&str>,
    before: impl FnOnce(&super::Asset, &Path) -> Result<(), String>,
    refresh: impl FnOnce() -> Result<(), String>) -> Result<Receipt, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    file(&root, keep)?;
    let mut lease = AssetLease::new(&root)?;
    let inv = inspect(&root, true, false, None)?;
    if !inv.issues.is_empty() {
        return Err("incomplete inventory".into());
    }
    let group = inv
        .duplicates
        .iter()
        .find(|g| g.iter().any(|p| p == keep))
        .ok_or("no duplicates")?;
    let losers: BTreeSet<_> = group
        .iter()
        .filter(|p| p.as_str() != keep)
        .map(String::as_str)
        .collect();
    let mut documents = BTreeSet::new();
    for row in &inv.assets {
        if !group.contains(&row.key) {
            continue;
        }
        if !matches!(row.status, "ok" | "unused")
            || row.key.to_ascii_lowercase().ends_with(".folio")
            || row.key.to_ascii_lowercase().ends_with(".foliobook")
            || row.key.to_ascii_lowercase().ends_with(".foliolibrary")
        {
            return Err("protected asset group".into());
        }
        if row.key != keep {
            for u in &row.uses {
                if !u.document.to_ascii_lowercase().ends_with(".folio") {
                    return Err("protected container reference".into());
                }
                documents.insert(&u.document);
            }
        }
    }
    if documents.is_empty() {
        return Err("no references to merge".into());
    }
    let mut changes = Vec::new();
    let mut digests = BTreeMap::new();
    for doc in documents {
        if Some(doc.as_str()) != owned {
            lease.document(&root, doc)?;
        }
        let before = std::fs::read(file(&root, doc)?).map_err(|e| e.to_string())?;
        let after = package(&before, &losers, keep)?;
        digests.insert(doc, hash::sha256_bytes(&after));
        changes.push(Change {
            relative: doc.clone(),
            before,
            after,
        });
    }
    let mut books = BTreeSet::new();
    for row in &inv.assets {
        if !digests.contains_key(&row.key) {
            continue;
        }
        for u in &row.uses {
            if !u.document.to_ascii_lowercase().ends_with(".foliobook") || row.status != "ok" {
                return Err("protected container reference".into());
            }
            books.insert(&u.document);
        }
    }
    for book in books {
        let before = std::fs::read(file(&root, book)?).map_err(|e| e.to_string())?;
        let mut value: Value = serde_json::from_slice(&before).map_err(|e| e.to_string())?;
        for member in value["documents"].as_array_mut().ok_or("invalid book")? {
            if let Some(digest) = member["path"]
                .as_str()
                .and_then(|p| digests.get(&p.to_owned()))
            {
                member["sha256"] = (*digest).clone().into();
            }
        }
        let after = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
        changes.push(Change {
            relative: book.clone(),
            before,
            after,
        });
    }
    let digest = inv
        .assets
        .iter()
        .find(|r| r.key == keep)
        .and_then(|r| r.sha256.clone())
        .ok_or("missing digest")?;
    let receipt = Receipt {
        root,
        changes,
        paths: group.clone(),
        digest,
    };
    receipt.verify_targets()?;
    let row = inv.assets.iter().find(|a| a.key == keep).ok_or("unknown asset")?;
    before(row, &file(&receipt.root, keep)?)?;
    receipt.finish(false, owned, refresh)?;
    Ok(receipt)
}
