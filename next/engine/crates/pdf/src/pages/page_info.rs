//! Page information marks share the export timestamp and keep one label per output sheet.

use super::OutPage;
use crate::ExportOptions;
use crate::content::Stream;
use crate::registry::Registry;
use folio_model::layout::FontId;
use folio_text::FontStore;
use ttf_parser::{Face, GlyphId};

const FONT_SIZE: f64 = 6.0;

pub(crate) struct PageInfo {
    font: FontId,
    labels: Vec<Vec<u16>>,
    timestamp: Vec<u16>,
    timestamp_width: f64,
}

fn page_labels<'a>(document_name: &'a str, pages: &'a [OutPage<'_>]) -> impl Iterator<Item = String> + 'a {
    let name = crate::title::document_filename(document_name).unwrap_or("document");
    pages.iter().map(move |page| format!("{name}  {}", page.name))
}

fn glyph_ids(face: &Face<'_>, text: &str) -> Vec<u16> {
    text.chars().map(|c| face.glyph_index(c).unwrap_or(GlyphId(0)).0).collect()
}

impl PageInfo {
    pub(crate) fn prepare(fonts: &FontStore, opts: &ExportOptions, pages: &[OutPage<'_>], date: &str) -> Option<Self> {
        if !opts.marks.page_info {
            return None;
        }
        let font = fonts.latin_fallback()?;
        let labels = page_labels(&opts.document_name, pages)
            .map(|text| fonts.with_face(font, |face| glyph_ids(face, &text)).unwrap_or_default())
            .collect();
        let (timestamp, timestamp_width) = fonts.with_face(font, |face| {
            let text = format!("{}  {} UTC", &date[..10], &date[11..16]);
            let glyphs = glyph_ids(face, &text);
            let upem = f32::from(face.units_per_em().max(1));
            let width = glyphs.iter().map(|&glyph| {
                let advance = face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0);
                let normalized = f32::from(advance) * 1000.0 / upem;
                f64::from(normalized) / 1000.0 * FONT_SIZE
            }).sum();
            (glyphs, width)
        }).unwrap_or_default();
        Some(Self { font, labels, timestamp, timestamp_width })
    }

    pub(crate) fn subset_glyphs(&self) -> impl Iterator<Item = (FontId, u16)> + '_ {
        self.labels.iter().flatten().chain(&self.timestamp).map(|&glyph| (self.font, glyph))
    }

    pub(super) fn draw(&self, s: &mut Stream, reg: &mut Registry<'_>, sheet: usize, left: f64, right: f64, y: f64) {
        s.begin_text();
        s.font(self.font, FONT_SIZE);
        for (glyphs, x) in [(&self.labels[sheet], left), (&self.timestamp, right - self.timestamp_width)] {
            s.text_matrix([1.0, 0.0, 0.0, 1.0, x, y]);
            let mut bytes = Vec::new();
            for &glyph in glyphs {
                if let Some((code, _)) = reg.fonts.glyph(self.font, glyph) {
                    bytes.extend_from_slice(&code.to_be_bytes());
                }
            }
            s.show_positioned(&[(bytes, 0.0)]);
        }
        s.end_text();
        reg.fonts.mark_drawn(self.font, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_model::{Document, Page, Spread};

    #[test]
    fn page_label_uses_the_filename_with_a_fallback() {
        let page = Page { name: "iv".into(), ..Default::default() };
        let spread = Spread { pages: vec![page], ..Default::default() };
        let doc = Document { spreads: vec![spread], ..Default::default() };
        for (name, expected) in [("sample-folder/issue.folio", "issue.folio  iv"), ("", "document  iv")] {
            let opts = ExportOptions { document_name: name.into(), title: Some("Special issue".into()), ..Default::default() };
            let pages = super::super::plan(&doc, &opts);
            assert_eq!(page_labels(&opts.document_name, &pages).collect::<Vec<_>>(), [expected]);
        }
    }
}
