//! Embedded font subsets: every face the layout used becomes a Type0 font with Identity-H
//! encoding. CFF outlines are embedded as CIDFontType0C (the subset's bare CFF table),
//! TrueType outlines as CIDFontType2 with an identity CIDToGIDMap; variable fonts are
//! instanced at the face's coordinates (CFF2 instances become TrueType). Codes are the
//! subset's glyph ids, so glyphs are placed exactly as `folio-text` laid them out. ToUnicode
//! comes from the font's own cmap, reversed, extended through GSUB ligatures and single
//! substitutions.

use folio_model::layout::{DocumentLayout, FontId};
use folio_text::{Faces, FontStore};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use subsetter::GlyphRemapper;

mod extraction;
#[cfg(test)]
mod tests;
mod unicode;

pub struct FontEntry {
    pub font: FontId,
    pub remap: GlyphRemapper,
    /// Advance width per original glyph, 1/1000 em.
    pub widths: HashMap<u16, f32>,
    /// Glyphs (original ids) in subset order (index = new id).
    pub order: Vec<u16>,
    /// The reason embedding is unavailable, from preparation or a failed subset.
    pub why_not: Option<String>,
    pub drawn: bool,
    pub notdef_drawn: usize,
    /// Characters the layout showed with each glyph (lines whose glyphs and characters pair
    /// one to one): the ToUnicode text when the font's own tables disagree or are silent.
    pub observed: HashMap<u16, HashMap<char, u32>>,
    /// The subsetted font file, made before any content is written (see [`FontRegistry::subset_file`]).
    pub file: Option<Vec<u8>>,
}

impl FontEntry {
    pub(super) fn is_embeddable(&self) -> bool {
        self.why_not.is_none()
    }
}

pub struct FontRegistry {
    /// Faces loaded when this export prepared its glyphs, shared by its font workers.
    faces: Faces,
    pub entries: BTreeMap<FontId, FontEntry>,
    /// The space glyph of each font (written where the layout leaves word gaps, so text
    /// extracts with its spaces; it has no outline).
    space: HashMap<FontId, u16>,
}

fn used_glyphs(
    layout: &DocumentLayout,
    extra: impl IntoIterator<Item = (FontId, u16)>,
) -> BTreeMap<FontId, BTreeSet<u16>> {
    let frames = layout.frames.values().chain(layout.page_frames.iter().map(|p| &p.frame));
    let placed = frames
        .flat_map(|frame| &frame.lines)
        .flat_map(|line| &line.glyphs)
        .map(|g| (g.font, g.glyph));
    let mut used = BTreeMap::<_, BTreeSet<_>>::new();
    for (font, glyph) in placed.chain(extra) {
        used.entry(font).or_default().insert(glyph);
    }
    used
}

fn widths_and_embedding_restriction(
    face: Option<&ttf_parser::Face<'_>>,
    order: &[u16],
) -> (HashMap<u16, f32>, Option<String>) {
    let Some(face) = face else {
        return (HashMap::new(), Some("no font file (synthetic stand-in)".into()));
    };
    let upem = f32::from(face.units_per_em().max(1));
    let widths = order.iter()
        .map(|&glyph| {
            let advance = face.glyph_hor_advance(ttf_parser::GlyphId(glyph)).unwrap_or(0);
            (glyph, f32::from(advance) * 1000.0 / upem)
        })
        .collect();
    let restriction = (face.permissions() == Some(ttf_parser::Permissions::Restricted))
        .then(|| "the font's licence forbids embedding (OS/2 fsType restricted)".into());
    (widths, restriction)
}

