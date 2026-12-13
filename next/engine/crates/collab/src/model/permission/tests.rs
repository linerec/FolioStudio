//! What each permission may change (design 7.6, collab-c16): one allowed and one refused case
//! per row of `permissions.tsv`, on a story with the structures imported documents carry.
use super::*;
use crate::model::space::Permission::{self, Layout, Text, TextImages};

fn resources() -> Resources {
    let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    Resources {
        styles: set(&["ParagraphStyle/Body", "CharacterStyle/Em"]),
        layers: set(&["ub8"]),
        swatches: set(&["Color/Black", "Color/Red", "Swatch/None", "Gradient/G"]),
        fonts: set(&["Minion Pro"]),
        ..Default::default()
    }
}

fn permitted(before: &str, after: &str, permission: Permission) -> bool {
    let b = Index::scan(before).unwrap();
    let a = Index::scan(after).unwrap();
    permits((before, &b), (after, &a), permission, &resources())
}

fn edit(base: &str, from: &str, to: &str) -> String {
    assert!(base.contains(from), "{from}");
    base.replacen(from, to, 1)
}

const STORY: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="20.0">"#,
    r#"<Story Self="u1" AppliedTOCStyle="n"><StoryPreference OpticalMarginAlignment="false"/>"#,
    r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">"#,
    r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" PointSize="12">"#,
    r#"<Content>Intro </Content><HyperlinkTextSource Self="u26" Name="Link" Hidden="false"><Content>link</Content></HyperlinkTextSource>"#,
    r#"<Content> after</Content><Br/></CharacterStyleRange>"#,
    r#"<CharacterStyleRange AppliedConditions="Condition/Draft"><Content>draft</Content></CharacterStyleRange>"#,
    r#"<XMLElement Self="x1" MarkupTag="XMLTag/Title"><CharacterStyleRange><Content>tagged</Content></CharacterStyleRange></XMLElement>"#,
    r#"<CharacterStyleRange><Change ChangeType="InsertedText" UserName="Tester" Date="2026-12-11T00:00:00"><Content>tracked</Content></Change>"#,
    r#"<Footnote><ParagraphStyleRange><CharacterStyleRange><Content><?ACE 4?>&#x9;Note text</Content></CharacterStyleRange></ParagraphStyleRange></Footnote>"#,
    r#"<Table Self="t1" BodyRowCount="1" ColumnCount="2"><Row Self="t1Row0" Name="0"/><Column Self="t1Column0" Name="0"/><Column Self="t1Column1" Name="1"/>"#,
    r#"<Cell Self="t1i0" Name="0:0" RowSpan="1" ColumnSpan="1"><ParagraphStyleRange><CharacterStyleRange><Content>Cell 0</Content></CharacterStyleRange></ParagraphStyleRange></Cell>"#,
    r#"<Cell Self="t1i1" Name="1:0" RowSpan="1" ColumnSpan="1"><ParagraphStyleRange><CharacterStyleRange><Content>Cell 1</Content></CharacterStyleRange></ParagraphStyleRange></Cell></Table>"#,
    r#"<Rectangle Self="u30" ItemTransform="1 0 0 1 0 0" FillColor="Color/Red"><AnchoredObjectSetting AnchoredPosition="Anchored" AnchorXoffset="0"/>"#,
    r#"<Image Self="u31" ItemTransform="1 0 0 1 0 0"><Link Self="u32" LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#,
    r#"</CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#,
);

#[test]
fn text_may_change_words_around_every_structure() {
    for (from, to) in [
        ("Cell 0", "Cell zero"),
        ("Note text", "A longer note"),
        (">link<", ">a link<"),
        ("tracked", "tracked and more"),
        ("Intro ", "Intro, rewritten "),
        ("draft", "draft text"),
        (">tagged<", ">tagged words<"),
        ("<Content> after</Content><Br/>", "<Content> after</Content><Br/><Content>new paragraph</Content><Br/>"),
        ("<Content>Intro </Content>", ""),
    ] {
        for p in [Text, TextImages, Layout] {
            assert!(permitted(STORY, &edit(STORY, from, to), p), "{from} -> {to} ({p:?})");
        }
    }
    // A paragraph split keeps the base's attributes on the new range.
    let split = edit(
        STORY,
        "<Content> after</Content>",
        r#"<Content> after</Content></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body"><CharacterStyleRange PointSize="12"><Content>next</Content>"#,
    );
    assert!(permitted(STORY, &split, Text));
    // Tracked typing: a new change record around new words.
    let tracked = edit(
        STORY,
        "<Content>draft</Content>",
        r#"<Content>draft</Content><Change ChangeType="InsertedText" UserName="P1" Date="2026-12-11T01:00:00"><Content>typed</Content></Change>"#,
    );
    assert!(permitted(STORY, &tracked, Text));
}

