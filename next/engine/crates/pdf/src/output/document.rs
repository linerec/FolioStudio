//! Serializes assembled pages, resources, and metadata in PDF object order.

mod catalog;
mod forms;
mod paint;
mod rasters;

pub(crate) use catalog::{LayerGroup, layer_groups};

use super::assets::{ImageColorRefs, WrittenImages, write_fonts, write_images};
use super::color_spaces::{ColorSpaceInput, WrittenColorSpaces, write_color_spaces};
use super::page_tree::{PageTree, write_page_tree};
use super::{RefTables, Refs};
use crate::pages::PageOut;
use crate::pdfimport::FileChunk;
use crate::registry::Registry;
use crate::{EmbeddedFont, ExportError, ExportOptions, FlattenReport, Preset};
use crate::{flatten, fonts, images, meta};
use folio_model::Document;
use folio_text::FontStore;
use pdf_writer::Pdf;
use std::collections::BTreeMap;

pub(crate) struct WriteInput<'a, 'd> {
    pub(crate) doc: &'d Document,
    pub(crate) opts: &'a ExportOptions,
    pub(crate) fonts: &'d FontStore,
    pub(crate) preset: Preset,
    pub(crate) flattening: bool,
    pub(crate) cmyk_only: bool,
    pub(crate) level: u32,
    pub(crate) profile: &'a [u8],
    pub(crate) facts: &'a meta::IccFacts,
    pub(crate) rgb_profile: Option<&'a [u8]>,
    pub(crate) ocgs: &'a [LayerGroup<'d>],
    pub(crate) outs: &'a [PageOut],
    pub(crate) page_data: &'a [Vec<u8>],
    pub(crate) form_data: &'a [Vec<u8>],
    pub(crate) font_ids: &'a [u32],
    pub(crate) subsets: &'a [Result<fonts::Subset, String>],
    pub(crate) encoded: &'a mut [Result<images::Encoded, String>],
    pub(crate) flat_jobs: &'a [flatten::FlatJob],
    pub(crate) flat_tiles: &'a mut [Vec<flatten::TileImage>],
    pub(crate) flat_report: &'a FlattenReport,
    pub(crate) doc_inks: Option<&'a folio_render::sep::DocInks>,
    pub(crate) export_secs: i64,
    pub(crate) date: &'a str,
}

pub(crate) struct Written {
    pub(crate) bytes: Vec<u8>,
    pub(crate) fonts_embedded: Vec<EmbeddedFont>,
    pub(crate) images_written: BTreeMap<String, usize>,
    pub(crate) placed_converted: usize,
    pub(crate) identifier: &'static str,
}

fn new_pdf(input: &WriteInput<'_, '_>, import_files: &[FileChunk]) -> Pdf {
    let mut pdf = if input.flattening {
        let streams = input.encoded.iter().flatten().map(|e| {
            e.data.len() + e.mask.as_ref().map_or(0, |(_, _, data)| data.len()) + e.smask.as_ref().map_or(0, Vec::len)
        }).sum::<usize>();
        let placed = import_files.iter().map(|f| f.chunk.len()).sum::<usize>();
        let content = input.page_data.iter().chain(input.form_data).map(Vec::len).sum::<usize>();
        let payload = streams + placed + content + input.flat_report.bytes as usize;
        Pdf::with_capacity(payload + payload / 16 + (1 << 20))
    } else {
        Pdf::new()
    };
    let (vmaj, vmin) = input.preset.version();
    // optional content is PDF 1.5: [High Quality Print] and [Press Quality] are written as PDF 1.5 with Acrobat layers
    let (vmaj, vmin) = if input.ocgs.is_empty() { (vmaj, vmin) } else { (vmaj, vmin).max((1, 5)) };
    pdf.set_version(vmaj as u8, vmin as u8);
    pdf
}

pub(crate) fn write_document<'d>(reg: &mut Registry<'d>, input: WriteInput<'_, 'd>) -> Result<Written, ExportError> {
    let import_files = reg.graphics.take_import_files();
    let mut pdf = new_pdf(&input, &import_files);
    let mut refs = Refs(0);
    let document = catalog::DocumentRefs::reserve(&mut refs, input.ocgs.len());

    let colors = write_color_spaces(&mut pdf, &mut refs, reg, ColorSpaceInput {
        document_rgb: input.doc.print.rgb_profile.as_deref(),
        cmyk_only: input.cmyk_only,
        encoded: input.encoded,
        flat_tiles: input.flat_tiles,
        doc_inks: input.doc_inks,
        rgb_profile: input.rgb_profile,
        oi_profile_ref: document.profile,
        level: input.level,
    })?;
    let WrittenColorSpaces { gray_black, extra_ink_state, flat_cs, cs_refs, rgb_cs_ref, image_profile_refs } = colors;
    let reserved_forms = forms::reserve_forms(&mut refs, &reg.forms);
    let flat_refs = rasters::write_flat_tiles(&mut pdf, &mut refs, input.flat_tiles, &flat_cs, &cs_refs);
    let raster_refs = rasters::write_effect_rasters(&mut pdf, &mut refs, &reg.rasters, input.level);
    let gs_refs = paint::write_graphics_states(&mut pdf, &mut refs, &reg.gs, &reserved_forms);

    let (font_refs, fonts_embedded) = write_fonts(
        &mut pdf, &mut refs, reg, input.fonts, input.font_ids, input.subsets, input.level,
    );
    let WrittenImages { refs: image_refs, alpha: image_alpha, counts: images_written } = write_images(
        &mut pdf, &mut refs, reg, input.encoded,
        ImageColorRefs {
            gray_black,
            cs_refs: &cs_refs,
            rgb_cs_ref,
            oi_profile_ref: document.profile,
            image_profile_refs: &image_profile_refs,
        },
        input.level,
    );
    let (imported_refs, placed_converted) = forms::write_imports(
        &mut pdf, &mut refs, reg, import_files, input.flattening, rgb_cs_ref.unwrap_or(document.profile),
    );
    let shading_refs = paint::write_shadings(&mut pdf, &mut refs, &reg.shadings, &cs_refs);
    let pattern_refs = paint::write_patterns(&mut pdf, &mut refs, &reg.patterns, &shading_refs);
    let form_refs = forms::resolve_forms(&reg.forms, &reserved_forms, &imported_refs);
    let refs_tables = RefTables {
        cs: &cs_refs,
        gs: &gs_refs,
        fonts: &font_refs,
        forms: &form_refs,
        images: &image_refs,
        shadings: &shading_refs,
        patterns: &pattern_refs,
        rasters: &raster_refs,
        ocgs: &document.layers,
    };
    forms::write_forms(&mut pdf, &reg.forms, input.form_data, &refs_tables, forms::FlatForms {
        jobs: input.flat_jobs,
        tiles: input.flat_tiles,
        rasters: &flat_refs,
        extra_ink_state,
    });

    let transparent_pages = write_page_tree(&mut pdf, &mut refs, reg, &refs_tables, PageTree {
        root: document.pages,
        pages: input.outs,
        content: input.page_data,
        image_alpha: &image_alpha,
        document_id: input.opts.document_id.as_deref(),
        flattening: input.flattening,
    });
    reg.counts.pages_with_transparency = if input.flattening { input.flat_report.pages } else { transparent_pages };

    let identifier = document.write(&mut pdf, &input);
    let bytes = pdf.finish();
    Ok(Written { bytes, fonts_embedded, images_written, placed_converted, identifier })
}
