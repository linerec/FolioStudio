use folio_collab::model::catalog::Catalog;
use folio_edit::{Editor, object_index::ObjectIndex, xml::Index};
use folio_preflight::{ItemPages, PageUse};
use std::{collections::BTreeSet, io, path::Path};

pub(super) fn catalog(id: &str, editor: &Editor) -> io::Result<Catalog> {
    let doc = folio_idml::read_parts(
        editor.parts(),
        Path::new("archive.idml"),
        &Default::default(),
    )
    .map_err(io::Error::other)?;
    let layout = Default::default();
    let placement = ItemPages::new(&doc, &layout);
    let index = ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut catalog =
        Catalog::from_document(id, &doc, &placement, &index, editor).map_err(io::Error::other)?;
    let page_ids = doc
        .spreads
        .iter()
        .flat_map(|s| &s.pages)
        .map(|p| (p.index, &p.id))
        .collect::<std::collections::BTreeMap<_, _>>();
    // The edit index addresses a whole group as one object. Its children can
    // straddle a boundary, so charge their pages to the whole group and thread.
    let mut hidden: BTreeSet<_> = catalog
        .objects
        .iter()
        .filter(|(_, p)| p.is_empty())
        .map(|(id, _)| id.clone())
        .collect();
    for row in index.entries() {
        let xml = &editor.parts()[&row.part][row.bytes.clone()];
        let ix = Index::scan(xml).map_err(io::Error::other)?;
        for n in 1..ix.nodes.len() {
            if !matches!(
                ix.local(xml, n),
                "TextFrame"
                    | "TextPath"
                    | "Rectangle"
                    | "Oval"
                    | "Polygon"
                    | "GraphicLine"
                    | "Group"
                    | "EndnoteTextFrame"
                    | "Button"
                    | "CheckBox"
                    | "ComboBox"
                    | "ListBox"
                    | "RadioButton"
                    | "TextBox"
                    | "SignatureField"
                    | "HtmlItem"
                    | "Movie"
                    | "Sound"
                    | "MultiStateObject"
                    | "SplineItem"
                    | "FormField"
            ) {
                continue;
            }
            let page = ix
                .attr(xml, n, "Self")
                .and_then(|child| placement.document_page(child, PageUse::ParentPage))
                .and_then(|i| page_ids.get(&i));
            match page {
                Some(p) => {
                    catalog
                        .objects
                        .get_mut(&row.id)
                        .unwrap()
                        .insert((*p).clone());
                }
                None => {
                    hidden.insert(row.id.clone());
                }
            }
        }
    }
    loop {
        let mut changed = false;
        for row in index.entries() {
            let pages = catalog.objects[&row.id].clone();
            for story in row.linked_stories() {
                if hidden.contains(&row.id) || pages.is_empty() {
                    changed |= hidden.insert(story.clone());
                }
                if let Some(s) = catalog.objects.get_mut(story) {
                    let old = s.len();
                    s.extend(pages.iter().cloned());
                    changed |= s.len() != old;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for id in hidden {
        if let Some(p) = catalog.objects.get_mut(&id) {
            p.clear();
        }
    }
    Ok(catalog)
}
