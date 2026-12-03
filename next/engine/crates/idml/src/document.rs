//! Assemble model documents from the parsed parts listed in the designmap.

mod catalog;
mod preferences;
mod print;
pub(super) mod references;
pub(super) mod spreads;
mod stories;

use crate::{
    Error, ReaderData, chapter, color, conditions, endnotes, footnotes, hyperlinks, indexes, numbering,
    package, preflight, props, saved, strokes, styles, text, textpath, toc, traps,
};
use crate::items::ItemReader;
use crate::props::Props;
use crate::warn::Warnings;
use crate::xml::Element;
use folio_model::{Document, SourceInfo};
use std::collections::BTreeMap;
use std::path::Path;

/// What a full read learns beyond the document that an incremental update (`ReadBase`) needs.
pub(super) struct Facts {
    /// The saved-lines sidecar as parsed (None: there is none or it was left out).
    pub(super) sidecar: Option<saved::Sidecar>,
    /// Each part's `TextPath` child -> owning item pairs (what `textpath::FrameIds` holds, by part).
    pub(super) text_paths: BTreeMap<String, Vec<(String, String)>>,
}

/// The document from parsed parts.
pub(super) fn build(pkg: &package::Package<'_>, idml: &Path, byte_len: u64, data: &ReaderData) -> Result<Document, Error> {
    build_with_facts(pkg, idml, byte_len, data).map(|(doc, _)| doc)
}

/// The facts of the document that come from outside the spread and story parts: read the same way by the full read and by an
/// incremental update of it.
pub(super) struct Globals<'a> {
    pub(super) colors: color::Colors,
    pub(super) sheet: styles::StyleSheet<'a>,
    pub(super) stroke_styles: strokes::StrokeStyles,
    pub(super) global_light: (f64, f64),
    pub(super) view: folio_model::ViewPreferences,
}

pub(super) fn globals<'a>(dm: &Element<'a>, graphic: &[&'a Element<'a>], styles_parts: &[&'a Element<'a>], prefs_parts: &[&'a Element<'a>], w: &mut Warnings) -> Globals<'a> {
    let colors = color::Colors::read(graphic, w);
    let sheet = styles::StyleSheet::new(styles_parts, w);
    let stroke_styles = strokes::StrokeStyles::read(graphic);
    let global_light = prefs_parts.iter().find_map(|r| r.child("TransparencyPreference"))
        .map(|t| (t.f64("GlobalLightAngle").unwrap_or(120.0), t.f64("GlobalLightAltitude").unwrap_or(30.0))).unwrap_or((120.0, 30.0));
    let mut view = preferences::view(prefs_parts);
    if let Some(z) = dm.attr("ZeroPoint").and_then(props::nums).filter(|z| z.len() == 2) {
        view.zero_point = [z[0], z[1]];
    }
    Globals { colors, sheet, stroke_styles, global_light, view }
}

/// The parts the designmap lists for `kind` (`Graphic`, `Spread`, …) with their paths, in the designmap's order; a listed part the
/// package lacks is a warning.
fn named_parts<'p>(pkg: &'p package::Package<'_>, kind: &'static str, w: &mut Warnings) -> Vec<(&'p str, &'p Element<'p>)> {
    pkg.designmap
        .children_named(kind)
        .filter_map(|e| e.attr("src"))
        .filter_map(|src| match pkg.part(src) {
            Some(p) => Some((src, p)),
            None => {
                w.add(format!("{kind} part {src} missing from package"));
                None
            }
        })
        .collect()
}

