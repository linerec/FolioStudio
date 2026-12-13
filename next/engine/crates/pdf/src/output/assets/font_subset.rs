//! Writes the five PDF objects for one embedded font subset.

use super::Refs;
use crate::{fonts::Subset, images};
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Filter, Name, Pdf, Ref, Str};

pub(super) fn write_font_subset(pdf: &mut Pdf, refs: &mut Refs, subset: &Subset, level: u32) -> Ref {
    let type0 = refs.next();
    let cid = refs.next();
    let descriptor = refs.next();
    let file = refs.next();
    let to_unicode = refs.next();
    let base = format!("{}+{}", subset.tag, subset.postscript);
    {
        let mut font = pdf.type0_font(type0);
        font.base_font(Name(base.as_bytes()));
        font.encoding_predefined(Name(b"Identity-H"));
        font.descendant_font(cid);
        font.to_unicode(to_unicode);
    }
    {
        let mut descendant = pdf.cid_font(cid);
        descendant.subtype(if subset.cff { CidFontType::Type0 } else { CidFontType::Type2 });
        descendant.base_font(Name(base.as_bytes()));
        descendant.system_info(SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"Identity"), supplement: 0 });
        descendant.font_descriptor(descriptor);
        descendant.default_width(0.0);
        descendant.widths().consecutive(0, subset.widths.iter().copied());
        if !subset.cff {
            descendant.cid_to_gid_map_predefined(Name(b"Identity"));
        }
    }
    {
        let mut description = pdf.font_descriptor(descriptor);
        description.name(Name(base.as_bytes()));
        description.flags(FontFlags::from_bits_truncate(subset.flags));
        description.bbox(pdf_writer::Rect::new(subset.bbox[0], subset.bbox[1], subset.bbox[2], subset.bbox[3]));
        description.italic_angle(subset.italic_angle);
        description.ascent(subset.ascent);
        description.descent(subset.descent);
        description.cap_height(subset.cap_height);
        description.stem_v(subset.stem_v);
        if subset.cff {
            description.font_file3(file);
        } else {
            description.font_file2(file);
        }
    }
    let data = images::flate(&subset.data, 9.min(level + 3));
    {
        let mut stream = pdf.stream(file, &data);
        stream.filter(Filter::FlateDecode);
        if subset.cff {
            stream.pair(Name(b"Subtype"), Name(b"CIDFontType0C"));
        } else {
            stream.pair(Name(b"Length1"), subset.data.len() as i32);
        }
    }
    let mut cmap = UnicodeCmap::new(Name(b"Custom"), SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"UCS"), supplement: 0 });
    for (gid, text) in subset.unicode.iter().enumerate() {
        if !text.is_empty() {
            cmap.pair_with_multiple(gid as u16, text.chars());
        }
    }
    let cmap_data = images::flate(&cmap.finish().into_vec(), level);
    pdf.cmap(to_unicode, &cmap_data).filter(Filter::FlateDecode);
    type0
}