#[test]
fn text_formats_from_the_format_command_are_checked_values() {
    let cases = [
        ("PointSize=\"12\"", "PointSize=\"14\"", true),
        ("PointSize=\"12\"", "PointSize=\"0\"", false),
        ("PointSize=\"12\"", "PointSize=\"big\"", false),
        ("PointSize=\"12\"", "PointSize=\"12\" Tracking=\"50\"", true),
        ("PointSize=\"12\"", "PointSize=\"12\" Tracking=\"99999\"", false),
        ("PointSize=\"12\"", "PointSize=\"12\" FillColor=\"Color/Red\"", true),
        ("PointSize=\"12\"", "PointSize=\"12\" FillColor=\"Color/Evil\"", false),
        ("CharacterStyle/$ID/[No character style]", "CharacterStyle/Em", true),
        ("CharacterStyle/$ID/[No character style]", "CharacterStyle/Unknown", false),
        ("CharacterStyle/$ID/[No character style]", "ParagraphStyle/Body", false),
        ("AppliedConditions=\"Condition/Draft\"", "AppliedConditions=\"Condition/Other\"", false),
        ("AppliedConditions=\"Condition/Draft\"", "", true),
        ("<Content>draft</Content>", "<Properties><AppliedFont type=\"string\">Minion Pro</AppliedFont></Properties><Content>draft</Content>", true),
        ("<Content>draft</Content>", "<Properties><AppliedFont type=\"string\">Other Sans</AppliedFont></Properties><Content>draft</Content>", false),
        ("<Content>draft</Content>", "<Properties><Leading type=\"unit\">14</Leading></Properties><Content>draft</Content>", true),
        ("<Content>draft</Content>", "<Properties><Leading type=\"unit\">-3</Leading></Properties><Content>draft</Content>", false),
        ("<Content>draft</Content>", "<Properties><ZzVendor type=\"string\">x</ZzVendor></Properties><Content>draft</Content>", false),
    ];
    for (from, to, ok) in cases {
        assert_eq!(permitted(STORY, &edit(STORY, from, to), Text), ok, "{from} -> {to}");
    }
}

#[test]
fn text_keeps_tables_notes_links_and_anchored_objects() {
    for (from, to) in [
        ("<Row Self=\"t1Row0\" Name=\"0\"/>", "<Row Self=\"t1Row0\" Name=\"0\"/><Row Self=\"t1Row1\" Name=\"1\"/>"),
        ("BodyRowCount=\"1\"", "BodyRowCount=\"2\""),
        ("RowSpan=\"1\"", "RowSpan=\"2\""),
        ("<Footnote>", "<Footnote Self=\"x\">"),
        ("Name=\"Link\"", "Name=\"Other\""),
        ("<Content>draft</Content>", "<HyperlinkTextSource Self=\"u99\" Name=\"New\" Hidden=\"false\"><Content>draft</Content></HyperlinkTextSource>"),
        ("AnchorXoffset=\"0\"", "AnchorXoffset=\"12\""),
        ("FillColor=\"Color/Red\"", "FillColor=\"Color/Black\""),
        ("ItemTransform=\"1 0 0 1 0 0\" FillColor", "ItemTransform=\"1 0 0 1 9 9\" FillColor"),
        ("OpticalMarginAlignment=\"false\"", "OpticalMarginAlignment=\"true\""),
        ("AppliedTOCStyle=\"n\"", "AppliedTOCStyle=\"x\""),
        ("MarkupTag=\"XMLTag/Title\"", "MarkupTag=\"XMLTag/Other\""),
        ("<XMLElement Self=\"x1\" MarkupTag=\"XMLTag/Title\">", "<XMLElement Self=\"x1\" MarkupTag=\"XMLTag/Title\"><XMLElement Self=\"x2\" MarkupTag=\"XMLTag/Title\"/>"),
    ] {
        assert!(!permitted(STORY, &edit(STORY, from, to), Text), "{from} -> {to}");
    }
    // Moving a structure is a change of structure: the footnote goes after the table.
    let footnote = STORY.split("<Footnote>").nth(1).unwrap().split("</Footnote>").next().unwrap();
    let footnote = format!("<Footnote>{footnote}</Footnote>");
    let moved = STORY.replacen(&footnote, "", 1).replacen("</Table>", &format!("</Table>{footnote}"), 1);
    assert!(!permitted(STORY, &moved, Text));
    let without = STORY.replacen(&footnote, "", 1);
    assert!(!permitted(STORY, &without, Text));
}