impl FontRegistry {
    /// Builds the subsets' glyph numbering from every glyph the layout placed, so content
    /// streams can be written in any order and the output stays deterministic.
    pub fn prepare(layout: &DocumentLayout, store: &FontStore, extra: impl IntoIterator<Item = (FontId, u16)>) -> FontRegistry {
        let used = used_glyphs(layout, extra);
        let faces = store.snapshot();
        let mut space = HashMap::new();
        let mut entries = BTreeMap::new();
        for (font, mut glyphs) in used {
            let face = faces.get(font).and_then(|f| f.ttf());
            if let Some(sp) = face.as_ref().and_then(|f| f.glyph_index(' ')) {
                glyphs.insert(sp.0);
                space.insert(font, sp.0);
            }
            let mut order = vec![0];
            order.extend(glyphs.into_iter().filter(|&g| g != 0));
            let remap = GlyphRemapper::new_from_glyphs(&order);
            let (widths, why_not) = widths_and_embedding_restriction(face.as_ref(), &order);
            entries.insert(font, FontEntry {
                font, remap, widths, order, why_not,
                drawn: false, notdef_drawn: 0, observed: HashMap::new(), file: None,
            });
        }
        FontRegistry { entries, space, faces }
    }

    /// Code and width of the font's space glyph.
    pub fn space(&self, font: FontId) -> Option<(u16, f32)> {
        self.glyph(font, *self.space.get(&font)?)
    }

    /// Code (new glyph id) and width of a glyph, when the font can be embedded.
    pub fn glyph(&self, font: FontId, glyph: u16) -> Option<(u16, f32)> {
        let e = self.entries.get(&font)?;
        if !e.is_embeddable() {
            return None;
        }
        Some((e.remap.get(glyph)?, e.widths.get(&glyph).copied().unwrap_or(0.0)))
    }

    /// Records each font's subset before content is written. A failed subset makes that
    /// font unavailable so its glyphs are reported as not drawn.
    pub fn take_files(&mut self, files: impl IntoIterator<Item = (FontId, Result<Vec<u8>, String>)>) {
        for (id, f) in files {
            let e = self.entries.get_mut(&id).expect("font entry");
            match f {
                Ok(bytes) => e.file = Some(bytes),
                Err(why) => e.why_not = Some(format!("the font could not be embedded ({why})")),
            }
        }
    }

    /// Fonts with data to embed, in id order.
    pub fn embeddable(&self) -> Vec<FontId> {
        self.entries.values().filter(|e| e.is_embeddable()).map(|e| e.font).collect()
    }

    pub fn observe(&mut self, font: FontId, glyph: u16, ch: char) {
        if let Some(e) = self.entries.get_mut(&font) {
            *e.observed.entry(glyph).or_default().entry(ch).or_default() += 1;
        }
    }

    pub fn mark_drawn(&mut self, font: FontId, notdef: usize) {
        if let Some(e) = self.entries.get_mut(&font) {
            e.drawn = true;
            e.notdef_drawn += notdef;
        }
    }
}

/// A final subset or its error, paired with the font that requested it.
pub(super) type SubsetResult = (FontId, Result<Subset, String>);

/// A subset ready to write.
pub struct Subset {
    pub postscript: String,
    pub file: String,
    /// The bytes for FontFile2 (TrueType) or FontFile3 (bare CFF).
    pub data: Vec<u8>,
    pub cff: bool,
    pub widths: Vec<f32>,
    /// Unicode text per new glyph id (may be empty).
    pub unicode: Vec<String>,
    pub bbox: [f32; 4],
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub italic_angle: f32,
    pub flags: u32,
    pub stem_v: f32,
    pub tag: String,
}

/// PDF embeds the raw CFF table when present, otherwise the whole subset.
pub(super) fn embedded_program(subset: &[u8]) -> (bool, &[u8]) {
    match table(subset, b"CFF ") {
        Some(cff) => (true, cff),
        None => (false, subset),
    }
}

fn table<'a>(otf: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let n = u16::from_be_bytes([*otf.get(4)?, *otf.get(5)?]) as usize;
    for i in 0..n {
        let rec = otf.get(12 + 16 * i..12 + 16 * i + 16)?;
        if &rec[0..4] == tag {
            let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
            let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
            return otf.get(off..off.checked_add(len)?);
        }
    }
    None
}

/// Six capital letters derived from the ordered original glyph IDs and the font ID.
fn subset_tag(font: FontId, glyph_order: &[u16]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &glyph in glyph_order {
        hash = (hash ^ u64::from(glyph)).wrapping_mul(0x0100_0000_01b3);
    }
    hash ^= u64::from(font);
    (0..6)
        .map(|i| char::from(b'A' + ((hash >> (i * 5)) % 26) as u8))
        .collect()
}

