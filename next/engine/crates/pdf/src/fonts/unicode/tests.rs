use super::*;
use crate::fonts::tests::{with_test_cmaps, with_test_face};
use ttf_parser::LazyArray16;

fn coverage_pairs(coverage: Coverage<'_>) -> Vec<(u16, u16)> {
    let mut pairs = Vec::new();
    for_each_covered_glyph(&coverage, |glyph, index| pairs.push((glyph, index)));
    pairs
}

fn substitutions(single: SingleSubstitution<'_>) -> Vec<(u16, u16)> {
    let mut pairs = Vec::new();
    for_each_single_substitution(single, |glyph, out| pairs.push((glyph, out)));
    pairs
}

#[test]
fn single_delta_wraps_at_both_glyph_id_limits() {
    let coverage = Coverage::Format1 { glyphs: LazyArray16::new(&[0, 0, 0xff, 0xff]) };
    let shifted = |delta| substitutions(SingleSubstitution::Format1 { coverage, delta });
    assert_eq!(shifted(-1), [(0, 65535), (65535, 65534)]);
    assert_eq!(shifted(1), [(0, 1), (65535, 0)]);
}

#[test]
fn single_list_skips_missing_indices_and_visits_later_ranges() {
    let records = [
        0, 3, 0, 3, 0, 9, // index 9 is absent
        0, 7, 0, 8, 0, 1, // indices 1 and 2
    ];
    let coverage = Coverage::Format2 { records: LazyArray16::new(&records) };
    let substitutes = LazyArray16::new(&[0, 11, 0, 0, 0, 17]);
    assert_eq!(substitutions(SingleSubstitution::Format2 { coverage, substitutes }), [(7, 0), (8, 17)]);
}

#[test]
fn coverage_list_uses_each_glyphs_position() {
    let list = |data| Coverage::Format1 { glyphs: LazyArray16::new(data) };
    assert!(coverage_pairs(list(&[])).is_empty());
    assert_eq!(coverage_pairs(list(&[0, 3, 0, 11, 0xff, 0xff])), [(3, 0), (11, 1), (65535, 2)]);
}

#[test]
fn coverage_ranges_keep_their_start_index_and_include_the_last_glyph() {
    let ranges = |data| Coverage::Format2 { records: LazyArray16::new(data) };
    assert!(coverage_pairs(ranges(&[])).is_empty());
    let records = [
        0, 5, 0, 6, 0, 0,                  // 5..=6 starts at index 0
        0, 8, 0, 7, 0, 2,                  // reversed range contributes no glyphs
        0, 9, 0, 9, 0, 17,                 // singleton with its own index
        0xff, 0xfd, 0xff, 0xff, 0xff, 0xfe, // index saturates at u16::MAX
    ];
    assert_eq!(
        coverage_pairs(ranges(&records)),
        [(5, 0), (6, 1), (9, 17), (65533, 65534), (65534, 65535), (65535, 65535)]
    );
}

fn mappings(sources: &[(char, u32)], lookups: &[u16], wanted: &[u16]) -> (HashMap<u16, String>, HashSet<u16>) {
    with_test_face(sources, lookups, |face| unicode_of(face, wanted))
}

#[test]
fn direct_text_skips_controls_and_unrequested_glyphs() {
    let sources = [
        ('\0', 1), ('\u{1f}', 2), (' ', 2), ('Z', 3), ('~', 4),
        ('\u{7f}', 5), ('\u{80}', 6), ('\u{9f}', 7), ('\u{a0}', 8), ('𐐀', 9),
    ];
    let (text, direct) = mappings(&sources, &[], &[1, 2, 4, 5, 6, 7, 8, 9]);
    assert_eq!(text, HashMap::from([
        (2, " ".into()), (4, "~".into()), (8, "\u{a0}".into()), (9, "𐐀".into()),
    ]));
    assert_eq!(direct, HashSet::from([2, 4, 8, 9]));
}

#[test]
fn aliases_use_the_lowest_unicode_scalar_before_expanding_ligatures() {
    let subtables = [
        (0, 4, &[('z', 2), ('\u{fb01}', 1)][..]),
        (3, 0, &[('!', 1), ('?', 3)][..]), // symbol encoding
        (3, 10, &[('A', 2), ('\u{a0}', 1), ('Ａ', 2)][..]),
    ];
    let (text, direct) = with_test_cmaps(&subtables, &[], |face| unicode_of(face, &[1, 2, 3]));
    assert_eq!(text, HashMap::from([(1, "\u{a0}".into()), (2, "A".into())]));
    assert_eq!(direct, HashSet::from([1, 2]));
}

#[test]
fn seven_latin_presentation_forms_expand_but_stay_direct_mappings() {
    let sources = [
        ('\u{fb00}', 1), ('\u{fb01}', 2), ('\u{fb02}', 3), ('\u{fb03}', 4),
        ('\u{fb04}', 5), ('\u{fb05}', 6), ('\u{fb06}', 7), ('\u{fb13}', 8),
    ];
    let glyphs = [1, 2, 3, 4, 5, 6, 7, 8];
    let (text, direct) = mappings(&sources, &[], &glyphs);
    assert_eq!(glyphs.map(|g| text[&g].as_str()), ["ff", "fi", "fl", "ffi", "ffl", "st", "st", "\u{fb13}"]);
    assert_eq!(direct, HashSet::from(glyphs));
}

