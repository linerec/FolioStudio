//! Renders transparency tiles and accounts for their layers on each output page.

use super::Source;
use super::workers::{parallel_budget, parallel_with_state};
use crate::pages::content::DrawnPages;
use crate::registry::Registry;
use crate::settings::OutputSettings;
use crate::{ExportOptions, flatten, memory};
use folio_render::sep::DocInks;
use std::collections::HashMap;
use std::time::Instant;

pub(super) struct Tiles {
    pub(super) by_job: Vec<Vec<flatten::TileImage>>,
    pub(super) inks: Option<DocInks>,
}

pub(super) fn render(
    source: Source<'_>,
    reg: &mut Registry<'_>,
    drawn: &mut DrawnPages,
    opts: &ExportOptions,
    output: &OutputSettings<'_>,
    threads: usize,
) -> Tiles {
    let Source { doc, layout, fonts } = source;
    let DrawnPages { outs, flat_jobs, flat_report, flat_kinds, flat_page_slot } = drawn;
    let mut flat_tiles: Vec<Vec<flatten::TileImage>> = (0..flat_jobs.len()).map(|_| Vec::new()).collect();
    let doc_inks = (!flat_jobs.is_empty()).then(|| folio_render::sep::document_inks(doc, layout, output.colors.as_ref().expect("colours when flattening")));
    let mut flat_failures: Vec<String> = Vec::new();
    if let (Some(inks), Some(colors), Some(conv)) = (&doc_inks, &output.colors, &output.conv) {
        let glyph_cache = folio_render::GlyphCache::new();
        let image_cache = folio_render::ImageCache::new();
        let scene = folio_render::Scene { doc, colors, layout, glyphs: fonts, glyph_cache: &glyph_cache, images: &image_cache };
        let ink_images = folio_render::sep::InkImages::new();
        let decode_budget = (opts.image_memory / 6).max(1);
        let tile_budget = (opts.image_memory / 6).max(1);
        let print_images = flatten::PrintImages::new(reg.graphics.entries(), conv, decode_budget);
        let ctx = flatten::RenderCtx {
            scene: &scene,
            inks,
            ink_images: &ink_images,
            source: Some(&print_images),
            smooth_ppi: opts.flatten.smooth_ppi,
            line_art_ppi: opts.flatten.line_art_ppi,
            level: opts.compression,
        };
        // effect rasters shared by the regions of a page
        let fx: Vec<folio_render::sep::FxCache> = (0..outs.len()).map(|_| folio_render::sep::FxCache::new()).collect();
        let rects = plan_tiles(&ctx, flat_jobs, &fx, threads, tile_budget, &mut flat_report.render_ms);
        let budget = memory::Budget::new(tile_budget);
        let rendered = parallel_with_state(rects.len(), threads, flatten::SampleBuffer::default, |samples, i| {
            let (k, r) = rects[i];
            let ppi = if r.line_art { ctx.line_art_ppi } else { flat_jobs[k].smooth_ppi.unwrap_or(ctx.smooth_ppi) };
            let bytes = flatten::work_bytes(r.i1 - r.i0 + 1, r.j1 - r.j0 + 1, ppi / ctx.smooth_ppi, inks.len());
            budget.run(bytes, || {
                let started = Instant::now();
                let image = flatten::render_rect(&ctx, &flat_jobs[k], r, &fx[flat_jobs[k].out_page], samples);
                (image, started.elapsed().as_secs_f64() * 1000.0)
            })
        });
        for (i, (image, ms)) in rendered.into_iter().enumerate() {
            flat_report.render_ms += ms;
            if let Some(image) = image {
                flat_tiles[rects[i].0].push(image);
            }
        }
        flat_failures = print_images.failures.lock().expect("PDF worker/cache lock is not poisoned").iter().take(8).cloned().collect();
    }
    for e in &flat_failures {
        reg.warn.add("image", format!("image could not be decoded for a flattened area ({e}); its preview was used"), None, None);
    }
    flat_report.kinds = flat_kinds.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let preview_graphics = flat_kinds.get("placed PDF drawn from its preview").copied().unwrap_or(0);
    flat_report.preview_graphics = preview_graphics;
    if preview_graphics > 0 {
        reg.warn.add("transparency", format!("{preview_graphics} placed PDF(s) with transparency or colour PDF 1.3 cannot hold were flattened from their low-resolution preview"), None, None);
    }
    for (k, tiles) in flat_tiles.iter().enumerate() {
        let slot = flat_page_slot.get(&flat_jobs[k].out_page).copied();
        for t in tiles {
            let bytes = t.layers.iter().map(|l| l.data.len() as u64).sum::<u64>();
            flat_report.images += t.layers.len();
            flat_report.bytes += bytes;
            if let Some(s) = slot {
                flat_report.per_page[s].2 += bytes;
            }
            if t.line_art {
                flat_report.line_art_images += t.layers.len();
                flat_report.line_art_area_pt2 += t.area;
            } else {
                flat_report.smooth_area_pt2 += t.area;
            }
        }
    }
    Tiles { by_job: flat_tiles, inks: doc_inks }
}

fn plan_tiles(
    ctx: &flatten::RenderCtx<'_>,
    flat_jobs: &mut [flatten::FlatJob],
    fx: &[folio_render::sep::FxCache],
    threads: usize,
    tile_budget: u64,
    render_ms: &mut f64,
) -> Vec<(usize, flatten::TileRect)> {
    // pass 1: which tiles hard edges of line art and text cross (smooth resolution)
    let rows: Vec<(usize, (i32, i32, i32))> = flat_jobs.iter().enumerate().flat_map(|(k, j)| j.cluster.runs.iter().map(move |r| (k, *r))).collect();
    let edges = parallel_budget(rows.len(), threads, tile_budget, |i| {
        let (_, (_, i0, i1)) = rows[i];
        flatten::work_bytes(i1 - i0 + 1, 1, 1.0, ctx.inks.len())
    }, |i| {
        let (k, run) = rows[i];
        let started = Instant::now();
        let hard = flatten::hard_tiles(ctx, &flat_jobs[k], run, &fx[flat_jobs[k].out_page]);
        (hard, started.elapsed().as_secs_f64() * 1000.0)
    });
    let mut hard: Vec<HashMap<(i32, i32), bool>> = (0..flat_jobs.len()).map(|_| HashMap::new()).collect();
    let mut detail: Vec<(f64, bool)> = vec![(0.0, false); flat_jobs.len()];
    for (i, (h, ms)) in edges.into_iter().enumerate() {
        *render_ms += ms;
        let (k, (j, i0, _)) = rows[i];
        detail[k] = (detail[k].0.max(h.image_detail), detail[k].1 || h.soft);
        for (n, v) in h.hard.into_iter().enumerate() {
            hard[k].insert((i0 + n as i32, j), v);
        }
    }
    for (k, job) in flat_jobs.iter_mut().enumerate() {
        job.smooth_ppi = Some(flatten::smooth_ppi_for(ctx.smooth_ppi, detail[k].0, detail[k].1));
    }
    flat_jobs.iter().enumerate().flat_map(|(k, job)| {
        flatten::plan_rects(job, &hard[k]).into_iter().map(move |rect| (k, rect))
    }).collect()
}
