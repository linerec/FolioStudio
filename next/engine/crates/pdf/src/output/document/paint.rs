//! Writes graphics states and the shadings referenced by gradient patterns.

use super::super::{Refs, blend, write_ramp};
use crate::registry::{GsDef, PatternDef, ShadingDef, ShadingSpace};
use pdf_writer::writers::ExtGraphicsState;
use pdf_writer::{Name, Pdf, Ref};

/// Sets the stroking and non-stroking constant alpha (given in thousandths) and the blend mode
/// that the blend and effect-mask states share.
fn set_alpha_and_blend(e: &mut ExtGraphicsState<'_>, alpha: u32, mode: folio_model::BlendMode) {
    let a = alpha as f32 / 1000.0;
    e.stroking_alpha(a);
    e.non_stroking_alpha(a);
    e.blend_mode(blend(mode));
}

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
            GsDef::Blend { alpha, mode } => set_alpha_and_blend(&mut e, *alpha, *mode),
            GsDef::Mask { form, alpha, mode } => {
                set_alpha_and_blend(&mut e, *alpha, *mode);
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

#[cfg(test)]
mod tests {
    use super::*;
    use folio_model::BlendMode;
    use lopdf::{Document, Object};

    fn write(states: &[GsDef], mask_forms: &[Ref]) -> (Vec<Ref>, Document, Vec<u8>) {
        let mut pdf = Pdf::new();
        let refs = write_graphics_states(&mut pdf, &mut Refs(0), states, mask_forms);
        let bytes = pdf.finish();
        (refs, Document::load_mem(&bytes).unwrap(), bytes)
    }

    fn state(doc: &Document, r: Ref) -> &lopdf::Dictionary {
        doc.get_object((r.get() as u32, 0)).unwrap().as_dict().unwrap()
    }

    fn real(o: &Object) -> f32 {
        o.as_float().unwrap()
    }

    #[test]
    fn overprint_state_sets_fill_stroke_and_mode_one_without_alpha_or_blend() {
        let (refs, doc, _) = write(&[GsDef::Overprint { fill: true, stroke: false }], &[]);
        let d = state(&doc, refs[0]);
        assert!(d.get(b"op").unwrap().as_bool().unwrap());
        assert!(!d.get(b"OP").unwrap().as_bool().unwrap());
        assert_eq!(d.get(b"OPM").unwrap().as_i64().unwrap(), 1);
        for key in [&b"CA"[..], b"ca", b"BM", b"SMask"] {
            assert!(d.get(key).is_err(), "unexpected {}", String::from_utf8_lossy(key));
        }
    }

    #[test]
    fn blend_state_writes_thousandths_as_both_alphas_and_the_blend_mode() {
        let (refs, doc, _) = write(&[GsDef::Blend { alpha: 250, mode: BlendMode::Multiply }], &[]);
        let d = state(&doc, refs[0]);
        assert_eq!(real(d.get(b"CA").unwrap()), 0.25);
        assert_eq!(real(d.get(b"ca").unwrap()), 0.25);
        assert_eq!(d.get(b"BM").unwrap().as_name().unwrap(), b"Multiply");
        assert!(d.get(b"SMask").is_err());
        assert!(d.get(b"OP").is_err());
    }

    #[test]
    fn mask_state_adds_a_luminosity_soft_mask_that_points_at_the_selected_group() {
        let forms = [Ref::new(900), Ref::new(901)];
        let (refs, doc, _) = write(&[GsDef::Mask { form: 1, alpha: 1000, mode: BlendMode::Screen }], &forms);
        let d = state(&doc, refs[0]);
        assert_eq!(real(d.get(b"CA").unwrap()), 1.0);
        assert_eq!(real(d.get(b"ca").unwrap()), 1.0);
        assert_eq!(d.get(b"BM").unwrap().as_name().unwrap(), b"Screen");
        let mask = d.get(b"SMask").unwrap().as_dict().unwrap();
        assert_eq!(mask.get(b"S").unwrap().as_name().unwrap(), b"Luminosity");
        assert_eq!(mask.get(b"G").unwrap().as_reference().unwrap(), (901, 0));
    }

    #[test]
    fn states_get_consecutive_references_in_input_order() {
        let states = [
            GsDef::Blend { alpha: 0, mode: BlendMode::Normal },
            GsDef::Overprint { fill: false, stroke: true },
            GsDef::Blend { alpha: 999, mode: BlendMode::Luminosity },
        ];
        let (refs, doc, _) = write(&states, &[]);
        assert_eq!(refs.iter().map(|r| r.get()).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(real(state(&doc, refs[0]).get(b"ca").unwrap()), 0.0);
        assert_eq!(real(state(&doc, refs[2]).get(b"ca").unwrap()), 0.999);
        assert_eq!(state(&doc, refs[2]).get(b"BM").unwrap().as_name().unwrap(), b"Luminosity");
    }

    #[test]
    fn graphics_state_bytes_are_stable_for_every_variant() {
        let forms = [Ref::new(50)];
        let states = [
            GsDef::Overprint { fill: true, stroke: true },
            GsDef::Blend { alpha: 500, mode: BlendMode::Overlay },
            GsDef::Mask { form: 0, alpha: 750, mode: BlendMode::Normal },
        ];
        let (_, _, bytes) = write(&states, &forms);
        let text = String::from_utf8_lossy(&bytes);
        let objects = &text[text.find("1 0 obj").unwrap()..text.find("xref").unwrap()];
        let expected = [
            "1 0 obj\n<<\n  /Type /ExtGState\n  /OP true\n  /op true\n  /OPM 1\n>>\nendobj\n\n",
            "2 0 obj\n<<\n  /Type /ExtGState\n  /CA 0.5\n  /ca 0.5\n  /BM /Overlay\n>>\nendobj\n\n",
            "3 0 obj\n<<\n  /Type /ExtGState\n  /CA 0.75\n  /ca 0.75\n  /BM /Normal\n  /SMask <<\n    /Type /Mask\n    /S /Luminosity\n    /G 50 0 R\n  >>\n>>\nendobj\n\n",
        ]
        .concat();
        assert_eq!(objects, expected);
    }

    fn stop(location: f32, values: &[f32]) -> crate::registry::RampStop {
        crate::registry::RampStop { location, curve: folio_color::GradientCurve::new(50.0), values: values.to_vec() }
    }

    fn two_stops() -> Vec<crate::registry::RampStop> {
        vec![stop(0.0, &[0.0, 0.0, 0.0, 0.0]), stop(1.0, &[0.0, 0.0, 0.0, 1.0])]
    }

    #[test]
    fn axial_cmyk_shading_writes_type_two_with_device_cmyk_coords_and_both_extends() {
        let def = ShadingDef { radial: false, coords: vec![0.0, 1.0, 2.0, 3.0], space: ShadingSpace::Cmyk, stops: two_stops() };
        let mut pdf = Pdf::new();
        let mut refs = Refs(0);
        let out = write_shadings(&mut pdf, &mut refs, &[def], &[]);
        let doc = Document::load_mem(&pdf.finish()).unwrap();
        let d = doc.get_object((out[0].get() as u32, 0)).unwrap().as_dict().unwrap();
        assert_eq!(d.get(b"ShadingType").unwrap().as_i64().unwrap(), 2);
        assert_eq!(d.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceCMYK");
        let coords: Vec<f32> = d.get(b"Coords").unwrap().as_array().unwrap().iter().map(real).collect();
        assert_eq!(coords, vec![0.0, 1.0, 2.0, 3.0]);
        let extend: Vec<bool> = d.get(b"Extend").unwrap().as_array().unwrap().iter().map(|o| o.as_bool().unwrap()).collect();
        assert_eq!(extend, vec![true, true]);
        // Shading references are reserved up front; each ramp function takes the next number.
        assert_eq!(out[0].get(), 1);
        assert_eq!(d.get(b"Function").unwrap().as_reference().unwrap(), (2, 0));
    }

    #[test]
    fn radial_shading_with_a_color_space_reference_points_at_that_space() {
        let spaces = [Ref::new(700), Ref::new(701)];
        let def = ShadingDef { radial: true, coords: vec![5.0, 6.0, 0.0, 5.0, 6.0, 9.0], space: ShadingSpace::Space(1), stops: two_stops() };
        let mut pdf = Pdf::new();
        let out = write_shadings(&mut pdf, &mut Refs(10), &[def], &spaces);
        let doc = Document::load_mem(&pdf.finish()).unwrap();
        let d = doc.get_object((out[0].get() as u32, 0)).unwrap().as_dict().unwrap();
        assert_eq!(d.get(b"ShadingType").unwrap().as_i64().unwrap(), 3);
        assert_eq!(d.get(b"ColorSpace").unwrap().as_reference().unwrap(), (701, 0));
        assert_eq!(d.get(b"Coords").unwrap().as_array().unwrap().len(), 6);
    }

    #[test]
    fn pattern_selects_its_shading_and_writes_the_six_matrix_values() {
        let shadings = [Ref::new(30), Ref::new(31)];
        let def = PatternDef { shading: 1, matrix: folio_model::Affine::new(1.5, 0.25, -0.5, 2.0, 10.0, 20.0) };
        let mut pdf = Pdf::new();
        let out = write_patterns(&mut pdf, &mut Refs(0), &[def], &shadings);
        let doc = Document::load_mem(&pdf.finish()).unwrap();
        let d = doc.get_object((out[0].get() as u32, 0)).unwrap().as_dict().unwrap();
        assert_eq!(d.get(b"Type").unwrap().as_name().unwrap(), b"Pattern");
        assert_eq!(d.get(b"PatternType").unwrap().as_i64().unwrap(), 2);
        assert_eq!(d.get(b"Shading").unwrap().as_reference().unwrap(), (31, 0));
        let m: Vec<f32> = d.get(b"Matrix").unwrap().as_array().unwrap().iter().map(real).collect();
        assert_eq!(m, vec![1.5, 0.25, -0.5, 2.0, 10.0, 20.0]);
    }
}
