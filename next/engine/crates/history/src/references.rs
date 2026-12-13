use crate::{Font, Hash, Store};
use folio_project::{format, paths::checked_project_path};
use std::{collections::BTreeMap, io, path::Path};

impl Store {
    /// Preserve referenced asset bytes before an external change can replace them.
    pub fn capture_references(&self, root: &Path, manifest: &format::DocManifest) -> io::Result<(BTreeMap<String, Hash>, Vec<Font>)> {
    let mut assets = BTreeMap::new();
    let mut fonts = Vec::new();
    let project_paths: std::collections::BTreeSet<_> = manifest
        .references
        .iter()
        .filter_map(|r| r.path.as_ref().map(|p| p.as_str().to_owned()))
        .collect();
    for reference in manifest.references.iter().cloned() {
        let Some(raw) = reference.sha256 else {
            continue;
        };
        let hash = Hash::try_from(raw).map_err(io::Error::other)?;
        if reference.kind == format::RefKind::Font {
            if let Some(info) = reference.font {
                fonts.push(Font {
                    name: info.postscript,
                    version: info.version,
                    hash,
                });
            }
        } else if let Some(path) = reference.path {
            let name = path.as_str();
            let (tree_path, bytes) = if name.starts_with("assets/") {
                (name.to_owned(), self.asset(name, &hash)?)
            } else {
                // A placed project link may sit beside the document. The manifest keeps
                // its original relative path. History indexes the verified bytes in assets/.
                let mut key = format!("assets/linked-{}", hash.as_str());
                while project_paths.contains(&key) {
                    key.push('_');
                }
                let bytes = match self.read_blob(&hash) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        let file = checked_project_path(root, name).map_err(io::Error::other)?;
                        std::fs::read(file)?
                    }
                };
                (key, bytes)
            };
            if Hash::of(&bytes) != hash {
                return Err(io::Error::other("자산의 내용이 기록된 해시와 다릅니다."));
            }
            self.archive_blob(&bytes)?;
            assets.insert(tree_path, hash);
        }
    }
        Ok((assets, fonts))
    }
}