#[test]
fn anchored_objects_follow_the_layout_and_images_rows() {
    let offset = edit(STORY, "AnchorXoffset=\"0\"", "AnchorXoffset=\"12\"");
    assert!(permitted(STORY, &offset, Layout));
    assert!(!permitted(STORY, &offset, TextImages));
    let fill = edit(STORY, "FillColor=\"Color/Red\"", "FillColor=\"Color/Black\"");
    assert!(permitted(STORY, &fill, Layout));
    let image = edit(STORY, "<Image Self=\"u31\" ItemTransform=\"1 0 0 1 0 0\"", "<Image Self=\"u31\" ItemTransform=\"2 0 0 2 0 0\"");
    assert!(permitted(STORY, &image, TextImages));
    assert!(!permitted(STORY, &image, Text));
}

const ITEM: &str = concat!(
    r#"<Rectangle Self="u1" ItemLayer="ub8" Name="$ID/" ItemTransform="1 0 0 1 10 10" FillColor="Color/Black" StrokeWeight="1" AppliedObjectStyle="ObjectStyle/$ID/[None]">"#,
    r#"<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>"#,
    r#"<PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/><PathPointType Anchor="0 10" LeftDirection="0 10" RightDirection="0 10"/>"#,
    r#"</PathPointArray></GeometryPathType></PathGeometry></Properties>"#,
    r#"<TransparencySetting><DropShadowSetting Mode="Drop"/></TransparencySetting>"#,
    r#"<TextWrapPreference Inverse="false" TextWrapSide="BothSides" TextWrapMode="None"/>"#,
    r#"<FrameFittingOption AutoFit="false" FittingOnEmptyFrame="None"/>"#,
    r#"<Image Self="u2" ItemTransform="1 0 0 1 0 0"><Link Self="u3" LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#,
);

