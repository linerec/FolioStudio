//! Writes flattened plate images and the grayscale rasters used by live effects.

use super::Refs;
use crate::{effects, flatten, images};
use pdf_writer::{Filter, Name, Pdf, Ref};

pub(super) type TileRefs = Vec<(String, Ref)>;

pub(super) fn write_flat_tiles(
    pdf: &mut Pdf,
    refs: &mut Refs,
    flat_tiles: &mut [Vec<flatten::TileImage>],
    flat_cs: &[Vec<Option<usize>>],
    cs_refs: &[Ref],
) -> Vec<TileRefs> {
    let mut flat_refs = Vec::with_capacity(flat_tiles.len());
    for (k, tiles) in flat_tiles.iter_mut().enumerate() {
        let mut rasters = Vec::with_capacity(flat_cs[k].len());
        let layers = tiles.iter_mut().enumerate().flat_map(|(j, t)| {
            let (w, h) = (t.w, t.h);
            t.layers.iter_mut().enumerate().map(move |(l, layer)| (j, l, w, h, layer))
        });
        for ((j, l, w, h, layer), &cs) in layers.zip(&flat_cs[k]) {
            let r = refs.next();
            let data = std::mem::take(&mut layer.data);
            let mut x = pdf.image_xobject(r, &data);
            x.width(w as i32);
            x.height(h as i32);
            match cs {
                None => {
                    x.color_space().device_cmyk();
                }
                Some(cs) => {
                    x.pair(Name(b"ColorSpace"), cs_refs[cs]);
                }
            }
            x.bits_per_component(8);
            match layer.encoding {
                flatten::TileEncoding::Dct => {
                    x.filter(Filter::DctDecode);
                    x.decode([1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
                }
                flatten::TileEncoding::Flate => {
                    x.filter(Filter::FlateDecode);
                }
                flatten::TileEncoding::Png => {
                    x.filter(Filter::FlateDecode);
                    x.decode_parms().predictor(pdf_writer::types::Predictor::PngOptimum).colors(layer.plates.len() as i32).columns(w as i32);
                }
            }
            let name = if l == 0 { format!("R{j}") } else { format!("R{j}_{l}") };
            rasters.push((name, r));
        }
        flat_refs.push(rasters);
    }
    flat_refs
}

pub(super) fn write_effect_rasters(pdf: &mut Pdf, refs: &mut Refs, rasters: &[effects::Alpha], level: u32) -> Vec<Ref> {
    let raster_refs: Vec<Ref> = rasters.iter().map(|_| refs.next()).collect();
    for (i, a) in rasters.iter().enumerate() {
        let data = images::flate(&a.data, level);
        let mut x = pdf.image_xobject(raster_refs[i], &data);
        x.width(a.w as i32);
        x.height(a.h as i32);
        x.color_space().device_gray();
        x.bits_per_component(8);
        x.filter(Filter::FlateDecode);
    }
    raster_refs
}
