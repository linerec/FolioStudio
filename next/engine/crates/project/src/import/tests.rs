use super::*;
use folio_model::{Graphic, ItemKind, LinkInfo, PageItem, Spread};
use std::io::Write;

#[path = "tests/font_plans.rs"]
mod font_plans;

fn project_with_source(xml: &str) -> (PathBuf, crate::manifest::Project, PathBuf) {
    let base = std::env::var_os("FOLIO_USER_DATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(crate::util::uuid_v4());
    let project = crate::manifest::create(&dir.join("project"), "Planning").unwrap();
    let source = dir.join("source.idml");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&source).unwrap());
    zip.start_file("designmap.xml", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap();
    (dir, project, source)
}

fn frame(id: &str, link: Option<LinkInfo>) -> PageItem {
    let graphic = Graphic { id: id.into(), link, ..Default::default() };
    PageItem { kind: ItemKind::Rectangle { content: Some(graphic) }, ..Default::default() }
}

#[test]
fn nested_inline_graphics_keep_the_first_link_and_reference_order() {
    use folio_model::{Note, Paragraph, Story, Table, TableCell, TextRun};

    let linked = |id: &str, link: &str| frame(id, Some(LinkInfo {
        id: link.into(), uri: format!("file:{link}"), stored_state: "Embedded".into(), ..Default::default()
    }));
    let run = |id, link| TextRun { inline: vec![linked(id, link)], ..Default::default() };
    let paragraph = |runs| Paragraph { runs, ..Default::default() };
    let cell = TableCell { paragraphs: vec![paragraph(vec![run("cell", "second")])], ..Default::default() };
    let parent = TextRun {
        tables: vec![Table { cells: vec![cell], ..Default::default() }],
        note: Some(Box::new(Note {
            paragraphs: vec![paragraph(vec![run("parent", "duplicate"), run("note", "third")])],
            ..Default::default()
        })),
        ..run("parent", "first")
    };
    let story = Story { paragraphs: vec![paragraph(vec![parent, run("sibling", "fourth")])], ..Default::default() };
    let doc = Document { stories: [("story".into(), story)].into(), ..Default::default() };
    let (dir, project, source) = project_with_source("<Document/>");
    let prepared = Prepared {
        source: &source, kind: "idml", source_sha256: "test", source_bytes: 0,
        idml: &source, reader_dir: None, reader_result: None, doc: &doc, fonts: &FontStore::empty(),
        links: &LinkReport::default(), allow_named_locations: true, resolve_uri: &|_| unreachable!(),
    };
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    let graphics: Vec<_> = plan.graphics.iter().map(|g| (g.self_id.as_str(), g.link_self.as_deref())).collect();
    assert_eq!(graphics, [("parent", Some("first")), ("cell", Some("second")), ("note", Some("third")), ("sibling", Some("fourth"))]);
    let refs = references::assemble(&doc, &plan, &[]);
    let hints: Vec<_> = refs.references.iter().map(|r| r.hint.as_deref()).collect();
    assert_eq!(hints, [Some("file:first"), Some("file:second"), Some("file:third"), Some("file:fourth")]);
    for (graphic, reference) in refs.gtable.iter().zip(&refs.references) {
        assert_eq!(graphic.link.as_ref(), Some(&reference.id));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn plan_reuses_graphic_file_and_hint_indices_in_other_parts() {
    let (dir, project, source) = project_with_source(r#"<Document>
        <Link Self="placed" LinkResourceURI="file:placed.jpg"/>
        <Entry Ref="file:alias.jpg"/><Entry Ref="file:lost.jpg"/>
        <Entry Ref="file:other.IDML"/><Entry Ref="file:alias.jpg"/>
    </Document>"#);
    let outside = dir.join("photo.jpg");
    std::fs::write(&outside, b"1234").unwrap();
    let assets = project.root.join("assets/test");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("photo.jpg"), b"old").unwrap();
    let found = LinkStatus::Found { path: outside, how: folio_links::How::Original };
    let placed = LinkInfo { id: "placed".into(), uri: "file:placed.jpg".into(), size: Some(1), ..Default::default() };
    let missing = LinkInfo { uri: "file:lost.jpg".into(), ..Default::default() };
    let items = vec![frame("picture", Some(placed.clone())), frame("lost", Some(missing))];
    let doc = Document { spreads: vec![Spread { items, ..Default::default() }], ..Default::default() };
    let entry = folio_links::LinkEntry {
        owner: "picture".into(), element: "Image".into(), recorded: placed, embedded: false,
        status: Some(found.clone()), modified: None, identity_matches: Vec::new(), info: None,
    };
    let links = LinkReport { links: vec![entry], ..Default::default() };
    let fonts = FontStore::empty();
    let prepared = Prepared {
        source: &source, kind: "idml", source_sha256: "test", source_bytes: 0,
        idml: &source, reader_dir: None, reader_result: None, doc: &doc, fonts: &fonts, links: &links,
        allow_named_locations: true,
        resolve_uri: &|u| match u {
            "file:alias.jpg" | "file:other.IDML" => found.clone(),
            "file:lost.jpg" => LinkStatus::Missing,
            _ => panic!("unexpected URI: {u}"),
        },
    };
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    assert_eq!(plan.items.len(), 3);
    assert_eq!(plan.graphics[0].link, Some(plan.uris["file:alias.jpg"]));
    assert_eq!(plan.graphics[1].link, Some(plan.uris["file:lost.jpg"]));
    assert_eq!(plan.items[0].dest.as_ref().unwrap().as_str(), "assets/test/photo (2).jpg");
    assert_eq!(plan.items[0].status, Some("modified"));
    assert_eq!(plan.items[2].hint.as_deref(), Some("file:other.IDML"));
    assert_eq!(plan.links.placements, 2);
    assert_eq!(plan.links.modified_names, ["placed.jpg"]);
    assert_eq!(plan.links.missing_names, ["lost.jpg"]);
    assert_eq!((plan.copy.count, plan.copy.bytes), (1, 4));
    assert_eq!(plan.other_files, [
        json!({"name":"alias.jpg","found":true}), json!({"name":"lost.jpg","found":false}),
        json!({"name":"other.IDML","found":false}),
    ]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_keeps_the_reserved_name_when_the_manifest_reuses_an_existing_file() {
    let (dir, project, source) = project_with_source(r#"<Document><Entry Ref="file:photo.jpg"/></Document>"#);
    let outside = dir.join("photo.jpg");
    std::fs::write(&outside, b"new photo").unwrap();
    let assets = project.root.join("assets/test");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("photo.jpg"), b"old photo").unwrap();
    std::fs::write(assets.join("existing.jpg"), b"new photo").unwrap();
    let prepared = Prepared {
        source: &source, kind: "idml", source_sha256: "test", source_bytes: 0,
        idml: &source, reader_dir: None, reader_result: None, doc: &Document::default(),
        fonts: &FontStore::empty(), links: &LinkReport::default(), allow_named_locations: true,
        resolve_uri: &|uri| {
            assert_eq!(uri, "file:photo.jpg");
            LinkStatus::Found { path: outside.clone(), how: folio_links::How::Original }
        },
    };
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    let preview = serde_json::to_value(&plan).unwrap();
    assert_eq!(preview["renamed"], json!([{"from": "photo.jpg", "to": "photo (2).jpg"}]));

    let out = run(&project, &prepared, &plan, json!({}), &false.into(), &|_| {}).unwrap();
    let bytes = crate::format::read_part(&out.path, crate::format::REPORT_PART).unwrap().unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["renamed"], preview["renamed"]);
    assert_eq!(saved["deduplicated"], 1);
    assert_eq!(out.files_written, 0);
    let (manifest, _) = crate::format::read_manifest(&out.path).unwrap();
    assert_eq!(manifest.references.len(), 1);
    let reference = &manifest.references[0];
    assert_eq!(reference.path.as_ref().unwrap().as_str(), "assets/test/existing.jpg");
    assert_eq!(reference.original_name.as_deref(), Some("photo.jpg"));
    assert_eq!(std::fs::read(assets.join("photo.jpg")).unwrap(), b"old photo");
    assert!(!assets.join("photo (2).jpg").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shared_reader_file_has_distinct_preview_and_embedded_references() {
    let (dir, project, source) = project_with_source("<Document/>");
    std::fs::write(dir.join("image.bin"), b"abc").unwrap();
    let sidecar = json!({"format":"folio-embedded","version":1,"items":[{"file":"image.bin","graphics":["embedded","pasted"]}]});
    std::fs::write(dir.join("embedded.json"), sidecar.to_string()).unwrap();
    let result = json!({"embedded":{"file":"embedded.json"},"previews":[{"rawFile":"image.bin","graphics":["embedded","pasted"]}]});
    let link = LinkInfo { uri: "file:original.png".into(), stored_state: "Embedded".into(), ..Default::default() };
    let items = vec![frame("embedded", Some(link)), frame("pasted", None)];
    let doc = Document { spreads: vec![Spread { items, ..Default::default() }], ..Default::default() };
    let prepared = Prepared {
        source: &source, kind: "indd", source_sha256: "test", source_bytes: 0,
        idml: &source, reader_dir: Some(&dir), reader_result: Some(&result),
        doc: &doc, fonts: &FontStore::empty(), links: &LinkReport::default(),
        allow_named_locations: true,
        resolve_uri: &|_| panic!("no other file URI"),
    };
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    assert_eq!(plan.items.len(), 2);
    for g in &plan.graphics {
        assert_eq!((g.link, g.preview, g.embedded), (None, Some(0), Some(1)));
    }
    assert_eq!(plan.links.embedded, 1);
    assert_eq!((plan.previews.count, plan.previews.bytes), (1, 3));
    assert_eq!(plan.embedded, json!({"files":1,"bytes":3,"graphics":2}));
    assert_eq!((plan.copy.count, plan.copy.bytes), (2, 6));
    assert!(plan.items[0].hash_named);
    assert_eq!(plan.items[1].dest.as_ref().unwrap().as_str(), "assets/test/embedded/original.png");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn plan_keeps_legacy_warnings_and_structured_messages_in_order() {
    let base = std::env::var_os("FOLIO_USER_DATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("import-messages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let project = crate::manifest::create(&dir, "Import messages").unwrap();
    let source = dir.join("unreadable.idml");
    std::fs::write(&source, b"not a zip").unwrap();
    let result = json!({"embedded":{"file":"embedded.json"}});
    let doc = Document::default();
    let fonts = FontStore::empty();
    let links = LinkReport::default();
    let prepared = Prepared {
        source: &source, kind: "indd", source_sha256: "test", source_bytes: 9,
        idml: &source, reader_dir: Some(&dir), reader_result: Some(&result),
        doc: &doc, fonts: &fonts, links: &links,
        allow_named_locations: true,
        resolve_uri: &|_| panic!("empty document has no links"),
    };
    for (embedded, expected) in [(None, "import.embedded.unreadable"), (Some("{}"), "import.embedded.unsupported")] {
        if let Some(value) = embedded { std::fs::write(dir.join("embedded.json"), value).unwrap(); }
        let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
        let wire = serde_json::to_value(&plan).unwrap();
        assert_eq!(plan.warnings.len(), 2);
        assert_eq!(wire["warningMessages"][0]["messageId"], expected);
        assert_eq!(wire["warningMessages"][1]["messageId"], "import.idml.parts");
        for (legacy, message) in plan.warnings.iter().zip(wire["warningMessages"].as_array().unwrap()) {
            assert_eq!(message["message"], *legacy);
            assert!(message["messageArgs"].is_object());
        }
        assert!(wire["warningMessages"][1]["messageArgs"]["error"].is_string());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
