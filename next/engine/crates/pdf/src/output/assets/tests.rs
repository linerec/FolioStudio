use super::{write_fonts, Refs};
use crate::colors::Resolver;
use crate::fonts::{FontRegistry, Subset};
use crate::graphics::Graphics;
use crate::registry::Registry;
use folio_model::{Document, layout::DocumentLayout};
use folio_text::FontStore;
use pdf_writer::{Pdf, Ref};
use std::collections::HashMap;

#[test]
fn image_soft_mask_and_stencil_keep_their_own_samples_and_dimensions() {
    use super::{ImageColorRefs, write_images};
    use crate::images::{Encoded, Filter, ImgSpace, flate};

    let store = FontStore::empty();
    let fonts = FontRegistry::prepare(&DocumentLayout::default(), &store, []);
    let doc = Document::default();
    let mut reg = Registry::new(Resolver::new(&doc), fonts, Graphics::new(None, &store, Default::default()));
    let image = || Encoded {
        width: 3,
        height: 2,
        bpc: 8,
        space: ImgSpace::Gray,
        filter: Filter::Flate,
        data: flate(&[80; 6], 6),
        decode: None,
        smask: None,
        mask: None,
        note: String::new(),
    };
    let alpha = [0, 12, 127, 128, 240, 255];
    let packed = [0x55, 0x80];
    let mut encoded = [
        Ok(Encoded { smask: Some(flate(&alpha, 1)), ..image() }),
        Ok(Encoded { mask: Some((9, 1, flate(&packed, 1))), ..image() }),
    ];
    let mut pdf = Pdf::new();
    let colors = ImageColorRefs {
        gray_black: None,
        cs_refs: &[],
        rgb_cs_ref: None,
        oi_profile_ref: Ref::new(10),
        image_profile_refs: &HashMap::new(),
    };
    let written = write_images(&mut pdf, &mut Refs(0), &mut reg, &mut encoded, colors, 9);
    assert_eq!(written.alpha, [true, false]);
    let doc = lopdf::Document::load_mem(&pdf.finish()).unwrap();
    let mask_of = |index: usize, key: &[u8]| {
        let image_id = (written.refs[index].unwrap().get() as u32, 0);
        let image = doc.get_object(image_id).unwrap().as_stream().unwrap();
        let target = image.dict.get(key).unwrap().as_reference().unwrap();
        doc.get_object(target).unwrap().as_stream().unwrap()
    };
    let soft = mask_of(0, b"SMask");
    let stencil = mask_of(1, b"Mask");
    for (stream, width, height, bits, samples) in [
        (soft, 3, 2, 8, alpha.as_slice()),
        (stencil, 9, 1, 1, packed.as_slice()),
    ] {
        assert_eq!(stream.dict.get(b"Width").unwrap().as_i64().unwrap(), width);
        assert_eq!(stream.dict.get(b"Height").unwrap().as_i64().unwrap(), height);
        assert_eq!(stream.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(), bits);
        assert_eq!(stream.dict.get(b"Filter").unwrap().as_name().unwrap(), b"FlateDecode");
        assert_eq!(stream.content, flate(samples, 1));
        assert_eq!(stream.decompressed_content().unwrap(), samples);
    }
    assert_eq!(soft.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceGray");
    assert!(!soft.dict.has(b"ImageMask"));
    assert!(stencil.dict.get(b"ImageMask").unwrap().as_bool().unwrap());
    assert!(!stencil.dict.has(b"ColorSpace"));
}

fn subset(name: &str) -> Subset {
    Subset {
        postscript: name.into(),
        file: format!("{name}.ttf"),
        data: vec![0],
        cff: false,
        widths: vec![500.0],
        unicode: vec![String::new()],
        bbox: [0.0; 4],
        ascent: 0.0,
        descent: 0.0,
        cap_height: 0.0,
        italic_angle: 0.0,
        flags: 4,
        stem_v: 0.0,
        tag: "ABCDEF".into(),
    }
}

#[test]
fn failed_subset_preserves_later_font_resources_and_report_order() {
    let dirs: Vec<_> = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == folio_text::FontSource::System).collect();
    let store = FontStore::from_dirs(&dirs);
    let failed = store.latin_fallback().expect("system font for Latin letters");
    let failed_name = &store.face_info(failed).unwrap().postscript;
    let first = failed + 4;
    let last = failed + 9;
    let mut fonts = FontRegistry::prepare(&DocumentLayout::default(), &store, [(first, 0), (last, 0)]);
    fonts.mark_drawn(last, 2);
    let doc = Document::default();
    let mut reg = Registry::new(Resolver::new(&doc), fonts, Graphics::new(None, &store, Default::default()));
    let subsets = [
        (first, Ok(subset("First"))),
        (failed, Err("missing file".into())),
        (last, Ok(subset("Last"))),
    ];
    let (resources, embedded) = write_fonts(
        &mut Pdf::new(), &mut Refs(0), &mut reg, &store, &subsets, 6,
    );

    assert_eq!(resources, HashMap::from([(first, Ref::new(1)), (last, Ref::new(6))]));
    let report: Vec<_> = embedded.iter().map(|font| (font.postscript.as_str(), font.notdef)).collect();
    assert_eq!(report, [("First", 0), ("Last", 2)]);
    let warnings: Vec<_> = reg.warn.map.values().map(|warning| warning.message.as_str()).collect();
    let failure = format!("font {failed_name} could not be embedded (missing file); its text is missing");
    assert_eq!(warnings, ["2 glyphs missing from Last drawn as .notdef", failure.as_str()]);
}

