//! Font-table mappings for text extracted from a PDF.

mod cmap;

use std::collections::{HashMap, HashSet};
use ttf_parser::gsub::{Ligature, SingleSubstitution};
use ttf_parser::opentype_layout::Coverage;

/// Reverse cmap plus GSUB: text for each glyph in `glyphs`, and the glyphs the cmap itself
/// maps (the rest were reached through substitutions).
pub(super) fn unicode_of(face: &ttf_parser::Face<'_>, glyphs: &[u16]) -> (HashMap<u16, String>, HashSet<u16>) {
    let wanted: HashSet<u16> = glyphs.iter().copied().collect();
    let mut map = cmap::direct_mappings(face.tables().cmap, &wanted);
    let direct: HashSet<u16> = map.keys().copied().collect();
    // Glyphs reached only through substitutions (ligatures, small caps, alternates).
    if let Some(gsub) = face.tables().gsub {
        use ttf_parser::gsub::SubstitutionSubtable as S;
        let mut from_single = HashSet::new();
        for _round in 0..3 {
            let mut added = false;
            for li in 0..gsub.lookups.len() {
                let Some(lookup) = gsub.lookups.get(li) else { continue };
                for st in lookup.subtables.into_iter::<S>() {
                    match st {
                        S::Single(single) => {
                            for_each_single_substitution(single, |source, target| {
                                if wanted.contains(&target)
                                    && record_single_substitution(&mut map, &mut from_single, source, target)
                                {
                                    added = true;
                                }
                            });
                        }
                        S::Alternate(alt) => {
                            for_each_covered_glyph(&alt.coverage, |source, i| {
                                let Some(set) = alt.alternate_sets.get(i) else { return };
                                for alternate in set.alternates {
                                    if wanted.contains(&alternate.0) && !map.contains_key(&alternate.0) {
                                        let Some(text) = map.get(&source) else { return };
                                        map.insert(alternate.0, text.clone());
                                        added = true;
                                    }
                                }
                            });
                        }
                        S::Ligature(lig) => {
                            for_each_covered_glyph(&lig.coverage, |first, i| {
                                let Some(set) = lig.ligature_sets.get(i) else { return };
                                for k in 0..set.len() {
                                    let Some(ligature) = set.get(k) else { continue };
                                    let target = ligature.glyph.0;
                                    if wanted.contains(&target) && !map.contains_key(&target)
                                        && let Some(text) = ligature_text(&map, first, ligature)
                                    {
                                        map.insert(target, text);
                                        added = true;
                                    }
                                }
                            });
                        }
                        _ => {}
                    }
                }
            }
            if !added {
                break;
            }
        }
    }
    (map, direct)
}

/// Allocate the result only when every component already has text.
fn ligature_text(map: &HashMap<u16, String>, first: u16, ligature: Ligature<'_>) -> Option<String> {
    let glyphs = || std::iter::once(first).chain(ligature.components.into_iter().map(|glyph| glyph.0));
    let mut bytes = 0;
    for glyph in glyphs() {
        bytes += map.get(&glyph)?.len();
    }
    let mut text = String::with_capacity(bytes);
    for glyph in glyphs() {
        text.push_str(&map[&glyph]);
    }
    Some(text)
}

/// Only single substitutions compete with one another. Equal first characters keep the first mapping.
fn record_single_substitution(
    map: &mut HashMap<u16, String>,
    from_single: &mut HashSet<u16>,
    source: u16,
    target: u16,
) -> bool {
    let Some(candidate) = map.get(&source) else { return false };
    if let Some(current) = map.get(&target)
        && (!from_single.contains(&target) || candidate.chars().next() >= current.chars().next())
    {
        return false;
    }
    map.insert(target, candidate.clone());
    from_single.insert(target);
    true
}

fn for_each_single_substitution(single: SingleSubstitution<'_>, mut visit: impl FnMut(u16, u16)) {
    match single {
        SingleSubstitution::Format1 { coverage, delta } => {
            for_each_covered_glyph(&coverage, |glyph, _| visit(glyph, glyph.wrapping_add_signed(delta)));
        }
        SingleSubstitution::Format2 { coverage, substitutes } => {
            for_each_covered_glyph(&coverage, |glyph, index| {
                if let Some(substitute) = substitutes.get(index) {
                    visit(glyph, substitute.0);
                }
            });
        }
    }
}

/// Visits (glyph ID, coverage index) pairs in table order.
fn for_each_covered_glyph(coverage: &Coverage<'_>, mut visit: impl FnMut(u16, u16)) {
    match coverage {
        Coverage::Format1 { glyphs } => {
            for (index, glyph) in glyphs.into_iter().enumerate() {
                visit(glyph.0, index as u16);
            }
        }
        Coverage::Format2 { records } => {
            for record in records.into_iter() {
                for glyph in record.start.0..=record.end.0 {
                    visit(glyph, record.value.saturating_add(glyph - record.start.0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
