//! Subscripts, superscripts, operator limits and accents.

use super::tokens::{is_integral, is_largeop, map_op, op_char};
use super::{attr_bool, Boxx, Item, Layout, Style};
use crate::xml::Node;

fn is_horizontal_accent(c: char) -> bool {
    "\u{AF}\u{203E}_\u{2190}\u{2192}\u{2194}\u{23DE}\u{23DF}\u{23DC}\u{23DD}\u{2DC}^\u{2C6}\u{2C7}~\u{20D7}\u{23B4}\u{23B5}\u{21D2}\u{21D0}\u{21D4}\u{2015}\u{2500}".contains(c)
}

impl Layout<'_> {
    fn scripts(&mut self, base: Boxx, sub: Option<Boxx>, sup: Option<Boxx>, style: Style) -> Boxx {
        let sc = self.scale(style);
        let k = self.k.clone();
        let mut u = base.h - k.sup_baseline_drop_max * sc;
        let mut v = base.d + k.sub_baseline_drop_min * sc;
        let sup_up = if style.cramped { k.sup_shift_up_cramped } else if style.display() { k.sup_shift_up_display } else { k.sup_shift_up } * sc;
        match (&sub, &sup) {
            (None, Some(sp)) => {
                u = u.max(sup_up).max(sp.d + k.sup_bottom_min * sc);
            }
            (Some(sb), None) => {
                v = v.max(k.sub_shift_down * sc).max(sb.h - k.sub_top_max * sc);
            }
            (Some(sb), Some(sp)) => {
                u = u.max(sup_up).max(sp.d + k.sup_bottom_min * sc);
                v = v.max(k.sub_shift_down * sc).max(sb.h - k.sub_top_max * sc);
                let gap = (u - sp.d) - (sb.h - v);
                if gap < k.sub_sup_gap_min * sc {
                    v += k.sub_sup_gap_min * sc - gap;
                    let psi = k.sup_bottom_max_with_sub * sc - (u - sp.d);
                    if psi > 0.0 {
                        u += psi;
                        v -= psi;
                    }
                }
            }
            (None, None) => {}
        }
        let mut out = Boxx::blank(base.w, base.h, base.d);
        out.put(&base, 0.0, 0.0);
        let mut width = base.w;
        if let Some(sp) = &sup {
            out.put(sp, base.w + base.ital, u);
            width = width.max(base.w + base.ital + sp.w);
            out.h = out.h.max(u + sp.h);
        }
        if let Some(sb) = &sub {
            out.put(sb, base.w, -v);
            width = width.max(base.w + sb.w);
            out.d = out.d.max(v + sb.d);
        }
        out.w = width + k.space_after_script * sc;
        out.ital = 0.0;
        out
    }

    pub(super) fn sub_sup(&mut self, n: &Node, style: Style) -> Boxx {
        let kids = self.children_of(n);
        let need = if n.name == "msubsup" { 3 } else { 2 };
        if kids.len() < need {
            self.note(format!("<{}> needs {need} children", n.name));
            return kids.first().map_or(Boxx::default(), |k| self.element(k, style, None));
        }
        // a large operator with limits in display style takes them above and below
        let base = self.element(kids[0], style, None);
        let (sub_n, sup_n) = match n.name.as_str() {
            "msub" => (Some(kids[1]), None),
            "msup" => (None, Some(kids[1])),
            _ => (Some(kids[1]), Some(kids[2])),
        };
        let sub = sub_n.map(|s| self.element(s, style.sub(), None));
        let sup = sup_n.map(|s| self.element(s, style.sup(), None));
        self.scripts(base, sub, sup, style)
    }

    pub(super) fn multiscripts(&mut self, n: &Node, style: Style) -> Boxx {
        let kids = self.children_of(n);
        let Some((base_n, rest)) = kids.split_first() else { return Boxx::default() };
        let base = self.element(base_n, style, None);
        let split = rest.iter().position(|k| k.name == "mprescripts").unwrap_or(rest.len());
        let (post, pre) = (&rest[..split], rest.get(split + 1..).unwrap_or(&[]));
        let lay = |this: &mut Self, list: &[&Node]| -> Vec<(Option<Boxx>, Option<Boxx>)> {
            list.chunks(2)
                .map(|c| {
                    let one = |this: &mut Self, nd: Option<&&Node>, st: Style| nd.filter(|x| x.name != "none").map(|x| this.element(x, st, None));
                    (one(this, c.first(), style.sub()), one(this, c.get(1), style.sup()))
                })
                .collect()
        };
        let post_boxes = lay(self, post);
        let pre_boxes = lay(self, pre);
        let mut cur = base;
        for (sub, sup) in post_boxes {
            cur = self.scripts(cur, sub, sup, style);
        }
        if !pre_boxes.is_empty() {
            // pre-scripts: a script block laid on an empty base, placed to the left
            let sc = self.scale(style);
            let mut left = Boxx::default();
            for (sub, sup) in pre_boxes {
                let empty = Boxx::blank(0.0, cur.h.min(0.45 * sc), 0.0);
                let mut block = self.scripts(empty, sub, sup, style);
                block.w -= self.k.space_after_script * sc * 0.0;
                let x = left.w;
                left.put(&block, x, 0.0);
                left.w += block.w;
                left.h = left.h.max(block.h);
                left.d = left.d.max(block.d);
            }
            let mut out = Boxx::blank(left.w + cur.w, left.h.max(cur.h), left.d.max(cur.d));
            out.put(&left, 0.0, 0.0);
            out.put(&cur, left.w, 0.0);
            return out;
        }
        cur
    }

    // ---- limits and accents ----

    pub(super) fn under_over(&mut self, n: &Node, style: Style) -> Boxx {
        let kids = self.children_of(n);
        let need = if n.name == "munderover" { 3 } else { 2 };
        if kids.len() < need {
            self.note(format!("<{}> needs {need} children", n.name));
            return kids.first().map_or(Boxx::default(), |k| self.element(k, style, None));
        }
        let base_n = kids[0];
        let (under_n, over_n) = match n.name.as_str() {
            "munder" => (Some(kids[1]), None),
            "mover" => (None, Some(kids[1])),
            _ => (Some(kids[1]), Some(kids[2])),
        };
        let base_text = base_n.text();
        let base_char = op_char(&base_text);
        let movable = base_n.name == "mo" && attr_bool(base_n, "movablelimits").unwrap_or(is_largeop(map_op(base_char)) && !is_integral(map_op(base_char)))
            || (base_n.name == "mi" && matches!(base_text.as_str(), "lim" | "max" | "min" | "sup" | "inf" | "limsup" | "liminf" | "det" | "gcd" | "Pr"));
        let is_accent = |nd: &Node, attr: &str| nd.attr(attr).map(|v| v == "true").unwrap_or_else(|| nd.name == "mo" && is_horizontal_accent(map_op(op_char(&nd.text()))));
        let over_accent = over_n.is_some_and(|o| is_accent(o, "accent"));
        let under_accent = under_n.is_some_and(|o| is_accent(o, "accentunder"));
        if movable && !style.display() {
            // text style: the limits become scripts
            let base = self.element(base_n, style, None);
            let sub = under_n.map(|s| self.element(s, style.sub(), None));
            let sup = over_n.map(|s| self.element(s, style.sup(), None));
            return self.scripts(base, sub, sup, style);
        }
        let sc = self.scale(style);
        let k = self.k.clone();
        let base = self.element(base_n, style, None);
        let script_style = style.script();
        let mut over = over_n.map(|o| {
            if over_accent { self.accent_box(o, base.w, style, true) } else { (self.element(o, script_style, None), false) }
        });
        let mut under = under_n.map(|u| {
            if under_accent { self.accent_box(u, base.w, style, false) } else { (self.element(u, Style { cramped: true, ..script_style }, None), false) }
        });
        let ital = if movable || is_largeop(map_op(base_char)) { base.ital } else { 0.0 };
        let mut width = base.w;
        for (b, _) in [&over, &under].into_iter().flatten() {
            width = width.max(b.w);
        }
        let base_x = (width - base.w) / 2.0;
        let mut out = Boxx::blank(width, base.h, base.d);
        out.put(&base, base_x, 0.0);
        if let Some((o, bar)) = over.take() {
            let (x, y) = if over_accent && bar {
                (base_x, base.h)
            } else if over_accent {
                // TeX: raise the accent by what the base reaches above the accent base height, and keep it clear of the base
                let shift = (base.h - base.h.min(k.accent_base * sc)).max(0.0);
                let ink_bottom = self.ink_bottom(&o);
                let y = shift.max(base.h + 0.02 * sc - ink_bottom);
                let single = base.items.len() == 1 && matches!(base.items[0], Item::Glyph { .. });
                let attach = if single { base.accent.unwrap_or(base.w / 2.0) } else { base.w / 2.0 };
                (base_x + attach - o.accent.unwrap_or(o.w / 2.0), y)
            } else {
                ((width - o.w) / 2.0 + ital / 2.0, base.h + (k.upper_limit_gap_min * sc + o.d).max(k.upper_limit_rise_min * sc))
            };
            out.put(&o, x, y);
            out.h = out.h.max(y + o.h);
        }
        if let Some((u, bar)) = under.take() {
            let (x, y) = if under_accent && bar {
                (base_x, -(base.d + u.h))
            } else if under_accent {
                ((width - u.w) / 2.0, -(base.d + k.underbar_gap * sc + u.h))
            } else {
                ((width - u.w) / 2.0 - ital / 2.0, -(base.d + (k.lower_limit_gap_min * sc + u.h).max(k.lower_limit_drop_min * sc)))
            };
            out.put(&u, x, y);
            out.d = out.d.max(-y + u.d);
        }
        out
    }

    /// An accent over or under a base of width `w`: stretched along the base when it is a
    /// stretchy character. The flag is true for a plain bar, whose box already holds its gap.
    fn accent_box(&mut self, n: &Node, w: f64, style: Style, over: bool) -> (Boxx, bool) {
        let c = map_op(op_char(&n.text()));
        let c = match c {
            '^' | '\u{302}' => '\u{2C6}',
            '~' | '\u{303}' => '\u{2DC}',
            other => other,
        };
        let sc = self.scale(style);
        if n.name == "mo" && c != '\0' {
            let stretch = attr_bool(n, "stretchy").unwrap_or(is_horizontal_accent(c));
            if stretch && w > 0.0 {
                if matches!(c, '\u{AF}' | '\u{203E}' | '_' | '\u{2015}' | '\u{2500}') {
                    // a plain bar over or under the base, with the font's gap and thickness
                    let (t, gap) = if over { (self.k.overbar_rule * sc, self.k.overbar_gap * sc) } else { (self.k.underbar_rule * sc, self.k.underbar_gap * sc) };
                    let mut b = Boxx::blank(w, 0.0, 0.0);
                    if over {
                        b.items.push(Item::Rect { x: 0.0, y: gap, w, h: t });
                        b.h = gap + t;
                    } else {
                        b.items.push(Item::Rect { x: 0.0, y: -gap - t, w, h: t });
                        b.d = gap + t;
                    }
                    b.accent = Some(w / 2.0);
                    return (b, true);
                }
                let mut b = self.stretched(c, w, false, sc);
                if b.accent.is_none() {
                    b.accent = Some(b.w / 2.0);
                }
                return (b, false);
            }
        }
        let mut b = self.glyph_box(c, sc);
        if n.name != "mo" || c == '\0' {
            b = self.element(n, style, None);
        }
        if b.accent.is_none() {
            b.accent = Some(b.w / 2.0);
        }
        (b, false)
    }
}