#[test]
fn truetype_and_cff_write_their_own_cid_font_and_file_types() {
    let store = FontStore::empty();
    let fonts = FontRegistry::prepare(&DocumentLayout::default(), &store, []);
    let doc = Document::default();
    let mut reg = Registry::new(Resolver::new(&doc), fonts, Graphics::new(None, &store, Default::default()));
    let subsets = [
        (12, Ok(subset("TrueType"))),
        (20, Ok(Subset { cff: true, ..subset("CFF") })),
    ];
    let mut pdf = Pdf::new();
    let (resources, embedded) = write_fonts(&mut pdf, &mut Refs(0), &mut reg, &store, &subsets, 6);
    assert_eq!(resources, HashMap::from([(12, Ref::new(1)), (20, Ref::new(6))]));
    assert_eq!(embedded[0].format, "CIDFontType2");
    assert_eq!(embedded[1].format, "CIDFontType0C");

    let pdf = lopdf::Document::load_mem(&pdf.finish()).unwrap();
    for (root, cff) in [(1, false), (6, true)] {
        let type0 = pdf.get_dictionary((root, 0)).unwrap();
        assert_eq!(type0.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
        let children = type0.get(b"DescendantFonts").unwrap().as_array().unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].as_reference().unwrap(), (root + 1, 0));
        assert_eq!(type0.get(b"ToUnicode").unwrap().as_reference().unwrap(), (root + 4, 0));

        let cid = pdf.get_dictionary((root + 1, 0)).unwrap();
        assert_eq!(cid.get(b"FontDescriptor").unwrap().as_reference().unwrap(), (root + 2, 0));
        let descriptor = pdf.get_dictionary((root + 2, 0)).unwrap();
        let file_id = (root + 3, 0);
        let file = pdf.get_object(file_id).unwrap().as_stream().unwrap();
        if cff {
            assert_eq!(cid.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType0");
            assert!(!cid.has(b"CIDToGIDMap"));
            assert_eq!(descriptor.get(b"FontFile3").unwrap().as_reference().unwrap(), file_id);
            assert!(!descriptor.has(b"FontFile2"));
            assert_eq!(file.dict.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType0C");
            assert!(!file.dict.has(b"Length1"));
        } else {
            assert_eq!(cid.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType2");
            assert_eq!(cid.get(b"CIDToGIDMap").unwrap().as_name().unwrap(), b"Identity");
            assert_eq!(descriptor.get(b"FontFile2").unwrap().as_reference().unwrap(), file_id);
            assert!(!descriptor.has(b"FontFile3"));
            assert_eq!(file.dict.get(b"Length1").unwrap().as_i64().unwrap(), 1);
            assert!(!file.dict.has(b"Subtype"));
        }
    }
}
