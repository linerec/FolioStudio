//! Match a returned frame to the source document's manifest before trusting its label.
use crate::{docfind, format, hash, manifest::Project, named_locations, paths};
use crate::import::{Prepared, for_each_part};
use folio_links::LinkStatus;
use serde::Deserialize;
use std::{collections::HashMap, path::{Path, PathBuf}};

#[derive(Deserialize)]
struct DocumentLabel { project: String, id: String }
#[derive(Deserialize)]
struct FrameLabel { id: String, link: LinkLabel }
#[derive(Deserialize)]
struct LinkLabel { #[serde(rename = "ref")] reference: String, path: String, sha256: String }

pub(super) struct Asset {
    pub reference: format::Reference,
    pub file: PathBuf,
}

pub(super) fn read(project: &Project, p: &Prepared<'_>) -> HashMap<String, Asset> {
    if p.kind != "idml" { return HashMap::new(); }
    let Some(manifest) = source_document(project, p.idml) else { return HashMap::new() };
    let mut labels = HashMap::<String, Option<FrameLabel>>::new();
    let result = for_each_part(p.idml, &mut |name, text| {
        if !(name.starts_with("Spreads/") || name.starts_with("MasterSpreads/") || name.starts_with("Stories/")) { return; }
        for (frame, value) in folio_idml::script_labels::read(text, format::LABEL_REF) {
            labels.entry(frame).and_modify(|v| *v = None).or_insert_with(|| serde_json::from_str(&value).ok());
        }
    });
    if result.is_err() { return HashMap::new(); }
    let graphics: HashMap<_,_> = manifest.graphics.iter().map(|g| (&g.folio_id, g)).collect();
    let refs: HashMap<_,_> = manifest.references.iter().map(|r| (&r.id,r)).collect();
    let bindings = p.allow_named_locations.then(|| named_locations::load(project).ok()).flatten();
    let entries = p.links.by_owner();
    let mut hashes = HashMap::new();
    let mut matches = HashMap::new();
    for (owner, frame) in folio_links::owner_frames(p.doc) {
        let Some(Some(label)) = labels.get(&frame) else { continue };
        let link = &label.link;
        if graphics.get(&label.id).and_then(|g| g.link.as_ref()) != Some(&link.reference) { continue; }
        let Some(&reference) = refs.get(&link.reference) else { continue };
        if reference.kind != format::RefKind::Link || reference.sha256.as_ref() != Some(&link.sha256)
            || named_locations::recorded_path(reference) != Some(link.path.as_str()) { continue; }
        let file = if let Some(rel) = &reference.path {
            paths::resolve_on_disk(&project.root, rel).filter(|f| f.canonicalize().ok().zip(project.root.canonicalize().ok()).is_some_and(|(f,r)| f.starts_with(r)))
        } else { bindings.as_ref().and_then(|b| b.resolve(&link.path).ok()) };
        let Some(file) = file else { continue };
        let mut equal = |path: &Path| {
            hashes.entry(path.to_owned()).or_insert_with(|| hash::sha256_file(path).ok()).as_ref()
                .is_some_and(|(sha,n)| sha == &link.sha256 && reference.bytes == Some(*n))
        };
        if !equal(&file) { continue; }
        if let Some(LinkStatus::Found { path, .. }) = entries.get(owner.as_str()).and_then(|e| e.status.as_ref())
            && !equal(path) { continue; }
        matches.insert(owner, Asset { reference: reference.clone(), file });
    }
    matches
}

fn source_document(project: &Project, idml: &Path) -> Option<format::DocManifest> {
    let text = String::from_utf8(format::read_part(idml, "designmap.xml").ok()??).ok()?;
    let mut labels = folio_idml::script_labels::read(&text, format::LABEL_DOCUMENT).into_iter().filter(|(owner,_)| owner.is_empty());
    let label: DocumentLabel = serde_json::from_str(&labels.next()?.1).ok()?;
    if labels.next().is_some() || label.project != project.id() { return None; }
    let found = docfind::resolve(&project.root, None, &label.id).ok()??;
    let manifest = format::read_manifest(&found.on_disk(&project.root)).ok()?.0;
    (manifest.id == label.id && manifest.project == label.project).then_some(manifest)
}
