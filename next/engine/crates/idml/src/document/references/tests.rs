use super::check_references;
use crate::warn::Warnings;
use folio_model::Paint;
use std::path::Path;

#[test]
fn forward_links_and_missing_references_keep_document_order() {
    let parts = [
        ("designmap.xml", r#"<Document>
            <MasterSpread src="MasterSpreads/m.xml"/><Spread src="Spreads/s.xml"/>
            <Story src="Stories/t.xml"/><Layer Self="layer" Name="Layer"/>
        </Document>"#),
        ("MasterSpreads/m.xml", r#"<MasterSpread Self="m">
            <Page Name="A" AppliedMaster="missing" GeometricBounds="0 0 20 20"/>
            <TextFrame Self="first" ParentStory="t" NextTextFrame="anchored" ItemLayer="gone"/>
        </MasterSpread>"#),
        ("Spreads/s.xml", r#"<Spread Self="s">
            <Page Name="1" AppliedMaster="missing" GeometricBounds="0 0 20 20"/>
            <Group Self="group" ItemLayer="layer"><TextFrame Self="nested" ItemLayer="gone"
                ParentStory="absent" PreviousTextFrame="lost" NextTextFrame="lost"/></Group>
        </Spread>"#),
        ("Stories/t.xml", r#"<Story Self="t"><ParagraphStyleRange><CharacterStyleRange FillColor="Swatch/None">
            <Content>x</Content><TextFrame Self="anchored" ParentStory="t" ItemLayer="gone"/>
        </CharacterStyleRange></ParagraphStyleRange></Story>"#),
    ].map(|(name, xml)| (name.to_owned(), xml.to_owned())).into();
    let mut doc = crate::read_parts(&parts, Path::new("references.idml"), &Default::default()).unwrap();
    // Exercise the assembled model, including dangling paint IDs after resource lookup.
    let first = &mut doc.master_spreads[0].items[0];
    first.fill = Paint::Swatch { id: "fill".into(), tint: 100.0 };
    first.stroke.paint = Paint::Gradient { id: "stroke".into(), fallback_rgb: [0; 3] };
    doc.stories.get_mut("t").unwrap().paragraphs[0].runs[0].attrs.fill =
        Paint::Swatch { id: "text".into(), tint: 100.0 };

    let mut warnings = Warnings::default();
    check_references(&doc, &mut warnings);
    assert_eq!(warnings.into_strings(), [
        "paint references missing swatch fill",
        "paint references missing gradient stroke",
        "text frame nested references missing story absent",
        "text frame nested threads to missing frame lost (×2)",
        "page 1 uses missing master missing",
        "page A uses missing master missing",
        "item on a missing layer (×3)",
        "paint references missing swatch text",
    ]);
}
