use super::{Rows, Usage, basename, entry};
use crate::{
    RelPath, book,
    format::{self, RefKind},
    library,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(super) fn collect(
    root: &Path,
    rel: &str,
    path: &Path,
    rows: &mut Rows,
    disk: &BTreeMap<String, (PathBuf, u64)>,
) -> Result<(), String> {
    let usage = |id: &str, kind, sha256, bytes, object| Usage {
        document: rel.to_owned(),
        reference: id.to_owned(),
        object,
        kind,
        page: None,
        graphic: None,
        named: false,
        sha256,
        bytes,
    };
    if rel.to_ascii_lowercase().ends_with(".folio") {
        let (manifest, _) = format::read_manifest(path).map_err(|e| e.to_string())?;
        let mut objects: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for graphic in &manifest.graphics {
            for id in [&graphic.link, &graphic.embedded, &graphic.preview]
                .into_iter()
                .flatten()
            {
                objects.entry(id).or_default().push((
                    graphic.frame.as_deref().unwrap_or(&graphic.self_id),
                    &graphic.self_id,
                ));
            }
        }
        for r in &manifest.references {
            let path = r
                .path
                .as_ref()
                .map(RelPath::as_str)
                .or_else(|| r.hint.as_deref().filter(|h| h.starts_with('@')));
            let name = path
                .or(r.original_name.as_deref())
                .or(r.hint.as_deref())
                .map(basename)
                .or_else(|| r.font.as_ref().map(|f| f.family.as_str()))
                .unwrap_or(&r.id);
            let add = |object| {
                let mut u = usage(&r.id, r.kind, r.sha256.clone(), r.bytes, object);
                u.named = crate::named_locations::portable(r).is_some();
                u
            };
            if let Some(ids) = objects.get(r.id.as_str()) {
                for &(frame, graphic) in ids {
                    let mut u = add(Some(frame.to_owned()));
                    u.graphic = Some(graphic.to_owned());
                    entry(rows, path, name, u);
                }
            } else {
                entry(rows, path, name, add(None));
            }
        }
        for pin in &manifest.pins {
            if manifest
                .references
                .iter()
                .any(|r| r.id == pin.reference && r.path.as_ref() == Some(&pin.path))
            {
                continue;
            }
            entry(
                rows,
                Some(pin.path.as_str()),
                pin.path.file_name(),
                usage(
                    &pin.reference,
                    pin.kind,
                    Some(pin.sha256.clone()),
                    Some(pin.bytes),
                    None,
                ),
            );
        }
    } else if rel.to_ascii_lowercase().ends_with(".foliobook") {
        for member in book::read(root, rel)?.documents {
            let p = RelPath::parse(&member.path).map_err(|e| e.to_string())?;
            entry(
                rows,
                Some(p.as_str()),
                p.file_name(),
                usage(&member.id, RefKind::File, Some(member.sha256), None, None),
            );
        }
    } else {
        #[derive(serde::Deserialize)]
        struct Links {
            #[serde(default)]
            links: BTreeMap<String, folio_model::library::Dependency>,
        }
        for asset in library::read(root, rel)?.assets {
            let p = RelPath::parse(&asset.path).map_err(|e| e.to_string())?;
            entry(
                rows,
                Some(p.as_str()),
                p.file_name(),
                usage(&asset.id, RefKind::File, Some(asset.sha256), None, None),
            );
            let (native, _) = disk.get(p.as_str()).ok_or("missing library snapshot")?;
            let links: Links = serde_json::from_reader(std::io::BufReader::new(
                std::fs::File::open(native).map_err(|e| e.to_string())?,
            ))
            .map_err(|e| e.to_string())?;
            for (id, dep) in links.links {
                let p = RelPath::parse(&dep.path).map_err(|e| e.to_string())?;
                entry(
                    rows,
                    Some(p.as_str()),
                    p.file_name(),
                    usage(
                        &id,
                        RefKind::Link,
                        Some(dep.sha256),
                        None,
                        Some(asset.id.clone()),
                    ),
                );
            }
        }
    }
    Ok(())
}
