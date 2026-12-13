mod fonts;
pub mod archive;
pub(crate) mod asset_access;
use super::{catalog::Catalog, space::Space};
use crate::store::blobs::{BlobStore, Digest, verified};
use folio_edit::{
    Editor,
    xml::{Index, escape},
};
use folio_project::{
    RelPath,
    format::{self, DocManifest, PartAction},
    manifest,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

/// The same per-file limit as asset uploads and working copy transfers.
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const CONTAINER: &str = r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="designmap.xml" media-type="text/xml"/></rootfiles></container>"#;
fn err(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}
type Parts = BTreeMap<String, String>;
#[derive(Default)]
struct Scope {
    pages: BTreeSet<String>,
    objects: BTreeSet<String>,
    stories: BTreeSet<String>,
    /// Kept threads (16-23): the story ranges this copy holds, by story id, and the assigned
    /// frames with their links inside the copy. Other frames of those stories stay out.
    clips: BTreeMap<String, String>,
    frames: BTreeMap<String, (Option<String>, Option<String>)>,
}
fn open_attributes(xml: &str, ix: &Index, n: usize, names: &[&str]) -> String {
    let mut s = format!("<{}", &xml[ix.nodes[n].name.clone()]);
    for name in names {
        if let Some(v) = ix.value(xml, n, name) {
            s.push_str(&format!(r#" {name}="{}""#, escape(&v)));
        }
    }
    s
}
fn shell(xml: &str, ix: &Index, n: usize, body: &str) -> String {
    let node = &ix.nodes[n];
    if node.empty {
        return xml[node.start..node.end].into();
    }
    format!(
        "{}{body}{}",
        &xml[node.start..node.open_end],
        &xml[node.close_start..node.end]
    )
}
fn spread(xml: &str, s: &Scope) -> io::Result<String> {
    let ix = Index::scan(xml).map_err(err)?;
    let root = ix.roots().next().ok_or_else(|| err("missingSpread"))?;
    let spread = *ix
        .children(root)
        .first()
        .filter(|&&i| ix.local(xml, i) == "Spread")
        .ok_or_else(|| err("missingSpread"))?;
    let mut body = String::new();
    for &n in ix.children(spread) {
        let id = ix.attr(xml, n, "Self").unwrap_or("");
        if ix.local(xml, n) == "Page" && !s.pages.contains(id) {
            let mut page = open_attributes(
                xml,
                &ix,
                n,
                &["Self", "Name", "GeometricBounds", "ItemTransform"],
            );
            page.push_str(" AppliedMaster=\"n\"/>");
            body += &page;
        } else if ix.local(xml, n) == "Page"
            || s.objects.contains(id)
                && ix
                    .nodes
                    .iter()
                    .enumerate()
                    .skip(n)
                    .take_while(|(_, child)| child.start < ix.nodes[n].end)
                    .all(|(i, _)| {
                        ix.attr(xml, i, "ParentStory").is_none_or(|story| {
                            s.objects.contains(story)
                                && (!s.clips.contains_key(story)
                                    || ix.attr(xml, i, "Self").is_some_and(|f| s.frames.contains_key(f)))
                        })
                    })
        {
            let node = &ix.nodes[n];
            let mut item = xml[node.start..node.end].to_owned();
            for (frame, (previous, next)) in &s.frames {
                if item.contains(&format!("Self=\"{frame}\"")) {
                    item = super::thread::relink(&item, frame, previous.as_deref(), next.as_deref()).map_err(err)?;
                }
            }
            body += &item;
        }
    }
    Ok(shell(xml, &ix, root, &shell(xml, &ix, spread, &body)))
}
fn design(xml: &str, parts: &Parts, s: &Scope) -> io::Result<String> {
    let ix = Index::scan(xml).map_err(err)?;
    let root = ix.roots().next().ok_or_else(|| err("missingDesignmap"))?;
    if ix.local(xml, root) != "Document" {
        return Err(err("missingDesignmap"));
    }
    let mut doc = open_attributes(
        xml,
        &ix,
        root,
        &[
            "xmlns:idPkg",
            "Self",
            "DOMVersion",
            "ActiveLayer",
            "RGBProfile",
            "CMYKProfile",
        ],
    );
    doc += &format!(
        " StoryList=\"{}\">",
        escape(&s.stories.iter().cloned().collect::<Vec<_>>().join(" "))
    );
    for &n in ix.children(root) {
        let tag = ix.local(xml, n);
        if let Some(src) = ix.value(xml, n, "src") {
            if parts.contains_key(&src) {
                doc += &format!("<idPkg:{tag} src=\"{}\"/>", escape(&src));
            }
        } else if tag == "Layer" {
            doc += &open_attributes(
                xml,
                &ix,
                n,
                &[
                    "Self",
                    "Name",
                    "Visible",
                    "Printable",
                    "Locked",
                    "LayerColor",
                    "IgnoreWrap",
                ],
            );
            doc += "/>";
        } else if tag == "Section" {
            doc += &open_attributes(
                xml,
                &ix,
                n,
                &[
                    "Self",
                    "PageStart",
                    "Length",
                    "ContinueNumbering",
                    "PageNumberStart",
                    "PageNumberStyle",
                    "SectionPrefix",
                    "IncludeSectionPrefix",
                ],
            );
            doc += "/>";
        }
    }
    doc += "</Document>";
    Ok(doc)
}
/// What the working copy leaves out of every part (author metadata, labels, embedded
/// originals, link metadata, XML structure, events).
pub(crate) const STRIPPED: [&str; 6] = ["Label", "MetadataPacketPreference", "Contents", "LinkMetadata", "XMLStory", "Events"];

/// One object as a participant holds it: the working copy's form of the host's bytes. The host
/// issues versions of this form and compares a participant's change against it (collab-c16).
pub(crate) fn shown_object(xml: &str) -> io::Result<String> {
    portable(xml, &mut BTreeSet::new(), &mut BTreeSet::new())
}

/// Where an element sits: the nearest element with `Self` at or above it, and the steps from
/// there (name and place among same-named siblings), so that a participant's text edits around
/// it do not move it.
fn place(xml: &str, ix: &Index, mut i: usize, skip: &dyn Fn(usize) -> bool) -> (Option<String>, Vec<(String, usize)>) {
    let mut steps = Vec::new();
    loop {
        if let Some(id) = ix.attr(xml, i, "Self") {
            steps.reverse();
            return (Some(id.to_owned()), steps);
        }
        let name = ix.local(xml, i);
        let Some(parent) = ix.nodes[i].parent else {
            steps.push((name.to_owned(), 0));
            steps.reverse();
            return (None, steps);
        };
        let ordinal = ix.children(parent).iter().take_while(|&&c| c != i).filter(|&&c| !skip(c) && ix.local(xml, c) == name).count();
        steps.push((name.to_owned(), ordinal));
        i = parent;
    }
}

/// Puts what the working copy left out of the host's `raw` object back into a participant's
/// `replacement` of it: each left-out element goes under the same owner, after the same number
/// of siblings. An element whose owner the participant removed goes with it.
pub(crate) fn restore_stripped(raw: &str, replacement: &str) -> String {
    let (Ok(ix), Ok(nx)) = (Index::scan(raw), Index::scan(replacement)) else {
        return replacement.to_owned();
    };
    let stripped = |i: usize| STRIPPED.contains(&ix.local(raw, i));
    let mut owners = BTreeMap::new();
    for j in 0..nx.nodes.len() {
        owners.entry(place(replacement, &nx, j, &|_| false)).or_insert(j);
    }
    // (position, 1 for a whole empty owner) → what goes there. At one position the owner is
    // rewritten first, then whatever goes before it.
    let mut inserts: BTreeMap<(usize, u8), (Option<usize>, String)> = BTreeMap::new();
    let mut end = 0;
    for (i, n) in ix.nodes.iter().enumerate() {
        if n.start < end || !stripped(i) {
            continue;
        }
        end = n.end;
        let Some(parent) = n.parent else { continue };
        let Some(&owner) = owners.get(&place(raw, &ix, parent, &stripped)) else { continue };
        let before = ix.children(parent).iter().take_while(|&&c| c != i).filter(|&&c| !stripped(c)).count();
        let at = match before.checked_sub(1).and_then(|k| nx.children(owner).get(k)) {
            Some(&sibling) => nx.nodes[sibling].end,
            None if before == 0 => nx.nodes[owner].open_end,
            None => nx.nodes[owner].close_start,
        };
        // Everything for an empty owner goes into it in one piece, in the raw order.
        let (at, empty) = if nx.nodes[owner].empty { ((nx.nodes[owner].start, 1), Some(owner)) } else { ((at, 0), None) };
        inserts.entry(at).or_insert((empty, String::new())).1.push_str(&raw[n.start..n.end]);
    }
    let mut out = replacement.to_owned();
    for ((at, _), (empty, text)) in inserts.into_iter().rev() {
        match empty {
            // `<Owner …/>` becomes `<Owner …>text</Owner>`
            Some(owner) => {
                let node = &nx.nodes[owner];
                let name = &replacement[node.name.clone()];
                let open = replacement[node.start..node.end - 2].trim_end();
                out.replace_range(node.start..node.end, &format!("{open}>{text}</{name}>"));
            }
            None => out.insert_str(at, &text),
        }
    }
    out
}

/// Strip author metadata, embedded originals, external locations and file hints.
/// Graphics are supplied by verified content-addressed references only.
fn portable(
    xml: &str,
    ids: &mut BTreeSet<String>,
    refs: &mut BTreeSet<String>,
) -> io::Result<String> {
    let ix = Index::scan(xml).map_err(err)?;
    let mut spans = Vec::new();
    let mut end = 0;
    for (i, n) in ix.nodes.iter().enumerate() {
        if n.start < end {
            continue;
        }
        if STRIPPED.contains(&ix.local(xml, i)) {
            spans.push(n.start..n.end);
            end = n.end;
            continue;
        }
        if let Some(id) = ix.value(xml, i, "Self") {
            ids.insert(id);
        }
        for a in ix.attrs(xml, i) {
            let name = &xml[a.name.0..a.name.1];
            let decoded = ix
                .value(xml, i, name)
                .ok_or_else(|| err("invalidAttribute"))?;
            let v = decoded.as_str();
            if name.eq_ignore_ascii_case("hint")
                || name == "LinkResourceURI" && !v.starts_with("folio:ref/")
                || v.to_ascii_lowercase().contains("file:")
                || v.contains(":\\")
                || v.starts_with("\\\\")
                || v.starts_with("/") && !name.starts_with("xmlns")
            {
                return Err(err("nonPortableReference"));
            }
            if let Some(id) = v.strip_prefix("folio:ref/") {
                refs.insert(id.into());
            }
        }
    }
    let mut clean = xml.to_owned();
    for range in spans.into_iter().rev() {
        clean.replace_range(range, "");
    }
    Ok(clean)
}
fn select(editor: &Editor, scope: &mut Scope) -> io::Result<Parts> {
    let mut selected = Parts::new();
    for (name, xml) in editor.parts() {
        if name.starts_with("Spreads/") && name.ends_with(".xml") {
            selected.insert(name.clone(), spread(xml, scope)?);
        } else if name.starts_with("Stories/") && name.ends_with(".xml") {
            let ix = Index::scan(xml).map_err(err)?;
            if let Some(id) = (0..ix.nodes.len())
                .find(|&i| ix.local(xml, i) == "Story" && ix.attr(xml, i, "Self").is_some())
                .and_then(|i| ix.value(xml, i, "Self"))
            {
                if scope.objects.contains(&id) {
                    let text = scope.clips.get(&id).cloned().unwrap_or_else(|| xml.clone());
                    scope.stories.insert(id);
                    selected.insert(name.clone(), text);
                }
            }
        } else if matches!(
            name.as_str(),
            "Resources/Fonts.xml"
                | "Resources/Styles.xml"
                | "Resources/Graphic.xml"
                | "Resources/Preferences.xml"
        ) || name.starts_with("MasterSpreads/") && name.ends_with(".xml")
        {
            selected.insert(name.clone(), xml.clone());
        }
    }
    let design = design(
        editor
            .part("designmap.xml")
            .ok_or_else(|| err("missingDesignmap"))?,
        &selected,
        scope,
    )?;
    selected.insert("designmap.xml".into(), design);
    selected.insert("META-INF/container.xml".into(), CONTAINER.into());
    Ok(selected)
}

fn assets(
    m: &mut DocManifest,
    ids: &BTreeSet<String>,
    mut refs: BTreeSet<String>,
    blobs: &dyn BlobStore,
    dir: &Path,
) -> io::Result<BTreeSet<Digest>> {
    m.graphics.retain(|g| {
        ids.contains(&g.self_id) || g.frame.as_ref().is_some_and(|id| ids.contains(id))
    });
    for g in &m.graphics {
        refs.extend(
            [&g.link, &g.preview, &g.embedded]
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    m.references.retain(|r| refs.contains(&r.id));
    if m.references.len() != refs.len() {
        return Err(err("missingAssetReference"));
    }
    let mut hashes = BTreeSet::new();
    for r in &mut m.references {
        let key = asset_key(r)?;
        let data = verified(blobs, &key)?;
        fs::create_dir_all(dir.join("assets"))?;
        *r = participant_reference(r, data.len() as u64)?;
        let rel = r.path.as_ref().ok_or_else(|| err("missingAssetPath"))?;
        folio_project::atomic::write_bytes(&rel.to_native(dir), &data)?;
        hashes.insert(key);
    }
    Ok(hashes)
}

fn asset_key(r: &format::Reference) -> io::Result<Digest> {
    if !matches!(
        r.kind,
        format::RefKind::Link | format::RefKind::Embedded | format::RefKind::Preview
    ) {
        return Err(err("unsupportedAssetReference"));
    }
    Digest::try_from(r.sha256.clone().ok_or_else(|| err("missingAssetHash"))?).map_err(err)
}

/// The record a working copy keeps for a host asset reference. The file is stored by
/// content at `assets/<sha256>`; no host path, hint or file facts leave the host, and only
/// names from the collaboration upload directory are shown.
pub(crate) fn participant_reference(r: &format::Reference, bytes: u64) -> io::Result<format::Reference> {
    let key = asset_key(r)?;
    let mut out = r.clone();
    out.original_name = r.path.as_ref().and_then(|path| path.as_str().strip_prefix("assets/collaboration/"))
        .filter(|name| !name.contains('/'))
        .and_then(|stored| {
            let name = r.original_name.as_deref().unwrap_or(stored);
            (!name.is_empty() && !name.contains(['/', '\\']) && !name.chars().any(char::is_control)).then(|| name.to_owned())
        });
    out.path = Some(RelPath::parse(&format!("assets/{}", key.as_str())).map_err(err)?);
    out.bytes = Some(bytes);
    out.hint = None;
    out.extra.clear();
    out.font = None;
    out.status = Some("found".into());
    Ok(out)
}

/// A record the host announced in a change. The receiver accepts only the shape the host
/// itself produces (`participant_reference`) before it downloads or registers anything.
pub(crate) fn announced_reference(r: &format::Reference) -> Option<Digest> {
    let key = asset_key(r).ok()?;
    let id_ok = r.id.strip_prefix('r').is_some_and(|n| !n.is_empty() && n.len() <= 16 && n.bytes().all(|b| b.is_ascii_hexdigit()));
    let path_ok = r.path.as_ref().is_some_and(|p| p.as_str() == format!("assets/{}", key.as_str()));
    let name_ok = r.original_name.as_deref().is_none_or(|n| !n.is_empty() && n.len() <= 1024 && !n.contains(['/', '\\']) && !n.chars().any(char::is_control));
    (id_ok && path_ok && name_ok && r.hint.is_none() && r.font.is_none() && r.extra.is_empty()
        && r.bytes.is_some_and(|b| b <= MAX_ASSET_BYTES))
        .then_some(key)
}

/// The first `Link/@LinkResourceURI` reference id in an object's XML.
pub fn first_reference(xml: &str) -> Option<String> {
    const KEY: &str = "LinkResourceURI=\"folio:ref/";
    let at = xml.find(KEY)? + KEY.len();
    let id: String = xml[at..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    (!id.is_empty()).then_some(id)
}

/// Every `folio:ref/<id>` named in a part.
pub(crate) fn reference_ids(xml: &str) -> BTreeSet<String> {
    xml.match_indices("folio:ref/")
        .filter_map(|(i, p)| {
            let rest = &xml[i + p.len()..];
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_owned())
        })
        .collect()
}

/// A reconnect compares fingerprints of filtered parts. Raw spreads and the
/// host designmap never enter this response, including after a scope reduction.
pub struct Projection {
    pub parts: BTreeMap<String, String>,
    pub elements: BTreeSet<String>,
    pub references: BTreeSet<String>,
    visible: BTreeSet<String>,
}
impl Projection {
    pub fn delta(&self, known: &BTreeMap<String, Digest>) -> Delta {
        Delta {
            parts: self.changed(known).into_iter().map(|(n,(s,_))|(n.to_owned(),s.to_owned())).collect(),
            removed: self.removed(known).into_iter().map(str::to_owned).collect(),
            visible: self.visible.clone(),
            decided: BTreeSet::new(),
            references: Vec::new(),
        }
    }
    /// The delta with the records of the assets its changed parts name. A participant
    /// fetches every file it does not hold before the parts are installed, so a new picture
    /// version never shows up as a missing link.
    pub fn delta_with_assets(
        &self,
        known: &BTreeMap<String, Digest>,
        host: &[format::Reference],
    ) -> Delta {
        let mut delta = self.delta(known);
        let named: BTreeSet<String> = delta.parts.values().flat_map(|xml| reference_ids(xml)).collect();
        delta.references = host
            .iter()
            .filter(|r| named.contains(&r.id))
            .filter_map(|r| participant_reference(r, r.bytes?).ok())
            .collect();
        delta
    }
    pub fn apply(&self, editor: &mut Editor, replica: &mut super::replica::Replica) -> io::Result<BTreeSet<String>> {
        self.delta(&replica.part_heads).apply(editor, replica)
    }
    pub fn removed<'a>(&self, known: &'a BTreeMap<String, Digest>) -> BTreeSet<&'a str> {
        known
            .keys()
            .filter(|name| !self.parts.contains_key(*name))
            .map(String::as_str)
            .collect()
    }
    pub fn changed<'a>(
        &'a self,
        known: &BTreeMap<String, Digest>,
    ) -> BTreeMap<&'a str, (&'a str, Digest)> {
        self.parts
            .iter()
            .filter_map(|(name, xml)| {
                let hash = Digest::of(xml.as_bytes());
                (known.get(name) != Some(&hash)).then_some((name.as_str(), (xml.as_str(), hash)))
            })
            .collect()
    }
}
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Delta {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) decided: BTreeSet<Digest>,
    parts: Parts,
    removed: BTreeSet<String>,
    visible: BTreeSet<String>,
    /// Asset records named by `parts` (id, `assets/<sha256>` path, hash, size, kind). Older
    /// hosts omit the field; the receiver then installs the parts as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references: Vec<format::Reference>,
}
impl Delta {
    /// The announced asset records that pass the receiver's shape check, with their hashes.
    pub fn assets(&self) -> io::Result<Vec<(Digest, format::Reference)>> {
        self.references
            .iter()
            .map(|r| announced_reference(r).map(|k| (k, r.clone())).ok_or_else(|| err("invalidAssetReference")))
            .collect()
    }
    /// Installing waits until every announced file is in the working copy with its size.
    /// The installer published each one only after checking its SHA-256.
    pub fn assets_ready(&self, root: &Path) -> io::Result<bool> {
        for (_, r) in self.assets()? {
            let rel = r.path.as_ref().ok_or_else(|| err("missingAssetPath"))?;
            let ok = fs::metadata(rel.to_native(root)).is_ok_and(|m| m.is_file() && Some(m.len()) == r.bytes);
            if !ok {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn replaces(&self, editor:&Editor, name:&str)->bool {
        self.removed.contains(name) || self.parts.get(name).is_some_and(|s|Some(s.as_str())!=editor.part(name))
    }

    /// Apply one complete host projection as an atomic R1 change. A locally
    /// modified part blocks the whole batch so a spread and its story registration
    /// cannot diverge. The caller can submit the overlapping edits and retry.
    pub fn apply(
        &self,
        editor: &mut Editor,
        replica: &mut super::replica::Replica,
    ) -> io::Result<BTreeSet<String>> {
        use folio_edit::{ExternalChange, object_index::ObjectIndex};
        let mut overlaps = BTreeSet::new();
        let mut touched = BTreeSet::new();
        let mut edits = Vec::new();
        let mut heads = replica.part_heads.clone();
        for name in self
            .parts
            .keys()
            .chain(self.removed.iter())
            .collect::<BTreeSet<_>>()
        {
            let next = self.parts.get(name);
            let hash = next.map(|xml| Digest::of(xml.as_bytes()));
            let previous = replica.part_heads.get(name);
            if hash.as_ref() == previous {
                continue;
            }
            let local = editor.part(name);
            let local_hash = local.map(|s| Digest::of(s.as_bytes()));
            if local_hash != hash && local_hash.as_ref() != previous {
                overlaps.insert(name.clone());
                continue;
            }
            touched.insert(name.clone());
            if local_hash != hash {
                edits.push(ExternalChange::Part {
                    part: name.clone(),
                    before: local.map(str::to_owned),
                    after: next.cloned(),
                });
            }
            if let Some(h) = hash {
                heads.insert(name.clone(), h);
            } else {
                heads.remove(name);
            }
        }
        if !overlaps.is_empty() || touched.is_empty() {
            return Ok(overlaps);
        }
        let index =
            |e: &Editor| ObjectIndex::new(e, folio_project::hash::sha256_bytes).map_err(err);
        let before = index(editor)?;
        let mut base = replica.base.clone();
        for r in before.entries().filter(|r| touched.contains(&r.part)) {
            base.remove(&r.id);
        }
        let authoritative = Editor::new(
            self.parts
                .iter()
                .filter(|(n, _)| touched.contains(*n))
                .map(|(n, x)| (n.clone(), x.clone()))
                .collect(),
        );
        for r in index(&authoritative)?
            .entries()
            .filter(|r| self.visible.contains(&r.id))
        {
            base.insert(
                r.id.clone(),
                Digest::try_from(r.sha256.clone()).map_err(err)?,
            );
        }
        if !edits.is_empty() {
            editor.apply_external("collaboration", edits).map_err(err)?;
        }
        replica.part_heads = heads;
        replica.base = base;
        Ok(overlaps)
    }

}
pub fn projection(
    editor: &Editor,
    space: &Space,
    person: &str,
    catalog: &Catalog,
) -> io::Result<Projection> {
    if !space.people.contains_key(person) {
        return Err(err("unknownParticipant"));
    }
    let pages = space.visible(person, &catalog.document);
    if pages.is_empty() {
        return Err(err("noVisiblePages"));
    }
    let mut scope = Scope {
        objects: catalog
            .objects
            .keys()
            .filter(|id| catalog.shown_to(id, &pages, space, person))
            .cloned()
            .collect(),
        pages,
        ..Default::default()
    };
    for (story, thread) in space.kept.get(&catalog.document).into_iter().flatten() {
        if space.kept_assignment(&catalog.document, person, story).is_none() {
            continue;
        }
        let Some(part) = super::thread::story_part(editor, story) else { continue };
        let clip = super::thread::project(space, &catalog.document, person, story, part).map_err(err)?.ok_or_else(|| err("invalidKeptRange"))?;
        scope.clips.insert(story.clone(), clip);
        for frame in thread.ranges.values().flat_map(|r| &r.frames) {
            if let Some((_, previous, next)) = space.kept_frame(&catalog.document, person, frame) {
                scope.frames.insert(frame.clone(), (previous.map(str::to_owned), next.map(str::to_owned)));
            }
        }
    }
    let mut parts = select(editor, &mut scope)?;
    let mut elements = BTreeSet::new();
    let mut references = BTreeSet::new();
    for xml in parts.values_mut() {
        *xml = portable(xml, &mut elements, &mut references)?;
    }
    Ok(Projection {
        parts,
        elements,
        references,
        visible: scope.objects,
    })
}

/// Builds a new project beside the destination and publishes it only after all
/// verified assets and the regular Folio document have been written.
pub fn create(
    source: &Path,
    destination: &Path,
    editor: &Editor,
    space: &Space,
    person: &str,
    catalog: &Catalog,
    blobs: &dyn BlobStore,
) -> io::Result<BTreeSet<Digest>> {
    let parent = destination
        .parent()
        .ok_or_else(|| err("missingProjectParent"))?;
    if destination.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let (mut m, _) = format::read_manifest(source).map_err(err)?;
    if m.id != catalog.document || !space.people.contains_key(person) {
        return Err(err("workingCopyIdentity"));
    }
    let Projection {
        parts,
        elements: ids,
        references: refs,
        visible,
    } = projection(editor, space, person, catalog)?;
    let tmp = parent.join(format!(".folio-work-{}", folio_project::util::uuid_v4()));
    fs::create_dir(&tmp)?;
    let result = (|| {
        let mut project = manifest::create(&tmp, "협업 프로젝트").map_err(err)?;
        project.file.extra.insert("collab".into(),serde_json::json!({"role":"participant","space":space.id,"person":person,"document":m.id}));
        manifest::save(&project).map_err(err)?;
        m.project = project.id().into();
        m.source = None;
        m.pins.clear();
        m.saved_lines = None;
        m.import_report = None;
        m.extra.clear();
        let fonts = fonts::copy(source, &tmp, &m.references)?;
        let mut hashes = assets(&mut m, &ids, refs, blobs, &tmp)?;
        hashes.extend(fonts.iter().filter_map(|r| Digest::try_from(r.sha256.clone()?).ok()));
        m.references.extend(fonts);
        let added: Vec<_> = parts
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        format::write_folio_with_parts(
            &tmp.join("document.folio"),
            source,
            &mut |n, _| {
                Ok(match parts.get(n) {
                    Some(t) => PartAction::Replace(t.clone()),
                    None => PartAction::Drop,
                })
            },
            &m,
            None,
            None,
            &added,
        )
        .map_err(err)?;
        let published = Editor::new(parts);
        let index = folio_edit::object_index::ObjectIndex::new(
            &published,
            folio_project::hash::sha256_bytes,
        )
        .map_err(err)?;
        let mut records = crate::store::participant::ParticipantStore::open(&tmp)?;
        let mut participant = crate::store::participant::Participant::default();
        participant.replica.part_heads = published
            .parts()
            .iter()
            .map(|(n, xml)| (n.clone(), Digest::of(xml.as_bytes())))
            .collect();
        for row in index.entries().filter(|row| visible.contains(&row.id)) {
            let bytes = &published
                .part(&row.part)
                .ok_or_else(|| err("missingWorkingPart"))?[row.bytes.clone()];
            let key = records.put(bytes.as_bytes())?;
            participant.replica.base.insert(row.id.clone(), key);
        }
        records.save(&participant)?;
        fs::rename(&tmp, destination)?;
        Ok(hashes)
    })();
    if result.is_err() {
        fs::remove_dir_all(&tmp)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// collab-c16: the host compares a change with the working copy's form of its object and
    /// puts back what that form leaves out (labels and the like) where they were.
    #[test]
    fn left_out_elements_go_back_where_they_were() {
        let raw = concat!(
            r#"<Story Self="u1"><ParagraphStyleRange><CharacterStyleRange><Content>Before </Content>"#,
            r#"<Rectangle Self="u2"><Properties><PathGeometry/><Label><KeyValuePair Key="folio.ref" Value="x"/></Label></Properties>"#,
            r#"<Image Self="u3"><MetadataPacketPreference><Properties><Contents>m</Contents></Properties></MetadataPacketPreference><Link Self="u4" LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#,
            r#"<Content> after</Content></CharacterStyleRange></ParagraphStyleRange><Label/></Story>"#,
        );
        let held = shown_object(raw).unwrap();
        assert!(!held.contains("Label") && !held.contains("Metadata"), "{held}");
        let edited = held.replace("Before ", "Before, edited, ").replace("<Content> after</Content>", "<Content> after</Content><Br/><Content>more</Content>");
        let expected = raw.replace("Before ", "Before, edited, ").replace("<Content> after</Content>", "<Content> after</Content><Br/><Content>more</Content>");
        assert_eq!(restore_stripped(raw, &edited), expected);
        assert_eq!(restore_stripped(raw, &held), raw);
        // An empty owner opens up for what goes back into it.
        let frame = r#"<Rectangle Self="u2"><Properties><Label><KeyValuePair Key="k" Value="v"/></Label></Properties></Rectangle>"#;
        let held = shown_object(frame).unwrap();
        assert_eq!(held, r#"<Rectangle Self="u2"><Properties></Properties></Rectangle>"#);
        assert_eq!(restore_stripped(frame, &held.replace("<Properties></Properties>", "<Properties/>")), frame);
        // An owner the participant emptied takes back all its left-out children in order.
        let two = r#"<Rectangle Self="u2"><Properties><Label><KeyValuePair Key="a" Value="1"/></Label><PathGeometry/><Label/></Properties></Rectangle>"#;
        assert_eq!(
            restore_stripped(two, r#"<Rectangle Self="u2"><Properties/></Rectangle>"#),
            r#"<Rectangle Self="u2"><Properties><Label><KeyValuePair Key="a" Value="1"/></Label><Label/></Properties></Rectangle>"#
        );
        // A label after a sibling that is itself an emptied owner of another label.
        let next = r#"<Story Self="s"><Rectangle Self="a"/><Label/><Properties><Label/></Properties></Story>"#;
        let mine = r#"<Story Self="s"><Rectangle Self="a"/><Properties/></Story>"#;
        assert_eq!(restore_stripped(next, mine), next);
        // The owner was removed: its labels go with it.
        assert_eq!(restore_stripped(frame, r#"<Rectangle Self="u2"/>"#), r#"<Rectangle Self="u2"/>"#);
    }

    #[test]
    fn an_older_delta_without_asset_records_still_reads() {
        let old = r#"{"parts":{"Spreads/Spread_u1.xml":"<Spread/>"},"removed":[],"visible":["u1"]}"#;
        let delta: Delta = serde_json::from_str(old).unwrap();
        assert!(delta.assets().unwrap().is_empty());
        assert!(serde_json::to_value(&delta).unwrap().get("references").is_none());
    }

    #[test]
    fn announced_records_take_only_the_shape_the_host_writes() {
        let hash = Digest::of(b"new");
        let record = |v: serde_json::Value| -> format::Reference { serde_json::from_value(v).unwrap() };
        let path = format!("assets/{}", hash.as_str());
        let good = serde_json::json!({"id":"r10000000002","kind":"link","path":path,"sha256":hash.as_str(),"bytes":3,"status":"found","originalName":"Cover.png"});
        assert_eq!(announced_reference(&record(good.clone())), Some(hash.clone()));
        for (key, value) in [
            ("path", serde_json::json!("assets/Cover.png")),
            ("path", serde_json::json!("../x")),
            ("hint", serde_json::json!("file:///C:/x.png")),
            ("id", serde_json::json!("x1")),
            ("bytes", serde_json::json!(MAX_ASSET_BYTES + 1)),
            ("originalName", serde_json::json!("a/b.png")),
            ("kind", serde_json::json!("font")),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            if let Ok(r) = serde_json::from_value::<format::Reference>(bad) {
                assert_eq!(announced_reference(&r), None, "{key}");
            }
        }
        let delta: Delta = serde_json::from_value(serde_json::json!({"parts":{},"removed":[],"visible":[],
            "references":[good]})).unwrap();
        assert_eq!(delta.assets().unwrap().len(), 1);
        let root = std::env::temp_dir().join(folio_project::util::uuid_v4());
        assert!(!delta.assets_ready(&root).unwrap());
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join(&path), b"new").unwrap();
        assert!(delta.assets_ready(&root).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_link_names_the_replaced_reference() {
        let xml = r#"<Rectangle Self="u1"><Image><Link LinkResourceURI="folio:ref/r1a" /></Image><Label Value="folio:ref/r2"/></Rectangle>"#;
        assert_eq!(first_reference(xml).as_deref(), Some("r1a"));
        assert_eq!(reference_ids(xml), BTreeSet::from(["r1a".to_owned(), "r2".to_owned()]));
        assert_eq!(first_reference("<Rectangle/>"), None);
    }
}