pub(super) fn build_with_facts(pkg: &package::Package<'_>, idml: &Path, byte_len: u64, data: &ReaderData) -> Result<(Document, Facts), Error> {
    let mut w = Warnings::default();

    let reader_name = match &data.parser {
        Some(p) => format!("{p} + folio-idml"),
        None => String::from("folio-idml"),
    };
    let previews = &data.previews;
    let sidecar = data.saved_lines.as_ref().and_then(|v| match saved::parse(v) {
        Ok(s) => Some(s),
        Err(e) => {
            w.add(format!("saved lines: left out: {e}"));
            None
        }
    });
    for m in &data.warnings {
        w.add(m.clone());
    }

    let dm = &pkg.designmap;
    let named = |kind: &'static str, w: &mut Warnings| named_parts(pkg, kind, w);
    let parts = |kind: &'static str, w: &mut Warnings| -> Vec<&Element<'_>> { named_parts(pkg, kind, w).into_iter().map(|(_, p)| p).collect() };
    let graphic = parts("Graphic", &mut w);
    let styles_parts = parts("Styles", &mut w);
    let fonts_parts = parts("Fonts", &mut w);
    let prefs_parts = parts("Preferences", &mut w);
    let master_named = named("MasterSpread", &mut w);
    let spread_named = named("Spread", &mut w);
    let story_named = named("Story", &mut w);
    let master_parts: Vec<&Element<'_>> = master_named.iter().map(|(_, p)| *p).collect();
    let spread_parts: Vec<&Element<'_>> = spread_named.iter().map(|(_, p)| *p).collect();
    let story_parts: Vec<&Element<'_>> = story_named.iter().map(|(_, p)| *p).collect();
    let (text_path_frames, text_paths) = textpath::FrameIds::tracked(master_named.iter().chain(&spread_named).chain(&story_named).map(|(n, p)| (*n, *p)));
    let traps = traps::read(&styles_parts, &spread_parts);

    let Globals { colors, sheet, stroke_styles, global_light, view } = globals(dm, &graphic, &styles_parts, &prefs_parts, &mut w);
    let reader = ItemReader { text_path_frames: &text_path_frames, sheet: &sheet, colors: &colors, previews, strokes: &stroke_styles, links: &data.links, embedded: &data.embedded, global_light };

    let layers = catalog::layers(dm);
    let (master_spreads, spreads) = spreads::read(&reader, master_parts, spread_parts, &view.ruler_origin, dm, &mut w)?;

    // Conditions whose text InDesign hides (and does not compose or print).
    let conditions = conditions::from_element(dm);
    let hidden_conditions = conditions.iter().filter(|c| !c.visible).map(|c| c.id.clone()).collect();
    let story_reader = text::StoryReader {
        sheet: &sheet,
        colors: &colors,
        items: &reader,
        hidden_conditions: &hidden_conditions,
        saved: sidecar.as_ref(),
    };
    let stories = stories::read(&story_reader, &story_parts, dm, &mut w)?;

    let font_table = catalog::fonts(&fonts_parts);
    let text_preferences = preferences::text(&prefs_parts);
    let footnotes = footnotes::options(&prefs_parts, &colors, &mut w);
    let print = print::read(dm, &prefs_parts, &graphic);
    let pasteboard = preferences::pasteboard(&prefs_parts);
    let dom_version = dm.attr("DOMVersion").unwrap_or_default().to_owned();
    let swatch_order = catalog::swatch_order(dm, &graphic, &colors);
    let styles = catalog::style_catalog(&styles_parts);
    let text_variables = catalog::text_variables(dm);
    let (chapter_number, chapter_number_source) = chapter::from_element(prefs_parts.iter().find_map(|r| r.child("ChapterNumberPreference")));

    let mut doc = Document {
        numbering_lists: numbering::from_element(dm),
        story_order: dm.attr("StoryList").unwrap_or_default().split_whitespace().map(str::to_owned).collect(),
        conditions,
        condition_indicators: dm.children_named("ConditionalTextPreference").next().and_then(|p| p.attr("ShowConditionIndicators")).map(folio_model::conditions::Indicators::from_idml).unwrap_or_default(),
        indexes: indexes::from_elements(dm, &story_parts),
        traps,
        hyperlinks: hyperlinks::from_elements(dm, &story_parts),
        stroke_styles: stroke_styles.definitions.clone(),
        preflight_profiles: preflight::from_element(dm),
        preflight_settings: preflight::settings(dm),
        toc_styles: styles_parts.iter().flat_map(|r| toc::from_element(r)).chain(toc::from_element(dm)).collect(),
        toc_stories: story_parts.iter().filter_map(|r| r.child("Story")).filter_map(|s| {
            let style = s.attr("AppliedTOCStyle")?;
            (style != "n").then(|| (s.attr("Self").unwrap_or_default().to_owned(), style.to_owned()))
        }).collect(),
        source: SourceInfo {
            path: std::path::absolute(idml).unwrap_or_else(|_| idml.to_path_buf()).to_string_lossy().into_owned(),
            bytes: byte_len,
            reader: reader_name,
            dom_version,
        },
        spreads,
        master_spreads,
        stories,
        swatches: colors.swatches,
        layers,
        fonts_used: Vec::new(),
        font_table,
        warnings: Vec::new(),
        gradients: colors.gradients,
        text_preferences,
        print,
        pasteboard,
        footnotes,
        endnotes: endnotes::options(dm),
        swatch_order,
        styles,
        view,
        text_variables,
        chapter_number,
        chapter_number_source,
        facts: folio_model::DocumentFacts { created: xmp_date(pkg.metadata(), "CreateDate"), modified: xmp_date(pkg.metadata(), "ModifyDate"), ..Default::default() },
    };
    doc.fonts_used = references::fonts_used(&doc);
    references::check_references(&doc, &mut w);
    doc.warnings = w.into_strings();
    Ok((doc, Facts { sidecar, text_paths }))
}

/// A date of the package's XMP packet (`xmp:CreateDate`, `xmp:ModifyDate`) as written, as an element or as an attribute; empty
/// without one (the text variables of dates then keep the result the file stores).
fn xmp_date(xmp: &str, name: &str) -> String {
    for open in [format!(":{name}>"), format!(":{name}=\"")] {
        if let Some(at) = xmp.find(&open) {
            let rest = &xmp[at + open.len()..];
            let end = rest.find(['<', '"']).unwrap_or(rest.len());
            return rest[..end].trim().to_owned();
        }
    }
    String::new()
}
