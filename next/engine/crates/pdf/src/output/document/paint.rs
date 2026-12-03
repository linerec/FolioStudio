//! Writes graphics states and the shadings referenced by gradient patterns.

use super::super::{Refs, blend, write_ramp};
use crate::registry::{GsDef, PatternDef, ShadingDef, ShadingSpace};
use pdf_writer::{Name, Pdf, Ref};

pub(super) fn write_graphics_states(pdf: &mut Pdf, refs: &mut Refs, states: &[GsDef], mask_form_refs: &[Ref]) -> Vec<Ref> {
    let gs_refs: Vec<Ref> = states.iter().map(|_| refs.next()).collect();
    for (i, g) in states.iter().enumerate() {
        let mut e = pdf.ext_graphics(gs_refs[i]);
        match g {
            GsDef::Overprint { fill, stroke } => {
                e.overprint(*stroke);
                e.overprint_fill(*fill);
                e.overprint_mode(pdf_writer::types::OverprintMode::IgnoreZeroChannel);
            }
            GsDef::Blend { alpha, mode } => {
                let a = *alpha as f32 / 1000.0;
                e.stroking_alpha(a);
                e.non_stroking_alpha(a);
                e.blend_mode(blend(*mode));
            }
            GsDef::Mask { form, alpha, mode } => {
                let a = *alpha as f32 / 1000.0;
                e.stroking_alpha(a);
                e.non_stroking_alpha(a);
                e.blend_mode(blend(*mode));
                e.soft_mask().subtype(pdf_writer::types::MaskType::Luminosity).group(mask_form_refs[*form]);
            }
        }
    }
    gs_refs
}

pub(super) fn write_shadings(pdf: &mut Pdf, refs: &mut Refs, shadings: &[ShadingDef], cs_refs: &[Ref]) -> Vec<Ref> {
    let shading_refs: Vec<Ref> = shadings.iter().map(|_| refs.next()).collect();
    for (i, sh) in shadings.iter().enumerate() {
        let func = write_ramp(pdf, refs, &sh.stops);
        let mut d = pdf.indirect(shading_refs[i]).dict();
        d.pair(Name(b"ShadingType"), if sh.radial { 3 } else { 2 });
        match &sh.space {
            ShadingSpace::Cmyk => d.pair(Name(b"ColorSpace"), Name(b"DeviceCMYK")),
            ShadingSpace::Space(cs) => d.pair(Name(b"ColorSpace"), cs_refs[*cs]),
        };
        d.insert(Name(b"Coords")).array().items(sh.coords.iter().copied());
        d.pair(Name(b"Function"), func);
        d.insert(Name(b"Extend")).array().items([true, true]);
    }
    shading_refs
}

pub(super) fn write_patterns(pdf: &mut Pdf, refs: &mut Refs, patterns: &[PatternDef], shading_refs: &[Ref]) -> Vec<Ref> {
    let pattern_refs: Vec<Ref> = patterns.iter().map(|_| refs.next()).collect();
    for (i, p) in patterns.iter().enumerate() {
        let m = &p.matrix;
        let mut d = pdf.indirect(pattern_refs[i]).dict();
        d.pair(Name(b"Type"), Name(b"Pattern"));
        d.pair(Name(b"PatternType"), 2);
        d.pair(Name(b"Shading"), shading_refs[p.shading]);
        d.insert(Name(b"Matrix")).array().items([m.a, m.b, m.c, m.d, m.tx, m.ty].map(|v| v as f32));
    }
    pattern_refs
}
