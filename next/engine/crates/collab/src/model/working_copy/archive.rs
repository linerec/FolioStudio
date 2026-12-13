//! Historical spreads contain only granted pages. No placeholder page or master
//! spread is exported, and a thread crossing the boundary is omitted in full.
use super::*;
use folio_edit::object_index::ObjectIndex;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Packet {
    pub row: serde_json::Value,
    pub parts: BTreeMap<String, String>,
    pub assets: BTreeMap<String, ciborium::Value>,
}

pub fn parts(
    editor: &Editor,
    catalog: &Catalog,
    pages: &BTreeSet<String>,
) -> io::Result<Projection> {
    let index = ObjectIndex::new(editor, folio_project::hash::sha256_bytes).map_err(err)?;
    let mut scope = Scope {
        pages: pages.intersection(&catalog.pages).cloned().collect(),
        ..Default::default()
    };
    if scope.pages.is_empty() {
        return Err(err("할당된 페이지가 이 버전에 없습니다."));
    }
    let links: BTreeMap<_, _> = index
        .entries()
        .filter(|r| catalog.visible(&r.id, pages))
        .map(|r| (r.id.clone(), r.linked_stories()))
        .collect();
    scope.objects = links.keys().cloned().collect();
    // A hidden frame can link another thread through an anchored text frame.
    loop {
        let old = scope.objects.len();
        let visible = scope.objects.clone();
        scope.objects.retain(|id| links[id].is_subset(&visible));
        if old == scope.objects.len() {
            break;
        }
    }
    let mut selected = Parts::new();
    for (name, xml) in editor.parts() {
        if name.starts_with("Spreads/") && name.ends_with(".xml") {
            let ix = Index::scan(xml).map_err(err)?;
            let root = ix.roots().next().ok_or_else(|| err("missingSpread"))?;
            let n = *ix
                .children(root)
                .first()
                .ok_or_else(|| err("missingSpread"))?;
            let mut body = String::new();
            let mut has_page = false;
            for &child in ix.children(n) {
                let id = ix.attr(xml, child, "Self").unwrap_or("");
                if ix.local(xml, child) == "Page" && scope.pages.contains(id) {
                    has_page = true;
                    body += &open_attributes(
                        xml,
                        &ix,
                        child,
                        &[
                            "Self",
                            "Name",
                            "GeometricBounds",
                            "ItemTransform",
                            "PageColor",
                        ],
                    );
                    body += " AppliedMaster=\"n\"/>";
                } else if scope.objects.contains(id) {
                    body += &xml[ix.nodes[child].start..ix.nodes[child].end];
                }
            }
            if has_page {
                let spread =
                    open_attributes(xml, &ix, n, &["Self", "ItemTransform", "BindingLocation"]);
                selected.insert(
                    name.clone(),
                    shell(xml, &ix, root, &format!("{spread}>{body}</Spread>")),
                );
            }
        } else if name.starts_with("Stories/") && name.ends_with(".xml") {
            let ix = Index::scan(xml).map_err(err)?;
            let root = ix.roots().next().ok_or_else(|| err("missingStory"))?;
            if let [n] = ix.children(root) {
                if let Some(id) = ix
                    .value(xml, *n, "Self")
                    .filter(|id| scope.objects.contains(id))
                {
                    scope.stories.insert(id);
                    selected.insert(
                        name.clone(),
                        shell(xml, &ix, root, &xml[ix.nodes[*n].start..ix.nodes[*n].end]),
                    );
                }
            }
        } else if matches!(
            name.as_str(),
            "Resources/Fonts.xml"
                | "Resources/Graphic.xml"
                | "Resources/Styles.xml"
                | "Resources/Preferences.xml"
        ) {
            let ix = Index::scan(xml).map_err(err)?;
            if !(0..ix.nodes.len()).any(|n| {
                matches!(
                    ix.local(xml, n),
                    "Story"
                        | "Content"
                        | "Page"
                        | "TextFrame"
                        | "Link"
                        | "Image"
                        | "Rectangle"
                        | "Group"
                )
            }) {
                selected.insert(name.clone(), xml.clone());
            }
        }
    }
    let map = design(
        editor
            .part("designmap.xml")
            .ok_or_else(|| err("missingDesignmap"))?,
        &selected,
        &scope,
    )?;
    let ix = Index::scan(&map).map_err(err)?;
    let mut clean = map.clone();
    for (i, n) in ix.nodes.iter().enumerate().rev() {
        if ix.local(&map, i) == "Section" {
            let section = if ix
                .attr(&map, i, "PageStart")
                .is_some_and(|p| pages.contains(p))
            {
                open_attributes(
                    &map,
                    &ix,
                    i,
                    &["Self", "PageStart", "PageNumberStart", "PageNumberStyle"],
                ) + "/>"
            } else {
                String::new()
            };
            clean.replace_range(n.start..n.end, &section);
        }
    }
    selected.insert("designmap.xml".into(), clean);
    selected.insert("META-INF/container.xml".into(), CONTAINER.into());
    let mut elements = BTreeSet::new();
    let mut references = BTreeSet::new();
    for xml in selected.values_mut() {
        *xml = portable(xml, &mut elements, &mut references)?;
    }
    Ok(Projection {
        parts: selected,
        elements,
        references,
        visible: scope.objects,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_omits_other_pages_objects_and_the_whole_crossing_thread() {
        let editor=Editor::new([
            ("designmap.xml",r#"<Document><idPkg:Spread src="Spreads/s.xml"/><idPkg:Story src="Stories/t.xml"/><Section PageStart="outside-page"/></Document>"#),
            ("Spreads/s.xml",r#"<idPkg:Spread><Spread Self="s"><Page Self="p"/><Page Self="outside-page"/><Rectangle Self="allowed"/><Rectangle Self="outside-object"/><TextFrame Self="f" ParentStory="outside-thread"/></Spread></idPkg:Spread>"#),
            ("Stories/t.xml",r#"<idPkg:Story><Story Self="outside-thread"><Content>outside text</Content></Story></idPkg:Story>"#),
        ].into_iter().map(|(p,s)|(p.into(),s.into())).collect());
        let pages = BTreeSet::from(["p".to_string()]);
        let all = BTreeSet::from(["p".to_string(), "outside-page".to_string()]);
        let cat = Catalog {
            pages: all.clone(),
            objects: BTreeMap::from([
                ("allowed".into(), pages.clone()),
                (
                    "outside-object".into(),
                    BTreeSet::from(["outside-page".into()]),
                ),
                ("f".into(), pages.clone()),
                ("outside-thread".into(), all),
            ]),
            ..Default::default()
        };
        let result = parts(&editor, &cat, &pages).unwrap();
        assert_eq!(result.parts, parts(&editor, &cat, &pages).unwrap().parts);
        assert!(result.parts["Spreads/s.xml"].contains("allowed"));
        assert!(!result.parts["Spreads/s.xml"].contains("TextFrame"));
        assert!(!result.parts.contains_key("Stories/t.xml"));
        assert!(result.parts.values().all(|s| !s.contains("outside")));
    }
}
