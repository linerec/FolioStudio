use super::*;

// Two advances at 2048 units/em. The font only needs metadata and metrics for prepare.
fn metrics_font(fs_type: Option<u16>) -> Vec<u8> {
    let mut os2 = [0; 78];
    os2[8..10].copy_from_slice(&fs_type.unwrap_or_default().to_be_bytes());
    let mut head = [0; 54];
    head[18..20].copy_from_slice(&2048u16.to_be_bytes());
    let mut hhea = [0; 36];
    hhea[34..36].copy_from_slice(&2u16.to_be_bytes());

    // Macintosh name records for family "Fixture" (1) and style "Regular" (2).
    let mut name: Vec<_> = [0u16, 2, 30, 1, 0, 0, 1, 7, 0, 1, 0, 0, 2, 7, 7]
        .into_iter().flat_map(u16::to_be_bytes).collect();
    name.extend_from_slice(b"FixtureRegular");
    let tables: &[(&[u8; 4], &[u8])] = &[
        (b"OS/2", &os2),
        (b"head", &head),
        (b"hhea", &hhea),
        (b"hmtx", &[4, 0, 0, 0, 6, 1, 0, 0]),
        (b"maxp", &[0, 0, 0x50, 0, 0, 2]),
        (b"name", &name),
    ];
    let tables = if fs_type.is_some() { tables } else { &tables[1..] };
    let mut file = vec![0; 12 + 16 * tables.len()];
    file[..4].copy_from_slice(&[0, 1, 0, 0]);
    file[4..6].copy_from_slice(&(tables.len() as u16).to_be_bytes());
    for (i, &(tag, data)) in tables.iter().enumerate() {
        let offset = file.len().next_multiple_of(4);
        file.resize(offset, 0);
        let record = &mut file[12 + 16 * i..][..16];
        record[..4].copy_from_slice(tag);
        record[8..12].copy_from_slice(&(offset as u32).to_be_bytes());
        record[12..16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        file.extend_from_slice(data);
    }
    file
}

#[test]
fn prepare_keeps_widths_even_when_embedding_is_restricted() {
    let dir = std::env::temp_dir().join(format!("folio-pdf-embedding-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("fixture.ttf");
    for fs_type in [None, Some(0), Some(2), Some(4), Some(8)] {
        std::fs::write(&path, metrics_font(fs_type)).unwrap();
        let store = FontStore::from_dirs(&[(dir.clone(), folio_text::FontSource::Extra)]);
        let resolved = store.resolve("Fixture", "Regular", &[]);
        assert!(resolved.exact);
        let font = resolved.font;
        let registry = FontRegistry::prepare(&DocumentLayout::default(), &store, [(font, 1), (font, 2)]);
        let entry = &registry.entries[&font];
        let expected_width = 1537.0 * 1000.0 / 2048.0;
        assert_eq!(entry.widths, HashMap::from([(0, 500.0), (1, expected_width), (2, 0.0)]));
        if fs_type == Some(2) {
            assert!(!entry.is_embeddable());
            assert_eq!(entry.why_not.as_deref(), Some("the font's licence forbids embedding (OS/2 fsType restricted)"));
            assert_eq!(registry.glyph(font, 1), None);
        } else {
            assert!(entry.is_embeddable());
            assert_eq!(entry.why_not, None);
            assert_eq!(registry.glyph(font, 1), Some((1, expected_width)));
        }
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn prepare_reports_a_missing_font_file_for_synthetic_and_unknown_faces() {
    let store = FontStore::empty();
    let synthetic = store.resolve("Missing", "Regular", &[]).font;
    let unknown = FontId::MAX;
    let registry = FontRegistry::prepare(&DocumentLayout::default(), &store, [(synthetic, 1), (unknown, 1)]);
    for font in [synthetic, unknown] {
        let entry = &registry.entries[&font];
        assert!(entry.widths.is_empty());
        assert!(!entry.is_embeddable());
        assert_eq!(entry.why_not.as_deref(), Some("no font file (synthetic stand-in)"));
        assert_eq!(registry.glyph(font, 1), None);
    }
}

#[test]
fn subset_workers_report_missing_and_synthetic_faces() {
    let store = FontStore::empty();
    let synthetic = store.resolve("Missing", "Regular", &[]).font;
    let unknown = FontId::MAX;
    let registry = FontRegistry::prepare(&DocumentLayout::default(), &store, [(synthetic, 1), (unknown, 1)]);
    for (font, file_error, subset_error) in [
        (synthetic, "no font data", "no face info"),
        (unknown, "font not loaded", "font not loaded"),
    ] {
        assert_eq!(registry.subset_file(font, &store).err().as_deref(), Some(file_error));
        assert_eq!(registry.build_subset(font, &store).err().as_deref(), Some(subset_error));
    }
}

#[test]
fn subset_failure_disables_glyph_and_space_lookup() {
    let dirs: Vec<_> = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == folio_text::FontSource::System).collect();
    let store = FontStore::from_dirs(&dirs);
    let font = store.latin_fallback().expect("system font for Latin letters");
    let mut registry = FontRegistry::prepare(&DocumentLayout::default(), &store, [(font, 0)]);
    assert_eq!(registry.embeddable(), [font]);
    assert!(registry.entries[&font].file.is_none());
    assert!(registry.glyph(font, 0).is_some());
    assert!(registry.space(font).is_some());

    registry.take_files([(font, Err("bad subset".into()))]);
    assert!(registry.embeddable().is_empty());
    assert_eq!(registry.glyph(font, 0), None);
    assert_eq!(registry.space(font), None);
    assert_eq!(registry.entries[&font].why_not.as_deref(), Some("the font could not be embedded (bad subset)"));
}
