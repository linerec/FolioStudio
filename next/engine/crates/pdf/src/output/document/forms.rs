//! Numbers placed and local forms, then writes transparency groups, flattened forms, and masks.

use super::super::{RefTables, Refs, write_resources};
use super::rasters::TileRefs;
use crate::flatten;
use crate::pdfimport::FileChunk;
use crate::registry::{FormDef, Registry};
use pdf_writer::{Filter, Name, Pdf, Ref};
use std::collections::HashMap;

/// Soft masks can refer to a local form before its stream is written.
/// Imported forms acquire their final number when the source PDF is copied.
pub(super) fn reserve_forms(refs: &mut Refs, forms: &[FormDef]) -> Vec<Ref> {
    forms
        .iter()
        .map(|f| match f {
            FormDef::Imported(_) => Ref::new(i32::MAX),
            _ => refs.next(),
        })
        .collect()
}

pub(super) fn write_imports(
    pdf: &mut Pdf,
    refs: &mut Refs,
    reg: &mut Registry<'_>,
    import_files: Vec<FileChunk>,
    flattening: bool,
    rgb_for_imports: Ref,
) -> (Vec<Ref>, usize) {
    let mut file_maps: Vec<HashMap<Ref, Ref>> = Vec::new();
    let mut placed_converted = 0;
    for (fi, fc) in import_files.into_iter().enumerate() {
        // a placed PDF only the flattener's rasters show is not written (PDF 1.3 cannot hold it)
        if flattening && !reg.graphics.file_used(fi) {
            file_maps.push(HashMap::new());
            continue;
        }
        placed_converted += usize::from(fc.rgb_converted);
        let mut map: HashMap<Ref, Ref> = HashMap::new();
        fc.chunk.renumber_into(pdf, |old| {
            if old == fc.default_rgb {
                return rgb_for_imports;
            }
            *map.entry(old).or_insert_with(|| refs.next())
        });
        file_maps.push(map);
    }
    let mut imported_refs: Vec<Ref> = Vec::new();
    for imp in &reg.graphics.imported {
        imported_refs.push(file_maps[imp.file].get(&imp.form).copied().unwrap_or(rgb_for_imports));
        reg.counts.imported_pdf_pages += 1;
    }
    (imported_refs, placed_converted)
}

pub(super) fn resolve_forms(forms: &[FormDef], reserved: &[Ref], imported: &[Ref]) -> Vec<Ref> {
    forms
        .iter()
        .enumerate()
        .map(|(i, f)| match f {
            FormDef::Group { .. } | FormDef::Mask { .. } | FormDef::Flat(_) => reserved[i],
            FormDef::Imported(k) => imported[*k],
        })
        .collect()
}

pub(super) struct FlatForms<'a> {
    pub(super) jobs: &'a [flatten::FlatJob],
    pub(super) tiles: &'a [Vec<flatten::TileImage>],
    pub(super) rasters: &'a [TileRefs],
    pub(super) extra_ink_state: Option<usize>,
}

pub(super) fn write_forms(
    pdf: &mut Pdf,
    forms: &[FormDef],
    form_data: &[Vec<u8>],
    refs: &RefTables<'_>,
    flat: FlatForms<'_>,
) {
    for (i, f) in forms.iter().enumerate() {
        match f {
            FormDef::Group { used, bbox, .. } | FormDef::Mask { used, bbox, .. } => {
                let mut x = pdf.form_xobject(refs.forms[i], &form_data[i]);
                x.filter(Filter::FlateDecode);
                x.bbox(pdf_writer::Rect::new(bbox.left as f32, bbox.top as f32, bbox.right as f32, bbox.bottom as f32));
                {
                    let mut g = x.group();
                    g.transparency();
                    if let FormDef::Group { group, .. } = f {
                        g.isolated(group.isolated);
                        g.knockout(group.knockout);
                        g.color_space().device_cmyk();
                    } else {
                        g.color_space().device_gray();
                    }
                }
                write_resources(x.resources(), used, refs);
            }
            FormDef::Flat(k) => {
                let b = flat.jobs[*k].cluster.bbox;
                let mut x = pdf.form_xobject(refs.forms[i], &form_data[i]);
                x.filter(Filter::FlateDecode);
                x.bbox(pdf_writer::Rect::new((b.x0 - 2.0) as f32, (b.y0 - 2.0) as f32, (b.x1 + 2.0) as f32, (b.y1 + 2.0) as f32));
                let mut res = x.resources();
                if let Some(gs) = flat.extra_ink_state.filter(|_| flat.tiles[*k].iter().any(|t| t.layers.len() > 1)) {
                    res.ext_g_states().pair(Name(b"Inks"), refs.gs[gs]);
                }
                let mut xo = res.x_objects();
                for (name, r) in &flat.rasters[*k] {
                    xo.pair(Name(name.as_bytes()), *r);
                }
            }
            FormDef::Imported(_) => {}
        }
    }
}
