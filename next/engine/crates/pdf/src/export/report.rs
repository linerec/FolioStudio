//! Summarizes document resources, warnings and the written PDF.

#[cfg(test)]
mod tests;

use super::Source;
use crate::colors::{CsDef, Resolver};
use crate::output::document::Written;
use crate::registry::Registry;
use crate::settings::OutputSettings;
use crate::{ConvertReport, Exported, FlattenReport, FontReport, InkReport, LinkUsage, OutputIntentReport, Report};
use folio_model::Document;
use std::collections::{BTreeMap, HashMap};

fn ink_usage(doc: &Document, resolver: &Resolver<'_>) -> Vec<InkReport> {
    let mut inks: Vec<InkReport> = Vec::new();
    for ink in &doc.print.inks {
        let used = resolver.ink_use.get(&ink.name);
        inks.push(InkReport {
            name: ink.name.clone(),
            kind: if ink.process { "process".into() } else { "spot".into() },
            output: match (ink.process, used) {
                (true, _) => "own plate".into(),
                (false, Some(u)) => u.output.clone(),
                (false, None) => if ink.convert_to_process { "converted to process (unused)".into() } else { "own plate (unused)".into() },
            },
            uses: used.map_or(0, |u| u.uses),
        });
    }
    for (name, u) in &resolver.ink_use {
        if !doc.print.inks.iter().any(|i| &i.name == name) {
            inks.push(InkReport { name: name.clone(), kind: "spot".into(), output: u.output.clone(), uses: u.uses });
        }
    }
    inks
}

fn missing_character_counts(doc: &Document, missing: &[(String, String)]) -> Vec<usize> {
    let runs = doc.stories.values().flat_map(|s| &s.paragraphs).flat_map(|p| &p.runs);
    match missing {
        [] => Vec::new(),
        [(family, style)] => vec![runs
            .filter(|run| &run.attrs.font_family == family && &run.attrs.font_style == style)
            .map(|run| run.text.chars().count())
            .sum()],
        _ => {
            let mut counts: HashMap<_, usize> = missing.iter().map(|(f, s)| ((f, s), 0)).collect();
            for run in runs {
                if let Some(count) = counts.get_mut(&(&run.attrs.font_family, &run.attrs.font_style)) {
                    *count += run.text.chars().count();
                }
            }
            missing.iter().map(|(family, style)| counts[&(family, style)]).collect()
        }
    }
}

fn missing_fonts(source: Source<'_>) -> Vec<FontReport> {
    let Source { doc, layout, fonts } = source;
    let counts = missing_character_counts(doc, &layout.missing_fonts);
    layout.missing_fonts.iter().zip(counts).map(|((family, style), characters)| {
        let r = fonts.resolve(family, style, &doc.font_table);
        FontReport {
            family: family.clone(),
            style: style.clone(),
            embedded: fonts.face_info(r.font).map(|f| f.postscript.clone()),
            exact: r.exact,
            glyphs: 0,
            characters,
        }
    }).collect()
}

pub(super) fn finish(
    source: Source<'_>,
    mut reg: Registry<'_>,
    output: OutputSettings<'_>,
    written: Written,
    flat_report: FlattenReport,
    timings: BTreeMap<String, f64>,
) -> Exported {
    let Written { bytes, fonts_embedded, images_written, placed_converted, identifier } = written;
    let OutputSettings { profile_path, profile, facts, preset, flattening, cmyk_only, extra_warnings, conv, .. } = output;
    for (k, m) in reg.res.warnings.drain(..).chain(extra_warnings) {
        reg.warn.add(&k, m, None, None);
    }
    // What the document reader could not model is missing from the print as well.
    // Effects, opacity and blend modes are reported per drawn item instead (the writer draws
    // drop shadows, glows, feathers and partial transparency itself).
    let per_item = |w: &str| {
        w.starts_with("effect ") || w.starts_with("blend mode ") || w.ends_with(" opacity not modelled")
    };
    for w in source.doc.warnings.iter().filter(|w| !per_item(w.as_str())) {
        reg.warn.add("document", w.clone(), None, None);
    }
    let inks = ink_usage(source.doc, &reg.res);
    reg.counts.separation_spaces = reg.res.spaces.defs.iter().filter(|d| matches!(d, CsDef::Separation { .. })).count();
    reg.counts.devicen_spaces = reg.res.spaces.defs.iter().filter(|d| matches!(d, CsDef::DeviceN { .. })).count();
    let fonts_missing = missing_fonts(source);
    if !fonts_missing.is_empty() {
        reg.warn.add("font", format!("{} font(s) missing: text set and embedded with substitutes (a print shop will reject this)", fonts_missing.len()), None, None);
    }
    let mut links_summary: BTreeMap<String, usize> = BTreeMap::new();
    let links: Vec<LinkUsage> = reg
        .graphics
        .links
        .values()
        .map(|l| {
            *links_summary.entry(l.used.clone()).or_default() += 1;
            LinkUsage {
                uri: l.uri.clone(),
                used: l.used.clone(),
                how: l.how.clone(),
                path: l.path.clone(),
                pages: l.pages.clone(),
                placements: l.placements,
                written: l.written.clone(),
            }
        })
        .collect();
    let converted = cmyk_only.then(|| ConvertReport {
        destination: facts.description.clone(),
        rgb_images: conv.as_ref().map_or(0, |c| c.converted.load(std::sync::atomic::Ordering::Relaxed)),
        rgb_images_own_profile: conv.as_ref().map_or(0, |c| c.own_profile.load(std::sync::atomic::Ordering::Relaxed)),
        placed_pdfs: placed_converted,
    });
    let report = Report {
        ok: true,
        preset: preset.key().into(),
        standard: preset.standard().into(),
        output: String::new(),
        bytes: bytes.len() as u64,
        output_intent: OutputIntentReport {
            profile: profile_path.display().to_string(),
            description: facts.description.clone(),
            identifier: identifier.into(),
            bytes: profile.len(),
            class: String::from_utf8_lossy(&facts.class).into_owned(),
            version: format!("{}.{}", facts.version.0, facts.version.1),
        },
        images_written,
        counts: reg.counts.clone(),
        inks,
        fonts_missing,
        fonts_embedded,
        links,
        links_summary,
        warnings: reg.warn.map.into_values().collect(),
        timings_ms: timings,
        flatten: flattening.then_some(flat_report),
        converted,
    };
    Exported { pdf: bytes, report }
}
