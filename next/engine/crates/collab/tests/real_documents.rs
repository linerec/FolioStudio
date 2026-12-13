//! collab-c16: how many object changes of a real document the host refuses.
//!
//! Every object of the participant projection (the bytes a working copy holds) is sent back
//! (a) unchanged, (b) with one ordinary edit: one character of a story, or a page item
//! moved by 1 pt, and (c) with formatting: tracking on a story's first range, a new fill and
//! stroke weight on a page item. Each goes through the host's own checks (`receive::inspect`) with text and
//! with layout permission. Only counts leave this test: no names, text or pictures.
//!
//! `cargo test -p folio-collab --test real_documents -- --ignored --nocapture` with
//! `COLLAB_MEASURE_DOCS` (`.folio` paths separated by `;`) and optionally
//! `COLLAB_MEASURE_OUT` (a JSON file for the counts).
use folio_collab::{
    model::{
        catalog::Catalog,
        permission::Resources,
        receive::{Reason, inspect},
        space::{Assignment, Permission, Person, Phase, Space},
        working_copy,
    },
    store::blobs::{BlobStore, MemoryBlobs},
};
use folio_edit::{Editor, object_index::{ObjectIndex, ObjectKind}, xml::Index};
use folio_project::format;
use std::collections::BTreeMap;
use std::path::Path;

fn parts(path: &Path) -> BTreeMap<String, String> {
    let (_, names) = format::read_manifest(path).expect("manifest");
    names
        .iter()
        .filter(|n| n.ends_with(".xml") && !n.starts_with("folio/"))
        .map(|n| {
            let bytes = format::read_part(path, n).unwrap().unwrap();
            (n.clone(), String::from_utf8(bytes).expect("utf-8 part"))
        })
        .collect()
}

fn ids(xml: &str, tags: &[&str]) -> Vec<String> {
    let Ok(ix) = Index::scan(xml) else { return vec![] };
    (0..ix.nodes.len())
        .filter(|&i| tags.contains(&ix.local(xml, i)))
        .filter_map(|i| ix.value(xml, i, "Self"))
        .collect()
}

/// Host-side resources as the server builds them (styles, layers, verified assets).
fn resources(editor: &Editor, references: &std::collections::BTreeSet<String>, blobs: &mut MemoryBlobs) -> Resources {
    let styles = editor.part("Resources/Styles.xml").map_or(vec![], |s| ids(s, &["ParagraphStyle", "CharacterStyle"]));
    let layers = editor.part("designmap.xml").map_or(vec![], |s| ids(s, &["Layer"]));
    let assets = references
        .iter()
        .map(|r| (r.clone(), blobs.put(format!("asset {r}").as_bytes()).unwrap()))
        .collect();
    Resources { styles: styles.into_iter().collect(), layers: layers.into_iter().collect(), assets, ..Default::default() }
        .with_document(editor.parts())
}

fn space_for(document: &str, objects: impl Iterator<Item = String>) -> (Space, Catalog) {
    let mut s = Space::default();
    s.id = "measure".into();
    s.host = "host".into();
    s.people.insert("p".into(), Person::default());
    let c = Catalog {
        areas: Default::default(),
        threads: Vec::new(),
        boundaries: Vec::new(),
        flows: Default::default(),
        document: document.into(),
        pages: ["p1".into()].into(),
        objects: objects.map(|id| (id, ["p1".into()].into())).collect(),
    };
    s.assign(
        "a",
        Assignment {
            person: "p".into(),
            document: document.into(),
            pages: ["p1".into()].into(),
            reference_pages: Default::default(),
            permission: Permission::Text,
            deadline: None,
            phase: Phase::Ready,
            edited_since_submission: false,
        },
        &c,
    )
    .unwrap();
    (s, c)
}

/// One ordinary edit: a story gets one more character, a page item moves by 1 pt.
fn edited(kind: ObjectKind, xml: &str) -> Option<String> {
    match kind {
        ObjectKind::Story => xml.contains("<Content>").then(|| xml.replacen("<Content>", "<Content>x", 1)),
        ObjectKind::PageItem => {
            let ix = Index::scan(xml).ok()?;
            let root = ix.roots().next()?;
            let a = ix.attrs(xml, root).into_iter().find(|a| &xml[a.name.0..a.name.1] == "ItemTransform")?;
            let mut v: Vec<f64> = xml[a.value.0..a.value.1].split_ascii_whitespace().map(|n| n.parse().ok()).collect::<Option<_>>()?;
            if v.len() != 6 {
                return None;
            }
            v[4] += 1.0;
            let moved = v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
            Some(format!("{}{}{}", &xml[..a.value.0], moved, &xml[a.value.1..]))
        }
    }
}

/// Sets one attribute on the first element named `tag` (or the root).
fn set_attribute(xml: &str, tag: Option<&str>, name: &str, value: &str) -> Option<String> {
    let ix = Index::scan(xml).ok()?;
    let i = match tag {
        Some(t) => (0..ix.nodes.len()).find(|&i| ix.local(xml, i) == t)?,
        None => ix.roots().next()?,
    };
    Some(match ix.attrs(xml, i).into_iter().find(|a| &xml[a.name.0..a.name.1] == name) {
        Some(a) => format!("{}{}{}", &xml[..a.value.0], value, &xml[a.value.1..]),
        None => {
            let at = ix.nodes[i].name.end;
            format!("{} {name}=\"{value}\"{}", &xml[..at], &xml[at..])
        }
    })
}

