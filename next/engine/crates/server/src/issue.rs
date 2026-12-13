use folio_project::{
    RelPath,
    format::{self, GraphicRefs, PartAction},
    idmlparts, manifest,
    newdoc::{FontChoice, NewDocument},
    newfile, paths, util,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn document_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let rel = RelPath::parse(raw).map_err(|e| e.to_string())?;
    if !rel.file_name().to_lowercase().ends_with(".folio")
        || rel
            .names()
            .any(|s| s.eq_ignore_ascii_case(".folio") || s.starts_with('@'))
    {
        return Err("a project document is required".into());
    }
    let path = paths::checked_project_path(root, raw)?;
    let parent = path
        .parent()
        .ok_or("missing parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if manifest::find_root(&parent).as_ref()
        != Some(&root.canonicalize().map_err(|e| e.to_string())?)
    {
        return Err("outside_project".into());
    }
    Ok(path)
}

pub(crate) fn target(r: &Value, root: &Path) -> Result<newfile::Target, String> {
    let folder = r["folder"].as_str().unwrap_or("");
    if !folder.is_empty() {
        RelPath::parse(folder).map_err(|e| e.to_string())?;
    }
    let target = newfile::resolve(
        root,
        folder,
        r["name"].as_str().ok_or("name required")?,
        ".folio",
    )?;
    document_path(root, &target.path)?;
    if target.exists {
        return Err("name_collision".into());
    }
    Ok(target)
}

fn refs(g: &GraphicRefs) -> impl Iterator<Item = &String> {
    [&g.link, &g.preview, &g.embedded].into_iter().flatten()
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn run(r: &Value, s: Option<&crate::Session>, preview: bool) -> Result<Value, String> {
    let root = crate::attach_paths::project_root(s)?;
    let source = document_path(&root, r["source"].as_str().ok_or("source required")?)?;
    if preview {
        return folio_edit::Editor::new(crate::edit::package_parts(&source)?)
            .issue_preview()
            .map_err(|e| e.to_string());
    }
    let opt = serde_json::from_value(r.get("options").cloned().unwrap_or_else(|| json!({})))
        .map_err(|e| e.to_string())?;
    let target = target(r, &root)?;
    let dest = document_path(&root, &target.path)?;
    // Read one saved revision for both the editor and the package writer, even if the source is saved again.
    let temp = || Temp(dest.with_file_name(format!(".issue-{}.tmp", util::uuid_v4())));
    let snapshot = temp();
    std::io::copy(
        &mut fs::File::open(&source).map_err(|e| e.to_string())?,
        &mut fs::File::create_new(&snapshot.0).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let (mut m, entries) = format::read_manifest(&snapshot.0).map_err(|e| e.to_string())?;
    if m.project != manifest::load(&root).map_err(|e| e.to_string())?.id() {
        return Err("document belongs to another project".into());
    }
    let font = m.references.iter().find_map(|r| r.font.as_ref());
    let defaults = NewDocument::letter(FontChoice {
        family: font.map_or("Arial", |f| &f.family).into(),
        style: font.map_or("Regular", |f| &f.style).into(),
        postscript: font.map_or("ArialMT", |f| &f.postscript).into(),
        font_type: "TrueType".into(),
    })
    .parts()?
    .into_iter()
    .collect();
    let old = crate::edit::package_parts(&snapshot.0)?;
    let mut result = folio_edit::Editor::new(old.clone())
        .new_issue(
            opt,
            &target.file_name,
            &defaults,
            idmlparts::GRAPHIC_ELEMENTS,
        )
        .map_err(|e| e.to_string())?;
    let original_refs: BTreeSet<_> = m.graphics.iter().flat_map(refs).cloned().collect();
    let mut present = BTreeSet::new();
    for (part, t) in &result.parts {
        if part.starts_with("Spreads/")
            || part.starts_with("MasterSpreads/")
            || part.starts_with("Stories/")
        {
            let ix = folio_edit::xml::Index::scan(t).map_err(|e| e.to_string())?;
            present.extend(
                (0..ix.nodes.len())
                    .filter(|&i| {
                        idmlparts::GRAPHIC_ELEMENTS.contains(&ix.local(t, i))
                            || matches!(ix.local(t, i), "Movie" | "Sound")
                    })
                    .filter_map(|i| ix.value(t, i, "Self")),
            );
        }
    }
    let previous_graphics = m.graphics.len();
    let previous_references = m.references.len();
    m.graphics.retain(|g| present.contains(&g.self_id));
    let retained: BTreeSet<_> = m.graphics.iter().flat_map(refs).cloned().collect();
    let keep = |id: &String| !original_refs.contains(id) || retained.contains(id);
    m.references.retain(|r| keep(&r.id));
    m.pins.retain(|p| keep(&p.reference));
    result
        .cleared
        .insert("graphics".into(), previous_graphics - m.graphics.len());
    result.cleared.insert(
        "references".into(),
        previous_references - m.references.len(),
    );
    result.kept.insert("graphics".into(), m.graphics.len());
    result.kept.insert("references".into(), m.references.len());
    for part in entries
        .iter()
        .filter(|s| s.starts_with("folio/") && s.as_str() != format::MANIFEST_PART)
    {
        result
            .skipped
            .push(json!({"name":part,"reason":"previousIssueMetadata"}));
    }
    m.id = util::uuid_v4();
    m.created = util::now_rfc3339();
    m.saved = m.created.clone();
    m.source = None;
    m.import_report = None;
    m.saved_lines = None;
    let dm = result
        .parts
        .get_mut("designmap.xml")
        .ok_or("designmap missing")?;
    let mut edits = idmlparts::Edits {
        document_labels: vec![(
            format::LABEL_DOCUMENT.into(),
            json!({"id":m.id,"project":m.project,"format":format::VERSION}).to_string(),
        )],
        ..Default::default()
    };
    if let (Some(new), _) = idmlparts::rewrite("designmap.xml", dm, &mut edits) {
        *dm = new;
    }
    let staged = temp();
    let added = result
        .parts
        .iter()
        .filter(|(name, _)| !old.contains_key(*name))
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect::<Vec<_>>();
    format::write_folio_with_parts(
        &staged.0,
        &snapshot.0,
        &mut |name, _| {
            Ok(match (old.get(name), result.parts.get(name)) {
                (Some(_), None) => PartAction::Drop,
                (Some(before), Some(after)) if before != after => {
                    PartAction::Replace(after.clone())
                }
                _ => PartAction::Keep,
            })
        },
        &m,
        None,
        None,
        &added,
    )
    .map_err(|e| e.to_string())?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let publish = folio_package::fsops::rename_no_replace(&staged.0, &dest);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let publish = fs::hard_link(&staged.0, &dest);
    publish.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "name_collision".to_owned()
        } else {
            e.to_string()
        }
    })?;
    Ok(
        json!({"path":target.path,"kept":result.kept,"cleared":result.cleared,"skipped":result.skipped}),
    )
}