fn sanitize_ps(source: &str) -> String {
    let name: String = source.chars()
        .filter(|c| c.is_ascii_graphic() && !"[](){}<>/%#".contains(*c))
        .take(100)
        .collect();
    if name.is_empty() { "Font".into() } else { name }
}

impl FontRegistry {
    /// The subsetted font file of one font (run on a worker thread).
    pub fn subset_file(&self, font: FontId, store: &FontStore) -> Result<Vec<u8>, String> {
        let face = self.faces.get(font).ok_or("font not loaded")?;
        let entry = &self.entries[&font];
        let data = face.bytes().ok_or("no font data")?;
        let info = store.face_info(font).ok_or("no face info")?;
        let ttf = face.ttf().ok_or("font does not parse")?;
        let coords: Vec<(subsetter::Tag, f32)> = info.coords.iter().map(|(t, v)| (subsetter::Tag::new(t), *v)).collect();
        // CFF2 (variable CFF) outlines have no PDF 1.6 embedding; the variations path instances
        // them (at the default coordinates when none are set) and converts them to TrueType.
        if coords.is_empty() && ttf.tables().cff2.is_none() {
            subsetter::subset(data, info.index, &entry.remap)
        } else {
            subsetter::subset_with_variations(data, info.index, &coords, &entry.remap)
        }
        .map_err(|e| format!("subsetting failed: {e}"))
    }

    /// Font objects' data of one font whose file [`FontRegistry::take_files`] holds (run on a
    /// worker thread, after the content recorded what text each glyph showed).
    pub fn build_subset(&self, font: FontId, store: &FontStore) -> Result<Subset, String> {
        let face = self.faces.get(font).ok_or("font not loaded")?;
        let entry = &self.entries[&font];
        let info = store.face_info(font).ok_or("no face info")?;
        let ttf = face.ttf().ok_or("font does not parse")?;
        let sub = entry.file.as_deref().ok_or("font was not subset")?;
        let (cff, file_data) = embedded_program(sub);
        let upem = f32::from(ttf.units_per_em().max(1));
        let s = |v: i16| f32::from(v) * 1000.0 / upem;
        let bb = ttf.global_bounding_box();
        let unicode = extraction::subset_text(&ttf, entry);
        // InDesign's PDF/X W entries use integer thousandths (wrap-box,
        // style-ligatures-22). Keep layout/kerning widths precise, but serialize the
        // same integer advances: Ghostscript honors fractional W while MuPDF rounds
        // it, otherwise a text-position probe can hide different printed advances.
        let widths: Vec<f32> = entry.order.iter().map(|g| entry.widths.get(g).copied().unwrap_or(0.0).round()).collect();
        let italic = ttf.is_italic() || ttf.italic_angle() != 0.0;
        let mut flags = 4; // symbolic: glyphs addressed by CID, not a standard encoding
        if ttf.is_monospaced() {
            flags |= 1;
        }
        if italic {
            flags |= 64;
        }
        let postscript = if info.postscript.is_empty() {
            sanitize_ps(&format!("{}-{}", info.family, info.style))
        } else {
            sanitize_ps(&info.postscript)
        };
        let weight = ttf.weight().to_number() as f32;
        Ok(Subset {
            postscript,
            file: info.path.display().to_string(),
            data: file_data.to_vec(),
            cff,
            widths,
            unicode,
            bbox: [s(bb.x_min), s(bb.y_min), s(bb.x_max), s(bb.y_max)],
            ascent: s(ttf.ascender()),
            descent: s(ttf.descender()),
            cap_height: ttf.capital_height().map(s).unwrap_or(s(ttf.ascender()) * 0.7),
            italic_angle: ttf.italic_angle(),
            flags,
            stem_v: 10.0 + 220.0 * ((weight - 50.0) / 900.0).clamp(0.0, 1.0),
            tag: subset_tag(font, &entry.order),
        })
    }
}
