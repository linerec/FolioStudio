//! Resolve each subset glyph's ToUnicode text in CID order.

use super::{FontEntry, unicode};
use std::cmp::Reverse;
use ttf_parser::{Face, GlyphId};

pub(super) fn subset_text(face: &Face<'_>, entry: &FontEntry) -> Vec<String> {
    let (mapped, direct) = unicode::unicode_of(face, &entry.order);
    entry
        .order
        .iter()
        .map(|&glyph| {
            let observed = entry.observed.get(&glyph).and_then(|counts| {
                counts
                    .iter()
                    .max_by_key(|(ch, count)| (**count, Reverse(**ch)))
                    .map(|(&ch, _)| ch)
            });
            let Some(ch) = observed else {
                return mapped.get(&glyph).cloned().unwrap_or_default();
            };
            let Some(text) = mapped.get(&glyph) else {
                return ch.to_string();
            };

            // An Arabic presentation form or a cmap alias represents the observed character.
            if is_arabic_presentation(text) || face.glyph_index(ch) == Some(GlyphId(glyph)) {
                return ch.to_string();
            }
            // Keep the displayed case from the cmap, or the complete substituted ligature.
            if direct.contains(&glyph) || (text.starts_with(ch) && text.chars().count() > 1) {
                return text.clone();
            }
            ch.to_string()
        })
        .collect()
}

fn is_arabic_presentation(text: &str) -> bool {
    text.chars()
        .all(|ch| matches!(ch, '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'))
}
