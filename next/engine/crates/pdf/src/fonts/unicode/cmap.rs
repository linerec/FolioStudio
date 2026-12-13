//! Direct glyph text from a font's Unicode cmap subtables.

use std::collections::{HashMap, HashSet};
use ttf_parser::cmap::Table;

pub(super) fn direct_mappings(cmap: Option<Table<'_>>, wanted: &HashSet<u16>) -> HashMap<u16, String> {
    let mut map = HashMap::<u16, String>::new();
    let Some(cmap) = cmap else { return map };

    for subtable in cmap.subtables {
        if !subtable.is_unicode() {
            continue;
        }
        subtable.codepoints(|cp| {
            // Some fonts also map control codes to the space glyph.
            if cp < 0x20 || (0x7F..0xA0).contains(&cp) {
                return;
            }
            if let Some(glyph) = subtable.glyph_index(cp)
                && wanted.contains(&glyph.0)
                && let Some(ch) = char::from_u32(cp)
            {
                let current = map.get(&glyph.0).and_then(|text| text.chars().next());
                if current.is_none_or(|previous| ch < previous) {
                    map.insert(glyph.0, ch.to_string());
                }
            }
        });
    }

    // Expand presentation forms only after choosing the lowest code point across all subtables.
    for text in map.values_mut() {
        let letters = match text.as_str() {
            "\u{FB00}" => "ff",
            "\u{FB01}" => "fi",
            "\u{FB02}" => "fl",
            "\u{FB03}" => "ffi",
            "\u{FB04}" => "ffl",
            "\u{FB05}" | "\u{FB06}" => "st",
            _ => continue,
        };
        *text = letters.to_owned();
    }
    map
}
