//! Writes font subsets and image objects, including their masks and profiles.

use super::Refs;
use super::color_spaces::{ImageProfile, write_icc_profile};
use crate::registry::Registry;
use crate::{colors, fonts, images, EmbeddedFont};
use folio_text::FontStore;
use pdf_writer::{Filter, Name, Pdf, Ref};
use std::collections::{BTreeMap, HashMap};

mod font_subset;
#[cfg(test)]
mod tests;

pub(super) fn write_fonts(
    pdf: &mut Pdf,
    refs: &mut Refs,
    reg: &mut Registry<'_>,
    fonts: &FontStore,
    subsets: &[fonts::SubsetResult],
    level: u32,
) -> (HashMap<u32, Ref>, Vec<EmbeddedFont>) {
    let mut font_refs: HashMap<u32, Ref> = HashMap::new();
    let mut fonts_embedded = Vec::new();
    for (fid, sub) in subsets {
        match sub {
            Ok(subset) => {
                let type0 = font_subset::write_font_subset(pdf, refs, subset, level);
                font_refs.insert(*fid, type0);
                let notdef = reg.fonts.entries.get(fid).map_or(0, |e| e.notdef_drawn);
                if notdef > 0 {
                    reg.warn.add("font", format!("{} glyphs missing from {} drawn as .notdef", notdef, subset.postscript), None, None);
                }
                fonts_embedded.push(EmbeddedFont {
                    postscript: subset.postscript.clone(),
                    file: subset.file.clone(),
                    format: if subset.cff { "CIDFontType0C".into() } else { "CIDFontType2".into() },
                    glyphs: subset.widths.len(),
                    bytes: subset.data.len(),
                    notdef,
                });
            }
            Err(e) => {
                let name = fonts.face_info(*fid).map(|f| f.postscript.clone()).unwrap_or_default();
                reg.warn.add("font", format!("font {name} could not be embedded ({e}); its text is missing"), None, None);
            }
        }
    }
    (font_refs, fonts_embedded)
}

pub(super) struct ImageColorRefs<'a> {
    pub(super) gray_black: Option<usize>,
    pub(super) cs_refs: &'a [Ref],
    pub(super) rgb_cs_ref: Option<Ref>,
    pub(super) oi_profile_ref: Ref,
    pub(super) image_profile_refs: &'a HashMap<u64, ImageProfile>,
}

pub(super) struct WrittenImages {
    pub(super) refs: Vec<Option<Ref>>,
    pub(super) alpha: Vec<bool>,
    pub(super) counts: BTreeMap<String, usize>,
}

pub(super) fn write_gray_mask(pdf: &mut Pdf, reference: Ref, width: i32, height: i32, compressed: &[u8]) {
    let mut image = pdf.image_xobject(reference, compressed);
    image.width(width);
    image.height(height);
    image.color_space().device_gray();
    image.bits_per_component(8);
    image.filter(Filter::FlateDecode);
}

pub(super) fn write_images(
    pdf: &mut Pdf,
    refs: &mut Refs,
    reg: &mut Registry<'_>,
    encoded: &mut [Result<images::Encoded, String>],
    colors: ImageColorRefs<'_>,
    level: u32,
) -> WrittenImages {
    let ImageColorRefs { gray_black, cs_refs, rgb_cs_ref, oi_profile_ref, image_profile_refs } = colors;
    let mut images_written: BTreeMap<String, usize> = BTreeMap::new();
    let mut image_refs: Vec<Option<Ref>> = Vec::new();
    let mut image_alpha: Vec<bool> = Vec::new();
    for (i, e) in encoded.iter_mut().enumerate() {
        match e {
            Ok(img) => {
                let r = refs.next();
                let mask_data = img.mask.take();
                let smask_data = img.smask.take();
                let smask = smask_data.as_ref().map(|_| refs.next());
                let mask = mask_data.as_ref().map(|_| refs.next());
                {
                    let data = std::mem::take(&mut img.data);
                    let mut x = pdf.image_xobject(r, &data);
                    x.width(img.width as i32);
                    x.height(img.height as i32);
                    if matches!(img.space, images::ImgSpace::Rgb(_))
                        && let Some(c) = &reg.graphics.images[i].color {
                        x.intent(crate::image_color::pdf_intent(&c.intent));
                    }
                    match &img.space {
                        images::ImgSpace::Gray => match gray_black {
                            Some(cs) => {
                                x.pair(Name(b"ColorSpace"), cs_refs[cs]);
                            }
                            None => {
                                x.color_space().device_gray();
                            }
                        },
                        images::ImgSpace::Cmyk => {
                            x.color_space().device_cmyk();
                        }
                        images::ImgSpace::Rgb(Some(p)) => {
                            x.color_space().icc_based(image_profile_refs[&colors::fnv(p)].reference);
                        }
                        images::ImgSpace::Rgb(None) => {
                            x.pair(Name(b"ColorSpace"), rgb_cs_ref.unwrap_or(oi_profile_ref));
                        }
                        images::ImgSpace::Mask => {
                            x.image_mask(true);
                        }
                    }
                    x.bits_per_component(img.bpc as i32);
                    x.filter(match img.filter {
                        images::Filter::Dct => Filter::DctDecode,
                        images::Filter::Flate => Filter::FlateDecode,
                    });
                    if let Some(d) = &img.decode {
                        x.decode(d.iter().copied());
                    } else if gray_black.is_some() && matches!(img.space, images::ImgSpace::Gray) {
                        x.decode([1.0, 0.0]);
                    }
                    if let Some(m) = smask {
                        x.s_mask(m);
                    }
                    if let Some(m) = mask {
                        x.pair(Name(b"Mask"), m);
                    }
                }
                if let (Some(m), Some((mw, mh, data))) = (mask, mask_data) {
                    let mut x = pdf.image_xobject(m, &data);
                    x.width(mw as i32);
                    x.height(mh as i32);
                    x.image_mask(true);
                    x.bits_per_component(1);
                    x.filter(Filter::FlateDecode);
                }
                if let (Some(m), Some(data)) = (smask, smask_data) {
                    write_gray_mask(pdf, m, img.width as i32, img.height as i32, &data);
                }
                image_refs.push(Some(r));
                image_alpha.push(smask.is_some());
                reg.counts.images += 1;
                *images_written.entry(img.note.clone()).or_default() += 1;
            }
            Err(err) => {
                let job = &reg.graphics.images[i];
                reg.warn.add("image", format!("image could not be written ({err}); not printed"), None, job.owners.first().map(String::as_str));
                // The content stream still draws this image: keep the reference valid with a 1 x 1 stencil whose only sample is 1,
                // which paints nothing (without it the page names an XObject the resources do not have, ISO 32000-1 7.8.3).
                let r = refs.next();
                {
                    let mut x = pdf.image_xobject(r, &[0x80]);
                    x.width(1);
                    x.height(1);
                    x.image_mask(true);
                    x.bits_per_component(1);
                }
                image_refs.push(Some(r));
                image_alpha.push(false);
            }
        }
    }
    for profile in image_profile_refs.values() {
        if let Ok(images::Encoded { space: images::ImgSpace::Rgb(Some(bytes)), .. }) = &encoded[profile.first_image] {
            write_icc_profile(pdf, profile.reference, bytes, 3, level);
        }
    }
    WrittenImages { refs: image_refs, alpha: image_alpha, counts: images_written }
}
