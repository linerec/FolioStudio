use super::*;

mod embedding;

#[test]
fn prepare_numbers_glyphs_from_frames_page_frames_and_extras_per_font() {
    use folio_model::layout::{FrameText, LaidLine, PageFrameText, PlacedGlyph};
    use folio_model::Paint;

    fn frame(ids: &[(FontId, u16)]) -> FrameText {
        let glyphs = ids.iter().map(|&(font, glyph)| PlacedGlyph {
            font,
            glyph,
            x: 0.0,
            y: 0.0,
            size: 12.0,
            hscale: 1.0,
            vscale: 1.0,
            skew: 0.0,
            path_transform: None,
            fill: Paint::None,
            stroke: Paint::None,
            stroke_weight: 0.0,
            overprint_fill: false,
            overprint_stroke: false,
            fill_gradient: None,
            stroke_gradient: None,
        }).collect();
        FrameText { lines: vec![LaidLine { glyphs, ..Default::default() }], ..Default::default() }
    }

    let mut layout = DocumentLayout::default();
    layout.frames.insert("body".into(), frame(&[(5, 90), (2, 90), (5, 12)]));
    layout.page_frames.push(PageFrameText { page: 1, frame: frame(&[(5, 31), (5, 12)]) });
    let extra = [(7, 0), (5, 12), (5, 6), (5, 0)];
    let registry = FontRegistry::prepare(&layout, &FontStore::empty(), extra);

    assert_eq!(registry.entries.keys().copied().collect::<Vec<_>>(), [2, 5, 7]);
    for (font, expected) in [(2, &[0, 90][..]), (5, &[0, 6, 12, 31, 90]), (7, &[0])] {
        let entry = &registry.entries[&font];
        assert_eq!(entry.order, expected);
        for (code, &glyph) in expected.iter().enumerate() {
            assert_eq!(entry.remap.get(glyph), Some(code as u16));
        }
    }
}

#[test]
fn prepare_adds_the_space_of_a_used_font_once() {
    let dirs: Vec<_> = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == folio_text::FontSource::System).collect();
    let fonts = FontStore::from_dirs(&dirs);
    let font = fonts.latin_fallback().expect("system font for Latin letters");
    let faces = fonts.snapshot();
    let face = faces.get(font).unwrap().ttf().unwrap();
    let space = face.glyph_index(' ').unwrap().0;
    let letter = face.glyph_index('A').unwrap().0;
    let mut expected = [0, space, letter];
    expected.sort_unstable();

    for extra in [vec![(font, letter)], vec![(font, space), (font, letter)]] {
        let registry = FontRegistry::prepare(&DocumentLayout::default(), &fonts, extra);
        assert_eq!(registry.entries.len(), 1);
        assert_eq!(registry.entries[&font].order, expected);
        assert!(registry.space(font).is_some());
        assert_eq!(registry.space(font), registry.glyph(font, space));
    }
}

#[test]
fn subset_tag_preserves_glyph_order() {
    assert_eq!(subset_tag(0, &[0]), "FAVXMP");
    assert_eq!(subset_tag(0, &[0, 1, 258, 65535]), "LUJXVZ");
    assert_eq!(subset_tag(0, &[0, 65535, 258, 1]), "PTNHNG");
}

#[test]
fn subset_tag_includes_the_font_id() {
    let glyphs = [0, 1, 258, 65535];
    assert_eq!(subset_tag(1, &glyphs), "KUJXVZ");
    assert_eq!(subset_tag(0x1234_5678, &glyphs), "FDWJUQ");
}