#[test]
fn single_substitutions_keep_direct_text_and_the_lowest_initial_character() {
    let sources = [('.', 2), ('A', 6), ('x', 3), ('z', 1), ('\u{fb00}', 5), ('\u{fb01}', 4)];
    let lookups = [
        1, 4,                // lookup list
        1, 0, 1, 8,          // single substitution, one subtable
        2, 22, 8,            // format 2, coverage offset, eight replacements
        9, 9, 9, 10, 10, 3, 11, 7,
        1, 8, 1, 2, 3, 4, 5, 6, 7, 9, // glyphs in coverage order
    ];
    let (text, direct) = mappings(&sources, &lookups, &(1..=11).collect::<Vec<_>>());
    assert_eq!(direct, HashSet::from([1, 2, 3, 4, 5, 6]));
    assert_eq!(text[&3], "x");   // direct text survives the smaller 'A'
    assert_eq!(text[&9], ".");   // z, then '.', then x
    assert_eq!(text[&10], "fi"); // "fi" precedes "ff" and both start with f
    assert_eq!(text[&7], ".");
    assert_eq!(text[&11], ".");  // 7 -> 11 is visited before 9 -> 7
    assert!(!text.contains_key(&8));
}

#[test]
fn single_substitution_preserves_an_earlier_alternate() {
    let lookups = [
        2, 6, 32,      // offsets of the alternate and single lookups
        3, 0, 1, 8,    // alternate substitution
        1, 12, 1, 8,   // format 1 with one alternate set
        1, 5,          // glyph 5 is an alternate of glyph 1
        1, 1, 1,       // coverage: glyph 1
        1, 0, 1, 8,    // single substitution
        2, 8, 1, 5,    // glyph 2 also produces glyph 5
        1, 1, 2,       // coverage: glyph 2
    ];
    let (text, direct) = mappings(&[('.', 2), ('z', 1)], &lookups, &[1, 2, 5]);
    assert_eq!(direct, HashSet::from([1, 2]));
    assert_eq!(text[&5], "z");
    let (without_alternate, _) = mappings(&[('.', 2)], &lookups, &[2, 5]);
    assert_eq!(without_alternate[&5], ".");
}

#[test]
fn alternates_fill_only_requested_unmapped_targets_in_table_order() {
    let lookups = [
        1, 4,                // lookup list
        3, 0, 1, 8,          // alternate substitution
        1, 36, 3, 12, 26, 32, // coverage and three alternate sets
        6, 1, 2, 5, 5, 6, 9, // self, direct, repeated, new and unrequested targets
        2, 5, 7,             // glyph 5 already has text from glyph 1
        1, 8,                // source glyph 4 has no text
        1, 3, 1, 2, 4,       // coverage: source glyphs in table order
    ];
    let (text, direct) = mappings(&[('.', 2), ('z', 1)], &lookups, &[1, 2, 4, 5, 6, 7, 8]);
    assert_eq!(direct, HashSet::from([1, 2]));
    assert_eq!(text.len(), 5);
    assert_eq!(text[&1], "z");
    assert_eq!(text[&2], ".");
    assert_eq!(text[&5], "z");
    assert_eq!(text[&6], "z");
    assert_eq!(text[&7], ".");
}

#[test]
fn ligatures_join_complete_component_texts_in_order() {
    let lookups = [
        1, 4,                 // one lookup
        4, 0, 1, 8,           // ligature substitution
        1, 8, 1, 14,          // coverage and one ligature set
        1, 1, 1,              // first component is glyph 1
        3, 8, 16, 26,         // three records in table order
        8, 3, 7, 3,           // this record can use glyph 7 on the next pass
        7, 4, 2, 2, 3,        // repeated component with multi-character text
        9, 4, 2, 4, 3,        // middle component has no mapping
    ];
    let sources = [('日', 3), ('\u{fb01}', 2), ('𐐀', 1)];
    let (text, direct) = mappings(&sources, &lookups, &[1, 2, 3, 4, 7, 8, 9]);
    assert_eq!(direct, HashSet::from([1, 2, 3]));
    assert_eq!(text[&7], "𐐀fifi日");
    assert_eq!(text[&8], "𐐀𐐀fifi日日");
    assert!(!text.contains_key(&9));
}

#[test]
fn incomplete_ligature_leaves_the_target_for_the_next_record() {
    let lookups = [
        1, 4,                 // one lookup
        4, 0, 1, 8,           // ligature substitution
        1, 8, 1, 14,          // coverage and one ligature set
        1, 1, 1,              // first component is glyph 1
        3, 8, 16, 22,         // three candidates for glyph 5
        5, 3, 2, 4,           // glyph 4 has no mapping
        5, 2, 2,              // first complete candidate
        5, 1,                 // first component alone
    ];
    let sources = [('a', 1), ('b', 2)];
    let (text, _) = mappings(&sources, &lookups, &[1, 2, 4, 5]);
    assert_eq!(text[&5], "ab");
    let (first_only, _) = mappings(&sources, &lookups, &[1, 5]);
    assert_eq!(first_only[&5], "a");
    let (missing_first, _) = mappings(&sources, &lookups, &[2, 5]);
    assert!(!missing_first.contains_key(&5));
}
