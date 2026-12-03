use folio_edit::{Command, ContentKind, Editor, xml::Index};
use std::path::Path;

#[path = "support/idml_fixture.rs"]
mod idml_fixture;

#[test]
fn content_type_round_trip_preserves_unrecognized_xml() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml");
    let mut parts = idml_fixture::read_zip(&fixture);
    // The plain rectangle labelled r-plain in the fixture.
    let spread = "Spreads/Spread_uf3.xml";
    let id = "ufe";
    let xml = parts.get_mut(spread).unwrap();
    let index = Index::scan(xml).unwrap();
    let frame = index.by_self(xml, id).unwrap();
    let wrap = index.named(xml, frame, "TextWrapPreference")[0];
    let attribute = r#" CustomLabel="A&#38;B""#;
    let child = r#"<CustomOption Value="X&amp;Y"><Data>  keep  </Data></CustomOption>"#;
    xml.insert_str(index.nodes[wrap].start, &format!("{child}\n\t\t"));
    xml.insert_str(index.nodes[frame].open_end - 1, attribute);

    let mut editor = Editor::new(parts.clone());
    for (kind, expected_tag) in [
        (ContentKind::Text, "TextFrame"),
        (ContentKind::Unassigned, "Rectangle"),
    ] {
        let command = Command::SetContentType {
            ids: vec![id.into()],
            kind,
        };
        editor.apply("change content type", &[command]).unwrap();
        let xml = editor.part(spread).unwrap();
        let index = Index::scan(xml).unwrap();
        let frame = index.by_self(xml, id).unwrap();
        assert_eq!(index.local(xml, frame), expected_tag);
        let node = &index.nodes[frame];
        assert!(xml[node.start..node.open_end].contains(attribute));
        let custom = index.named(xml, frame, "CustomOption");
        assert_eq!(custom.len(), 1);
        let node = &index.nodes[custom[0]];
        assert_eq!(&xml[node.start..node.end], child);
        let wrap = index.named(xml, frame, "TextWrapPreference")[0];
        assert!(node.end <= index.nodes[wrap].start);
    }
    editor.undo().unwrap();
    editor.undo().unwrap();
    assert_eq!(editor.parts(), &parts);
}