#[test]
fn layout_may_change_geometry_paint_effects_wrap_and_fitting() {
    for (from, to) in [
        ("1 0 0 1 10 10", "1 0 0 1 40 12"),
        ("Anchor=\"0 10\"", "Anchor=\"0 30\""),
        ("FillColor=\"Color/Black\"", "FillColor=\"Gradient/G\" GradientFillAngle=\"45\" GradientFillLength=\"100\""),
        ("StrokeWeight=\"1\"", "StrokeWeight=\"3\" StrokeColor=\"Color/Red\" StrokeType=\"StrokeStyle/$ID/Dashed\" EndCap=\"RoundEndCap\" EndJoin=\"RoundEndJoin\""),
        ("StrokeWeight=\"1\"", "StrokeWeight=\"1\" TopLeftCornerOption=\"RoundedCorner\" TopLeftCornerRadius=\"12\""),
        ("<DropShadowSetting Mode=\"Drop\"/>", "<BlendingSetting Opacity=\"50\"/><DropShadowSetting Mode=\"Drop\" XOffset=\"4\" YOffset=\"4\" Size=\"9\"/>"),
        ("<TransparencySetting><DropShadowSetting Mode=\"Drop\"/></TransparencySetting>", ""),
        ("TextWrapMode=\"None\"/>", "TextWrapMode=\"BoundingBoxTextWrap\"><Properties><TextWrapOffset Top=\"6\" Left=\"6\" Bottom=\"6\" Right=\"6\"/></Properties></TextWrapPreference>"),
        ("FittingOnEmptyFrame=\"None\"", "FittingOnEmptyFrame=\"Proportionally\" FittingAlignment=\"CenterAnchor\""),
        ("<Image Self=\"u2\" ItemTransform=\"1 0 0 1 0 0\"", "<Image Self=\"u2\" ItemTransform=\"0.5 0 0 0.5 3 3\""),
    ] {
        assert!(permitted(ITEM, &edit(ITEM, from, to), Layout), "{from} -> {to}");
    }
    let frame = r#"<TextFrame Self="u5" ParentStory="u6" ItemLayer="ub8" ItemTransform="1 0 0 1 0 0"><TextFramePreference TextColumnCount="1"/></TextFrame>"#;
    let columns = edit(frame, "<TextFramePreference TextColumnCount=\"1\"/>", "<TextFramePreference TextColumnCount=\"2\" TextColumnGutter=\"12\" VerticalJustification=\"CenterAlign\"><Properties><InsetSpacing type=\"list\"><ListItem type=\"unit\">6</ListItem><ListItem type=\"unit\">6</ListItem><ListItem type=\"unit\">6</ListItem><ListItem type=\"unit\">6</ListItem></InsetSpacing></Properties></TextFramePreference>");
    assert!(permitted(frame, &columns, Layout));
    assert!(!permitted(frame, &columns, TextImages));
    let group = format!(r#"<Group Self="u9" ItemLayer="ub8" ItemTransform="1 0 0 1 0 0">{ITEM}</Group>"#);
    assert!(permitted(&group, &edit(&group, "1 0 0 1 10 10", "1 0 0 1 11 10"), Layout));
}

#[test]
fn layout_keeps_identity_links_and_unlisted_values() {
    for (from, to) in [
        ("FillColor=\"Color/Black\"", "FillColor=\"Color/Evil\""),
        ("ItemLayer=\"ub8\"", "ItemLayer=\"ub9\""),
        ("1 0 0 1 10 10", "1 0 0 1 NaN 10"),
        ("Name=\"$ID/\"", "Name=\"renamed\""),
        ("AppliedObjectStyle=\"ObjectStyle/$ID/[None]\"", "AppliedObjectStyle=\"ObjectStyle/Other\""),
        ("StrokeWeight=\"1\"", "StrokeWeight=\"-4\""),
        ("<Link Self=\"u3\"", "<Link Self=\"u4\""),
        ("</Image>", "</Image><Image Self=\"u7\"/>"),
    ] {
        assert!(!permitted(ITEM, &edit(ITEM, from, to), Layout), "{from} -> {to}");
    }
    let moved = edit(ITEM, "1 0 0 1 10 10", "1 0 0 1 40 12");
    assert!(!permitted(ITEM, &moved, Text));
    assert!(!permitted(ITEM, &moved, TextImages));
    let fill = edit(ITEM, "FillColor=\"Color/Black\"", "FillColor=\"Color/Red\"");
    assert!(!permitted(ITEM, &fill, TextImages));
    let image = edit(ITEM, "<Image Self=\"u2\" ItemTransform=\"1 0 0 1 0 0\"", "<Image Self=\"u2\" ItemTransform=\"2 0 0 2 0 0\"");
    assert!(permitted(ITEM, &image, TextImages));
    assert!(!permitted(ITEM, &image, Text));
}

/// Every name in the table is one the engine writes (or a structure of the text flow).
#[test]
fn the_table_reads_and_holds_engine_names() {
    let t = table();
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = String::new();
    let mut stack = vec![crates.join("edit/src"), crates.join("idml/src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                sources.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let names = t.range.iter().chain(&t.layout).chain(&t.subtree).chain(&t.change).copied()
        .chain(t.images.iter().flat_map(|(a, b)| [*a, *b]));
    for name in names {
        assert!(sources.contains(&format!("\"{name}\"")) || sources.contains(&format!("{name}=")) || sources.contains(&format!("<{name}")),
            "{name} is not a name the engine reads or writes");
    }
    assert!(t.format.contains("PointSize") && t.format.contains("FillColor") && t.format.len() > 50);
    assert!(t.range.contains("Content") && !t.range.contains("Table"));
    assert!(t.layout.contains("ItemTransform") && !t.layout.contains("Self"));
    assert!(t.subtree.contains("TransparencySetting") && t.images.contains(&("Image", "ItemTransform")));
}