#[test]
fn postscript_name_keeps_allowed_ascii_in_order() {
    let ascii: String = (0u8..=127).map(char::from).collect();
    let expected = concat!(
        "!\"$&'*+,-.0123456789:;=?@", "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "\\^_`", "abcdefghijklmnopqrstuvwxyz", "|~",
    );
    assert_eq!(sanitize_ps(&ascii), expected);
    assert_eq!(sanitize_ps("한글AéB"), "AB");
    assert_eq!(sanitize_ps(""), "Font");
    assert_eq!(sanitize_ps(" [한]/#"), "Font");
}

#[test]
fn postscript_name_limits_the_filtered_result_to_100_characters() {
    let prefix = "A".repeat(99);
    assert_eq!(sanitize_ps(&prefix), prefix);
    let expected = format!("{prefix}B");
    assert_eq!(sanitize_ps(&expected), expected);
    assert_eq!(sanitize_ps(&format!("/{prefix}한#BC")), expected);
}

pub(super) fn with_test_face<T>(
    sources: &[(char, u32)], lookups: &[u16], run: impl FnOnce(&ttf_parser::Face<'_>) -> T,
) -> T {
    with_test_cmaps(&[(3, 10, sources)], lookups, run)
}

type CmapSubtable<'a> = (u16, u16, &'a [(char, u32)]);

pub(super) fn with_test_cmaps<T>(
    subtables: &[CmapSubtable<'_>], lookups: &[u16], run: impl FnOnce(&ttf_parser::Face<'_>) -> T,
) -> T {
    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|word| word.to_be_bytes()).collect()
    }
    let mut head = [0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut cmap = words(&[0, subtables.len() as u16]);
    let mut data = Vec::new();
    for &(platform, encoding, sources) in subtables {
        cmap.extend(words(&[platform, encoding]));
        let offset = 4 + 8 * subtables.len() + data.len();
        cmap.extend((offset as u32).to_be_bytes());
        data.extend(words(&[12, 0])); // format 12, reserved
        let groups = sources.len() as u32;
        for field in [16 + 12 * groups, 0, groups] { // length, language, group count
            data.extend(field.to_be_bytes());
        }
        for &(ch, glyph) in sources {
            for field in [ch as u32, ch as u32, glyph] {
                data.extend(field.to_be_bytes());
            }
        }
    }
    cmap.extend(data);
    let mut gsub = words(&[1, 0, 10, 10, 12, 0]); // version 1.0, empty script and feature lists
    gsub.extend(words(lookups));
    let face = ttf_parser::Face::from_raw_tables(ttf_parser::RawFaceTables {
        head: &head,
        hhea: &[0; 36],
        maxp: &[0, 0, 0x50, 0, 0, 12],
        cmap: Some(&cmap),
        gsub: Some(&gsub),
        ..Default::default()
    }).unwrap();
    run(&face)
}

#[test]
fn extracted_text_resolves_aliases_arabic_forms_and_ligatures() {
    let sources = [('⽇', 1), ('日', 1), ('\u{fb01}', 2), ('\u{fe91}', 3)];
    let lookups = [
        1, 4,         // one lookup
        1, 0, 1, 8,   // single substitution
        2, 8, 1, 4,   // replace with glyph 4
        1, 1, 2,      // coverage: glyph 2
    ];
    with_test_face(&sources, &lookups, |face| {
        let mut registry = FontRegistry::prepare(&DocumentLayout::default(), &FontStore::empty(), (1..=4).map(|g| (0, g)));
        let text = |r: &FontRegistry| super::extraction::subset_text(face, &r.entries[&0]);
        assert_eq!(text(&registry), ["", "⽇", "fi", "\u{fe91}", "fi"]);

        registry.observe(0, 1, '日'); // same glyph as the lower code point ⽇
        registry.observe(0, 2, 'x'); // direct cmap still supplies the entire ligature
        registry.observe(0, 3, 'ب'); // contextual presentation form yields to the source
        registry.observe(0, 4, 'f'); // substituted ligature starts with the observed letter
        assert_eq!(text(&registry), ["", "日", "fi", "ب", "fi"]);

        registry.observe(0, 4, 'x');
        registry.observe(0, 4, 'x');
        assert_eq!(text(&registry)[4], "x");
    });
}

#[test]
fn subset_text_keeps_displayed_case_and_counts_observations_for_unmapped_glyphs() {
    let dirs: Vec<_> = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == folio_text::FontSource::System).collect();
    let fonts = FontStore::from_dirs(&dirs);
    let font = fonts.latin_fallback().expect("system font for Latin letters");
    let faces = fonts.snapshot();
    let face = faces.get(font).unwrap().ttf().unwrap();
    let capital = face.glyph_index('A').unwrap().0;
    let mut registry = FontRegistry::prepare(&DocumentLayout::default(), &fonts, [(font, capital)]);
    let file = registry.subset_file(font, &fonts).unwrap();
    registry.take_files([(font, Ok(file))]);
    let capital_cid = usize::from(registry.entries[&font].remap.get(capital).unwrap());
    let text = |registry: &FontRegistry| registry.build_subset(font, &fonts).unwrap().unicode;

    registry.observe(font, capital, 'a');
    let initial = text(&registry);
    assert_eq!(initial[capital_cid], "A");
    assert_eq!(initial[0], "");

    registry.observe(font, 0, 'z');
    registry.observe(font, 0, '가');
    assert_eq!(text(&registry)[0], "z"); // equal counts use the lower code point
    registry.observe(font, 0, '가');
    assert_eq!(text(&registry)[0], "가");
}

#[test]
fn subset_results_keep_their_font_ids_when_a_font_is_skipped() {
    let glyphs = [(3, 1), (1, 1), (2, 1)];
    let mut registry = FontRegistry::prepare(&DocumentLayout::default(), &FontStore::empty(), glyphs);
    for id in [1, 3] {
        registry.entries.get_mut(&id).unwrap().why_not = None;
    }
    let skipped_reason = registry.entries[&2].why_not.clone();
    let ids = registry.embeddable();
    assert_eq!(ids, [1, 3]);
    let files = [Err("bad subset".into()), Ok(vec![7, 8])];
    registry.take_files(ids.into_iter().zip(files));

    assert_eq!(registry.embeddable(), [3]);
    let failed = &registry.entries[&1];
    assert_eq!(failed.why_not.as_deref(), Some("the font could not be embedded (bad subset)"));
    assert!(failed.file.is_none());
    assert_eq!(registry.entries[&2].why_not, skipped_reason);
    assert!(registry.entries[&2].file.is_none());
    assert_eq!(registry.entries[&3].file.as_deref(), Some([7, 8].as_slice()));
    assert!(registry.entries[&3].why_not.is_none());
}

#[test]
fn subset_embeds_the_cff_table_or_the_whole_font_file() {
    let dirs: Vec<_> = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == folio_text::FontSource::System).collect();
    let fonts = FontStore::from_dirs(&dirs);
    let font = fonts.latin_fallback().expect("system font for face metrics");
    let mut registry = FontRegistry::prepare(&DocumentLayout::default(), &fonts, [(font, 0)]);
    assert_eq!(registry.build_subset(font, &fonts).err().as_deref(), Some("font was not subset"));

    // One table at offset 28. Its three bytes exclude the trailing padding.
    let mut file = vec![0; 28];
    file[4..6].copy_from_slice(&1u16.to_be_bytes());
    file[20..24].copy_from_slice(&28u32.to_be_bytes());
    file[24..28].copy_from_slice(&3u32.to_be_bytes());
    file.extend_from_slice(&[7, 8, 9, 0]);

    file[..4].copy_from_slice(b"OTTO");
    file[12..16].copy_from_slice(b"CFF ");
    registry.take_files([(font, Ok(file.clone()))]);
    let cff = registry.build_subset(font, &fonts).unwrap();
    assert!(cff.cff);
    assert_eq!(cff.data, [7, 8, 9]);

    file[24..28].copy_from_slice(&0u32.to_be_bytes());
    registry.take_files([(font, Ok(file.clone()))]);
    let empty_cff = registry.build_subset(font, &fonts).unwrap();
    assert!(empty_cff.cff);
    assert!(empty_cff.data.is_empty());

    file[..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    file[12..16].copy_from_slice(b"glyf");
    file[24..28].copy_from_slice(&3u32.to_be_bytes());
    registry.take_files([(font, Ok(file.clone()))]);
    let truetype = registry.build_subset(font, &fonts).unwrap();
    assert!(!truetype.cff);
    assert_eq!(truetype.data, file);
}
