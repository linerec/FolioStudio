//! Glyph metrics, stretching and assembly from the font’s OpenType MATH table.

use super::{Boxx, Item, Layout, Seg};
use ttf_parser::GlyphId;

impl Layout<'_> {
    pub(super) fn glyph_box(&mut self, ch: char, sc: f64) -> Boxx {
        let Some((font, gid)) = self.fonts.glyph(ch) else {
            if !ch.is_whitespace() && ch != '\u{2061}' && ch != '\u{2062}' && ch != '\u{2063}' && ch != '\u{2064}' {
                self.note(format!("no glyph for U+{:04X}", ch as u32));
            }
            let w = match ch {
                '\u{2009}' => 3.0 / 18.0,
                '\u{2003}' => 1.0,
                '\u{2002}' => 0.5,
                '\u{205F}' => 4.0 / 18.0,
                '\u{2061}' | '\u{2062}' | '\u{2063}' | '\u{2064}' => 0.0,
                c if c.is_whitespace() => 0.25,
                _ => 0.5,
            };
            return Boxx::blank(w * sc, 0.0, 0.0);
        };
        self.glyph_gid(font, gid, sc, sc)
    }

    fn glyph_gid(&self, font: usize, gid: GlyphId, sx: f64, sy: f64) -> Boxx {
        let f = self.fonts.list[font];
        let (h, d) = f.bbox(gid).map_or((0.0, 0.0), |b| (b[3].max(0.0) * sy, (-b[1]).max(0.0) * sy));
        let w = f.advance(gid) * sx;
        let ital = if font == 0 { f.italic_correction(gid) * sx } else { 0.0 };
        let accent = if font == 0 { f.top_accent(gid).map(|a| a * sx) } else { None };
        Boxx { w, h, d, items: vec![Item::Glyph { font, gid: gid.0, x: 0.0, y: 0.0, sx, sy }], ital, accent }
    }

    pub(super) fn text_box(&mut self, text: &str, sc: f64, map: impl Fn(char) -> char) -> Boxx {
        let mut out = Boxx::default();
        for ch in text.chars() {
            let b = self.glyph_box(map(ch), sc);
            out.put(&b, out.w, 0.0);
            out.w += b.w;
            out.h = out.h.max(b.h);
            out.d = out.d.max(b.d);
            out.ital = b.ital;
            out.accent = b.accent.map(|a| out.w - b.w + a);
        }
        out
    }

    // ---- stretching ----

    /// A delimiter or operator glyph for `ch` stretched to `target` em along the axis
    /// (`vertical`), its size at least the glyph's own. Centred on the math axis when vertical.
    pub(super) fn stretched(&mut self, ch: char, target: f64, vertical: bool, sc: f64) -> Boxx {
        let natural = self.glyph_box(ch, sc);
        let Some((font, base)) = self.fonts.glyph(ch).filter(|(f, _)| *f == 0) else { return natural };
        let f = self.fonts.primary();
        let size_of = |b: &Boxx| if vertical { b.h + b.d } else { b.w };
        if size_of(&natural) >= target {
            return if vertical { self.center_on_axis(natural, sc) } else { natural };
        }
        let mut variants = f.variants(base, vertical);
        variants.sort_by(|a, b| a.1.total_cmp(&b.1));
        let want = target / sc;
        if let Some((gid, _)) = variants.iter().find(|(_, adv)| *adv >= want - 1e-9) {
            let b = self.glyph_gid(font, *gid, sc, sc);
            return if vertical { self.center_on_axis(b, sc) } else { b };
        }
        let parts = f.assembly(base, vertical);
        if !parts.is_empty()
            && let Some(b) = self.assemble(&parts, want, vertical, sc) {
            return b;
        }
        // no larger variant: the largest one, stretched to the target
        let (gid, _) = variants.last().copied().unwrap_or((base, 0.0));
        let b = self.glyph_gid(font, gid, sc, sc);
        let have = size_of(&b);
        if have <= 0.0 {
            return b;
        }
        let k = (target / have).min(6.0);
        let stretched = if vertical { self.glyph_gid(font, gid, sc, sc * k) } else { self.glyph_gid(font, gid, sc * k, sc) };
        if vertical { self.center_on_axis(stretched, sc) } else { stretched }
    }

    /// The lowest point of the shapes in a box (em; negative below the baseline).
    pub(super) fn ink_bottom(&self, b: &Boxx) -> f64 {
        let mut low = f64::INFINITY;
        for it in &b.items {
            match it {
                Item::Glyph { font, gid, y, sy, .. } => {
                    if let Some(bb) = self.fonts.list[*font].bbox(GlyphId(*gid)) {
                        low = low.min(y + bb[1] * sy);
                    }
                }
                Item::Rect { y, .. } => low = low.min(*y),
                Item::Path(segs) => {
                    for sg in segs {
                        if let Seg::M(_, y) | Seg::L(_, y) | Seg::C(_, _, _, _, _, y) = sg {
                            low = low.min(*y);
                        }
                    }
                }
            }
        }
        if low.is_finite() { low } else { 0.0 }
    }

    /// Moves a glyph box so that its ink is centred on the math axis.
    pub(super) fn center_on_axis(&self, mut b: Boxx, sc: f64) -> Boxx {
        let axis = self.k.axis * sc;
        let dy = axis - (b.h - b.d) / 2.0;
        for it in &mut b.items {
            *it = it.shifted(0.0, dy);
        }
        b.h += dy;
        b.d -= dy;
        if b.d < 0.0 {
            b.d = 0.0;
        }
        b
    }

    /// An assembly of glyph parts of total size `want` (in em of the font, before `sc`).
    pub(super) fn assemble(&self, parts: &[crate::font::Part], want: f64, vertical: bool, sc: f64) -> Option<Boxx> {
        let f = self.fonts.primary();
        let min_overlap = self.k.min_connector_overlap;
        // repeat the extenders until the assembly can reach the wanted size at minimum overlap
        let extenders = parts.iter().filter(|p| p.extender).count();
        let mut reps = 0usize;
        let sequence = |reps: usize| -> Vec<&crate::font::Part> {
            let mut s = Vec::new();
            for p in parts {
                let n = if p.extender { reps } else { 1 };
                for _ in 0..n {
                    s.push(p);
                }
            }
            s
        };
        let total_at = |seq: &[&crate::font::Part], overlap: f64| -> f64 {
            seq.iter().map(|p| p.full_advance).sum::<f64>() - overlap * (seq.len().saturating_sub(1)) as f64
        };
        let mut seq = sequence(reps);
        if extenders == 0 {
            if total_at(&seq, min_overlap) < want * 0.5 {
                return None;
            }
        } else {
            reps = 1;
            seq = sequence(reps);
            while total_at(&seq, min_overlap) < want && reps < 64 {
                reps += 1;
                seq = sequence(reps);
            }
        }
        if seq.len() < 2 {
            return None;
        }
        let joints = seq.len() - 1;
        let max_overlap = (0..joints).map(|i| seq[i].end_overlap.min(seq[i + 1].start_overlap)).fold(f64::INFINITY, f64::min).max(min_overlap);
        let sum: f64 = seq.iter().map(|p| p.full_advance).sum();
        let overlap = ((sum - want) / joints as f64).clamp(min_overlap, max_overlap);
        let mut out = Boxx::default();
        let mut pos = 0.0; // along the axis, from the start (bottom / left)
        for (i, p) in seq.iter().enumerate() {
            let b = f.bbox(p.gid)?;
            let adv = f.advance(p.gid);
            if vertical {
                let y = pos - b[1];
                out.items.push(Item::Glyph { font: 0, gid: p.gid.0, x: 0.0, y: y * sc, sx: sc, sy: sc });
                out.w = out.w.max(adv * sc);
            } else {
                let x = pos - b[0];
                out.items.push(Item::Glyph { font: 0, gid: p.gid.0, x: x * sc, y: 0.0, sx: sc, sy: sc });
                out.h = out.h.max(b[3].max(0.0) * sc);
                out.d = out.d.max((-b[1]).max(0.0) * sc);
            }
            pos += p.full_advance - if i + 1 < seq.len() { overlap } else { 0.0 };
        }
        if vertical {
            let total = pos * sc;
            out.h = total;
            out.d = 0.0;
            // centre on the axis
            let dy = self.k.axis * sc - total / 2.0;
            for it in &mut out.items {
                *it = it.shifted(0.0, dy);
            }
            out.h += dy;
            out.d = (-dy).max(0.0);
        } else {
            out.w = pos * sc;
        }
        Some(out)
    }
}
