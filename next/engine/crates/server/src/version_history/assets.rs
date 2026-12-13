use super::{FolioSession, Store};
use folio_project::{assets::Asset, format::{Reference, RefKind}};
use std::{fs, io, path::Path};

fn archive(root: &Path, bytes: &[u8], expected: Option<&str>) -> io::Result<()> {
    if expected.is_some_and(|h| folio_project::hash::sha256_bytes(bytes) != h) {
        return Err(io::Error::other("자산이 변경되었습니다. 다시 확인해 주세요."));
    }
    Store::open(root, &crate::recovery::user_dir()?)?.archive_asset(bytes)?;
    Ok(())
}

pub(crate) fn archive_managed(root: &Path, asset: &Asset, path: &Path) -> Result<(),String> {
    if asset.kind == RefKind::Font { return Ok(()); }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    archive(root, &bytes, asset.sha256.as_deref()).map_err(|e| e.to_string())
}

pub(crate) fn archive_reference(f: &FolioSession, r: &Reference) -> Result<(),String> {
    let (Some(path), Some(raw)) = (&r.path, &r.sha256) else { return Ok(()); };
    let store = super::store(f).map_err(|e| e.to_string())?;
    let hash = folio_history::Hash::try_from(raw.clone()).map_err(|e| e.to_string())?;
    if store.mark_archived_asset(&hash).map_err(|e| e.to_string())? { return Ok(()); }
    let root = &f.opened.project.root;
    let file = folio_project::paths::checked_project_path(root, path.as_str())?;
    let bytes = match fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    // A user may relink an asset whose original bytes were already replaced externally.
    if folio_history::Hash::of(&bytes) == hash {
        store.archive_asset(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}
