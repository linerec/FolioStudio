//! Prepares fonts and layer resources, then draws pages in document order.

use super::{Source, workers::parallel};
use crate::colors::Resolver;
use crate::output::document::{LayerGroup, layer_groups};
use crate::pages::content::{DrawnPages, MarkGlyphs, PageDrawInput, draw_pages};
use crate::pages::{OutPage, page_info_text, simple_shape};
use crate::registry::Registry;
use crate::settings::OutputSettings;
use crate::{ExportOptions, LinkReport, fonts, graphics, spotconv};
use std::collections::BTreeMap;
use std::time::Instant;

pub(super) struct Content<'d> {
    pub(super) reg: Registry<'d>,
    pub(super) ocgs: Vec<LayerGroup<'d>>,
    pub(super) drawn: DrawnPages,
}

pub(super) fn prepare<'d>(
    source: Source<'d>,
    opts: &ExportOptions,
    output: &OutputSettings<'_>,
    links: Option<LinkReport>,
    pages: &[OutPage<'d>],
    date: &str,
    threads: usize,
    timings: &mut BTreeMap<String, f64>,
) -> Content<'d> {
    let Source { doc, layout, fonts } = source;
    // Page information glyphs.
    let info_font = if opts.marks.page_info { fonts.latin_fallback() } else { None };
    let stamp = format!("{}  {} UTC", &date[..10], &date[11..16]);
    let info_glyphs: Vec<MarkGlyphs> = pages
        .iter()
        .map(|p| {
            let (l, r) = page_info_text(opts, p, &stamp);
            info_font.map(|f| (simple_shape(fonts, f, &l), simple_shape(fonts, f, &r))).unwrap_or_default()
        })
        .collect();
    let extra: Vec<(u32, u16)> =
        info_font.map(|f| info_glyphs.iter().flat_map(|(a, b)| a.iter().chain(b)).map(|(g, _)| (f, *g)).collect()).unwrap_or_default();

    let t = Instant::now();
    let mut font_reg = fonts::FontRegistry::prepare(layout, fonts, &extra);
    let ids = font_reg.embeddable();
    let files = parallel(ids.len(), threads, |i| fonts::subset_file(&font_reg.entries[&ids[i]], fonts));
    font_reg.take_files(files);
    timings.insert("subset".into(), t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let resolver = match (&output.colors, output.cmyk_only) {
        (Some(c), true) => Resolver::with_cmyk_output(doc, c.clone()),
        _ => Resolver::new(doc),
    };
    let mut gfx = graphics::Graphics::new(links, fonts, spotconv::InkRules::from_doc(doc));
    gfx.set_output(output.flattening, output.colors.clone().filter(|_| output.cmyk_only));
    let mut reg = Registry::new(resolver, font_reg, gfx);
    // Each exported layer gets its own optional-content group when Acrobat layers are enabled.
    reg.export_layers = opts.export_layers;
    let ocgs = if opts.acrobat_layers && output.preset.layers_allowed() { layer_groups(doc, opts.export_layers) } else { Vec::new() };
    if !ocgs.is_empty() {
        reg.ocg_of_layer = Some(ocgs.iter().enumerate().filter_map(|(i, g)| g.layer.map(|l| (l.to_owned(), i))).collect());
    }
    reg.counts.layout_glyphs = layout.frames.values().flat_map(|f| &f.lines).map(|l| l.glyphs.len()).sum();
    // Phase 1: page content in document order.
    let drawn = draw_pages(
        &mut reg,
        PageDrawInput { doc, layout, fonts, opts, pages, flattening: output.flattening, info_font, info_glyphs: &info_glyphs },
    );
    timings.insert("content".into(), t.elapsed().as_secs_f64() * 1000.0);
    reg.graphics.release_sources();
    Content { reg, ocgs, drawn }
}
