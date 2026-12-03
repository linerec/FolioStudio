//! Radical signs, overbars and root indices.

use super::{Boxx, Item, Layout, Seg, Style};
use ttf_parser::GlyphId;

impl Layout<'_> {
    pub(super) fn radical(&mut self, inner: Boxx, index: Option<Boxx>, style: Style) -> Boxx {
        let sc = self.scale(style);
        let k = self.k.clone();
        let rule = k.radical_rule * sc;
        let mut gap = if style.display() { k.radical_gap_display * sc } else { k.radical_gap * sc };
        let need = inner.h + inner.d + gap + rule;
        let font = self.fonts.primary();
        let sqrt = self.fonts.glyph('\u{221A}').filter(|(f, _)| *f == 0);
        // the sign: its items (baseline at 0), width, and ink top and bottom
        let (mut sign_items, sign_w, mut top, mut bottom): (Vec<Item>, f64, f64, f64);
        if let Some((_, base)) = sqrt {
            let mut variants = font.variants(base, true);
            variants.sort_by(|a, b| a.1.total_cmp(&b.1));
            let want = need / sc;
            let single = |g: GlyphId| -> (Vec<Item>, f64, f64, f64) {
                let b = font.bbox(g).unwrap_or([0.0, -0.1, 0.9, 0.9]);
                (vec![Item::Glyph { font: 0, gid: g.0, x: 0.0, y: 0.0, sx: sc, sy: sc }], font.advance(g) * sc, b[3] * sc, b[1] * sc)
            };
            let pick = variants.iter().find(|(_, adv)| *adv >= want - 1e-9).map(|(g, _)| *g);
            let parts = font.assembly(base, true);
            let built = match pick {
                Some(g) => Some(single(g)),
                None if variants.is_empty() && parts.is_empty() => Some(single(base)),
                None => self.assemble(&parts, want, true, sc).map(|a| {
                    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                    for it in &a.items {
                        if let Item::Glyph { gid, y, sy, .. } = it
                            && let Some(bb) = font.bbox(GlyphId(*gid)) {
                            lo = lo.min(y + bb[1] * sy);
                            hi = hi.max(y + bb[3] * sy);
                        }
                    }
                    (a.items, a.w, hi, lo)
                }),
            };
            let (items, gw, gtop, gbottom) = built.unwrap_or_else(|| single(variants.last().map_or(base, |v| v.0)));
            let glyph_h = gtop - gbottom;
            if glyph_h > need {
                gap += (glyph_h - need) / 2.0;
            }
            // the sign's top meets the rule's top
            let rule_top = inner.h + gap + rule;
            let dy = rule_top - gtop;
            sign_items = items.iter().map(|i| i.shifted(0.0, dy)).collect();
            sign_w = gw;
            top = rule_top;
            bottom = gbottom + dy;
        } else {
            // no radical sign in the font: draw one
            let h = need;
            let w = 0.6 * sc;
            let t = 0.045 * sc;
            let y0 = -inner.d;
            let seg = vec![
                Seg::M(0.0, y0 + h * 0.45),
                Seg::L(0.08 * sc, y0 + h * 0.48),
                Seg::L(0.25 * sc, y0),
                Seg::L(w, y0 + h),
                Seg::L(w, y0 + h - t),
                Seg::L(0.25 * sc, y0 + t),
                Seg::L(0.08 * sc, y0 + h * 0.48 - t),
                Seg::Z,
            ];
            sign_items = vec![Item::Path(seg)];
            sign_w = w;
            top = y0 + h;
            bottom = y0;
        }
        let _ = (&mut top, &mut bottom, &mut sign_items);
        let (ix_x, sign_x) = match &index {
            Some(ix) => {
                let before = (k.radical_kern_before * sc).max(0.0);
                (before, (before + ix.w + k.radical_kern_after * sc).max(0.0))
            }
            None => (0.0, 0.0),
        };
        let mut result = Boxx::default();
        result.items.extend(sign_items.iter().map(|i| i.shifted(sign_x, 0.0)));
        let mut h = top + k.radical_extra * sc;
        if let Some(ix) = &index {
            let raise = bottom + k.radical_raise * (top - bottom);
            result.put(ix, ix_x, raise + ix.d);
            h = h.max(raise + ix.d + ix.h);
        }
        let start = sign_x + sign_w;
        result.put(&inner, start, 0.0);
        result.rule(start, top - rule, inner.w, rule);
        result.w = start + inner.w;
        result.h = h;
        result.d = inner.d.max(-bottom).max(0.0);
        result
    }
}
