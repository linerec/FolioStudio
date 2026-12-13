//! Coordinates the ordered stages of a PDF export.

mod content;
mod report;
mod tiles;
mod workers;

use self::content::Content;
use self::workers::{parallel, parallel_budget};
use crate::output::document::{WriteInput, write_document};
use crate::pages::plan;
use crate::registry::FormDef;
use crate::settings::OutputSettings;
use crate::{ExportError, ExportOptions, Exported, LinkReport, Preset, flatten, images, meta};
use folio_model::layout::DocumentLayout;
use folio_model::Document;
use folio_text::FontStore;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Source<'d> {
    doc: &'d Document,
    layout: &'d DocumentLayout,
    fonts: &'d FontStore,
}

/// Writes the document using the selected PDF preset.
pub fn export(
    doc: &Document,
    layout: &DocumentLayout,
    fonts: &FontStore,
    links: Option<LinkReport>,
    opts: &ExportOptions,
) -> Result<Exported, ExportError> {
    if opts.preset == Preset::Small { return Err(ExportError::OutputProfile("smallest-file RGB conversion is not supported".into())); }
    let started = Instant::now();
    let mut timings = BTreeMap::new();
    let threads = if opts.threads == 0 {
        std::thread::available_parallelism().map_or(4, |n| n.get())
    } else {
        opts.threads
    };
    let source = Source { doc, layout, fonts };
    let output = OutputSettings::resolve(doc, opts)?;

    if opts.booklet.is_some() && (output.flattening || opts.marks.any()) {
        return Err(ExportError::Unsupported("a booklet is written as PDF/X-4 without printer's marks (flattening presets and marks are not supported)".into()));
    }
    let pages = plan(doc, opts);
    if pages.is_empty() {
        return Err(ExportError::NoPages);
    }
    let export_secs = opts.release_time.unwrap_or_else(meta::now_secs);
    let date = meta::xmp_date(export_secs);
    let Content { mut reg, ocgs, mut drawn } =
        content::prepare(source, opts, &output, links, &pages, &date, threads, &mut timings);

    let t = Instant::now();
    let subsets = {
        let font_ids: Vec<_> = reg.fonts.entries.values()
            .filter(|entry| entry.drawn && entry.is_embeddable())
            .map(|entry| entry.font)
            .collect();
        parallel(font_ids.len(), threads, |i| {
            let font = font_ids[i];
            (font, reg.fonts.build_subset(font, fonts))
        })
    };
    timings.insert("fonts".into(), t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let level = opts.compression;
    let mut encoded = encode_images(&reg.graphics.images, opts, &output, threads);
    timings.insert("images".into(), t.elapsed().as_secs_f64() * 1000.0);

    let t = Instant::now();
    let mut tiles = tiles::render(source, &mut reg, &mut drawn, opts, &output, threads);
    if output.flattening {
        timings.insert("flatten".into(), t.elapsed().as_secs_f64() * 1000.0);
    }
    let t = Instant::now();
    let page_data: Vec<Vec<u8>> = parallel(drawn.outs.len(), threads, |i| images::flate(&drawn.outs[i].content, level));
    let form_data: Vec<Vec<u8>> = parallel(reg.forms.len(), threads, |i| match &reg.forms[i] {
        FormDef::Group { content, .. } | FormDef::Mask { content, .. } => images::flate(content, level),
        FormDef::Imported(_) => Vec::new(),
        FormDef::Flat(k) => images::flate(&flatten::form_content(&tiles.by_job[*k]), level),
    });
    timings.insert("compress".into(), t.elapsed().as_secs_f64() * 1000.0);

    let t = Instant::now();
    let written = write_document(&mut reg, WriteInput {
        doc,
        opts,
        fonts,
        preset: output.preset,
        flattening: output.flattening,
        cmyk_only: output.cmyk_only,
        level,
        profile: &output.profile,
        facts: &output.facts,
        rgb_profile: output.rgb_profile.as_deref(),
        ocgs: &ocgs,
        outs: &drawn.outs,
        page_data: &page_data,
        form_data: &form_data,
        subsets: &subsets,
        encoded: &mut encoded,
        flat_jobs: &drawn.flat_jobs,
        flat_tiles: &mut tiles.by_job,
        flat_report: &drawn.flat_report,
        doc_inks: tiles.inks.as_ref(),
        export_secs,
        date: &date,
    })?;
    timings.insert("write".into(), t.elapsed().as_secs_f64() * 1000.0);
    timings.insert("total".into(), started.elapsed().as_secs_f64() * 1000.0);
    Ok(report::finish(source, reg, output, written, drawn.flat_report, timings))
}

fn encode_images(
    jobs: &[crate::graphics::ImageJob],
    opts: &ExportOptions,
    output: &OutputSettings<'_>,
    threads: usize,
) -> Vec<Result<images::Encoded, String>> {
    let settings = images::Settings {
        doc_rgb: output.rgb_profile.clone().map(Arc::new),
        level: opts.compression,
        image_compression: opts.image_compression.clone(),
        jpeg_quality: opts.jpeg_quality,
        downsample: opts.downsample.map(|(above, to)| images::Downsample { above, to, reuse_rows: opts.reuse_image_rows }),
        convert: output.conv.clone().filter(|_| output.cmyk_only || output.preset == Preset::X3),
        no_smask: output.flattening,
    };
    parallel_budget(
        jobs.len(),
        threads,
        if output.flattening { opts.image_memory.min(384 << 20) } else { opts.image_memory },
        // decoded samples, their working copies and the compressed result
        |i| if jobs[i].uses == 0 { 0 } else { jobs[i].decoded.map(|d| d * 3).unwrap_or(jobs[i].bytes * 8) },
        // an image only flattened regions show is not written
        |i| if jobs[i].uses == 0 { Err(String::new()) } else { images::encode(&jobs[i], &settings) },
    )
}
