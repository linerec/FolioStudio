use super::{Source, missing_fonts};
use folio_model::layout::DocumentLayout;
use folio_model::{CharacterAttrs, Document, Paragraph, Story, TextRun};
use folio_text::FontStore;

fn run(family: &str, style: &str, text: &str) -> TextRun {
    TextRun {
        text: text.into(),
        attrs: CharacterAttrs { font_family: family.into(), font_style: style.into(), ..Default::default() },
        ..Default::default()
    }
}

#[test]
fn missing_font_rows_keep_layout_order_and_count_unicode_scalars_across_stories() {
    let mut doc = Document::default();
    let first = Paragraph {
        runs: vec![run("A", "Regular", "한😀"), run("A", "Bold", "e\u{301}"), run("B", "Regular", "unused")],
        ..Default::default()
    };
    let second = Paragraph { runs: vec![run("A", "Regular", "A")], ..Default::default() };
    let last = Paragraph { runs: vec![run("A", "Regular", "BC"), run("A", "Bold", "")], ..Default::default() };
    doc.stories.insert("one".into(), Story { paragraphs: vec![first, second], ..Default::default() });
    doc.stories.insert("two".into(), Story { paragraphs: vec![last], ..Default::default() });

    let fonts = FontStore::empty();
    let mut layout = DocumentLayout::default();
    assert!(missing_fonts(Source { doc: &doc, layout: &layout, fonts: &fonts }).is_empty());
    layout.missing_fonts.push(("A".into(), "Regular".into()));
    assert_eq!(missing_fonts(Source { doc: &doc, layout: &layout, fonts: &fonts })[0].characters, 5);
    let expected = [("A", "Bold", 2), ("B", "Bold", 0), ("A", "Regular", 5), ("A", "Bold", 2)];
    layout.missing_fonts = expected.iter().map(|&(f, s, _)| (f.into(), s.into())).collect();
    let rows = missing_fonts(Source { doc: &doc, layout: &layout, fonts: &fonts });
    let actual: Vec<_> = rows.iter().map(|r| (r.family.as_str(), r.style.as_str(), r.characters)).collect();
    assert_eq!(actual, expected);
    assert!(rows.iter().all(|r| r.embedded.is_none() && !r.exact && r.glyphs == 0));
}
