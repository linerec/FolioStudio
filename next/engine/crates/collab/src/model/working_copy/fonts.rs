use super::*;
use folio_project::format::{RefKind, Reference};

/// The destination is the unpublished working copy. Only manifest-declared
/// project files can be candidates, never a font from the host's font store.
pub(super) fn copy(
    source: &Path,
    destination: &Path,
    references: &[Reference],
) -> io::Result<Vec<Reference>> {
    let root = manifest::find_root(source);
    let mut result = Vec::new();
    for reference in references.iter().filter(|r| r.kind == RefKind::Font) {
        let mut r = reference.clone();
        r.hint = None;
        r.original_name = None;
        r.extra.clear();
        r.path = None;
        r.bytes = None;
        r.sha256 = None;
        if let Some(facts) = &mut r.font {
            facts.reason = None;
        }
        if let Some((file, key, ext)) = candidate(root.as_deref(), reference) {
            let stage = destination.join(format!(".font-{}", folio_project::util::uuid_v4()));
            let bytes = fs::copy(&file, &stage)?;
            if reference.bytes == Some(bytes)
                && folio_project::hash::sha256_file(&stage)?.0 == key.as_str()
                && folio_project::import::shareable_font(&stage)
            {
                let rel = RelPath::parse(&format!("Document fonts/{}.{ext}", key.as_str()))
                    .map_err(err)?;
                fs::create_dir_all(destination.join("Document fonts"))?;
                let target = rel.to_native(destination);
                if target.exists() {
                    fs::remove_file(stage)?;
                } else {
                    fs::rename(stage, target)?;
                }
                r.path = Some(rel);
                r.bytes = Some(bytes);
                r.sha256 = Some(key.into());
            } else {
                fs::remove_file(stage)?;
            }
        }
        if r.path.is_none() && r.status.as_deref() == Some("copied") {
            r.status = Some("missing".into());
            if let Some(facts) = &mut r.font {
                facts.status = "missing".into();
            }
        }
        result.push(r);
    }
    Ok(result)
}

fn candidate(root: Option<&Path>, r: &Reference) -> Option<(std::path::PathBuf, Digest, String)> {
    if r.status.as_deref() != Some("copied") || r.font.as_ref()?.status != "copied" {
        return None;
    }
    let path = folio_project::paths::checked_project_path(root?, r.path.as_ref()?.as_str()).ok()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") || !path.is_file() {
        return None;
    }
    Some((path, Digest::try_from(r.sha256.clone()?).ok()?, ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_only_verified_editable_faces_to_document_fonts() {
        let path = std::env::var_os("FOLIO_USER_DATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(folio_project::util::uuid_v4());
        fs::create_dir_all(&path).unwrap();
        manifest::create(&path, "Host").unwrap();
        let dest = path.join("copy");
        fs::create_dir(&dest).unwrap();
        let mut refs = Vec::new();
        for (index, fs_type) in [8u16, 2, 4, 512, 8].into_iter().enumerate() {
            let mut sfnt = vec![0; 38];
            sfnt[..6].copy_from_slice(&[0, 1, 0, 0, 0, 1]);
            sfnt[12..16].copy_from_slice(b"OS/2");
            sfnt[20..24].copy_from_slice(&28u32.to_be_bytes());
            sfnt[24..28].copy_from_slice(&10u32.to_be_bytes());
            sfnt[36..].copy_from_slice(&fs_type.to_be_bytes());
            let filename = format!("font{index}.ttf");
            fs::write(path.join(&filename), &sfnt).unwrap();
            refs.push(
                serde_json::from_value(serde_json::json!({
                    "id": filename, "path": filename, "kind": "font", "status":"copied",
                    "font":{"family":"Test","style":"Regular","status":"copied"},
                    "sha256": if index == 4 { Digest::of(b"changed") } else { Digest::of(&sfnt) },
                    "bytes":38, "hint":"host path", "originalName":"original"
                }))
                .unwrap(),
            );
        }
        let result = copy(&path.join("document.folio"), &dest, &refs).unwrap();
        assert!(result[0].path.as_ref().unwrap().to_native(&dest).is_file());
        assert!(
            result[1..]
                .iter()
                .all(|r| r.path.is_none() && r.sha256.is_none())
        );
        assert!(
            result
                .iter()
                .all(|r| r.hint.is_none() && r.original_name.is_none())
        );
        assert_eq!(
            fs::read_dir(dest.join("Document fonts")).unwrap().count(),
            1
        );
        fs::remove_dir_all(path).unwrap();
    }
}