/// A second ordinary edit: a story's first range gets direct formatting (tracking), a page
/// item a new fill from the document's swatches and a heavier stroke.
fn formatted(kind: ObjectKind, xml: &str, swatch: &str) -> Option<String> {
    match kind {
        ObjectKind::Story => set_attribute(xml, Some("CharacterStyleRange"), "Tracking", "10"),
        ObjectKind::PageItem => {
            let filled = set_attribute(xml, None, "FillColor", swatch)?;
            set_attribute(&filled, None, "StrokeWeight", "2")
        }
    }
}

fn reason(r: &Reason) -> String {
    match r {
        Reason::Xml(e) => format!("xml:{}", serde_json::to_value(e).unwrap().as_str().unwrap()),
        other => format!("{other:?}").to_lowercase(),
    }
}

pub fn measure(path: &Path) -> serde_json::Value {
    let (m, _) = format::read_manifest(path).expect("manifest");
    let host = Editor::new(parts(path));
    let index = ObjectIndex::new(&host, folio_project::hash::sha256_bytes).expect("object index");
    let (stories, items) = index.entries().fold((0, 0), |(s, i), r| match r.kind {
        ObjectKind::Story => (s + 1, i),
        ObjectKind::PageItem => (s, i + 1),
    });
    let (space, catalog) = space_for(&m.id, index.entries().map(|r| r.id.clone()));
    let projection = match working_copy::projection(&host, &space, "p", &catalog) {
        Ok(p) => p,
        Err(e) => {
            return serde_json::json!({"stories": stories, "items": items, "projection": e.to_string()});
        }
    };
    let copy = Editor::new(projection.parts.clone());
    let mut blobs = MemoryBlobs::default();
    let resources = resources(&host, &projection.references, &mut blobs);
    let copied = ObjectIndex::new(&copy, folio_project::hash::sha256_bytes).expect("copy index");
    let swatch = resources.swatches.iter().find(|s| s.starts_with("Color/")).cloned().unwrap_or_default();
    let mut counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for row in copied.entries() {
        let base = &copy.part(&row.part).unwrap()[row.bytes.clone()];
        let kind = match row.kind {
            ObjectKind::Story => "story",
            ObjectKind::PageItem => "item",
        };
        let mut cases = vec![("same", base.to_owned())];
        if let Some(x) = edited(row.kind, base) {
            cases.push(("edit", x));
        }
        if let Some(x) = formatted(row.kind, base, &swatch) {
            cases.push(("format", x));
        }
        for (label, proposed) in &cases {
            for (p, name) in [(Permission::Text, "text"), (Permission::Layout, "layout")] {
                // A participant edits stories with text permission and moves items with layout.
                if *label != "same" && (row.kind == ObjectKind::Story) != (p == Permission::Text) {
                    continue;
                }
                let key = format!("{kind}/{label}/{name}");
                let outcome = match inspect(base, proposed, &row.id, p, &resources, &blobs) {
                    Ok(()) => "accepted".to_owned(),
                    Err(r) => reason(&r),
                };
                *counts.entry(key).or_default().entry(outcome).or_default() += 1;
            }
        }
    }
    // A participant's proposed object bytes (a file), checked against this projection's base.
    if let Ok(file) = std::env::var("COLLAB_MEASURE_PROPOSED") {
        let proposed = std::fs::read_to_string(&file).expect("proposed");
        let ix = Index::scan(&proposed).expect("scan");
        let id = (0..ix.nodes.len()).find_map(|i| ix.attr(&proposed, i, "Self")).unwrap_or_default().to_owned();
        let row = copied.entries().find(|r| r.id == id || proposed.contains(&format!("<Story Self=\"{}\"", r.id))).expect("object");
        let base = &copy.part(&row.part).unwrap()[row.bytes.clone()];
        for p in [Permission::Text, Permission::Layout] {
            println!("proposed {} {p:?}: {:?}", row.id, inspect(base, &proposed, &row.id, p, &resources, &blobs));
        }
    }
    let refused: usize = counts
        .values()
        .flat_map(|m| m.iter().filter(|(k, _)| *k != "accepted").map(|(_, n)| n))
        .sum();
    serde_json::json!({
        "stories": stories,
        "items": items,
        "projected": copied.entries().count(),
        "refused": refused,
        "counts": counts,
    })
}

#[test]
#[ignore = "collab-c16 measurement of real documents (COLLAB_MEASURE_DOCS)"]
fn real_documents_refusals() {
    let docs = std::env::var("COLLAB_MEASURE_DOCS").expect("COLLAB_MEASURE_DOCS");
    let mut out = serde_json::Map::new();
    for (n, path) in docs.split(';').filter(|p| !p.is_empty()).enumerate() {
        let label = std::env::var(format!("COLLAB_MEASURE_LABEL_{n}")).unwrap_or_else(|_| format!("doc{n}"));
        let result = measure(Path::new(path));
        println!("{label}: {}", serde_json::to_string(&result).unwrap());
        out.insert(label, result);
    }
    if let Ok(file) = std::env::var("COLLAB_MEASURE_OUT") {
        std::fs::write(file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
}
