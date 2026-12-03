//! Enclosure notations and the paths used to draw them.

use super::{Boxx, Item, Layout, Seg, Style};
use crate::xml::Node;

impl Layout<'_> {
    pub(super) fn enclose(&mut self, n: &Node, style: Style) -> Boxx {
        let sc = self.scale(style);
        let kids = self.children_of(n);
        let inner = self.row(&kids, style);
        let notation: Vec<&str> = n.attr("notation").unwrap_or("longdiv").split_whitespace().collect();
        if notation.contains(&"radical") {
            return self.radical(inner, None, style);
        }
        let t = 0.04 * sc;
        let pad = 0.15 * sc;
        let has = |s: &str| notation.contains(&s);
        let boxed = has("box") || has("roundedbox");
        let circle = has("circle");
        let (l, r, tp, bt) = (
            boxed || has("left") || has("longdiv") || has("actuarial") || circle,
            boxed || has("right") || circle,
            boxed || has("top") || has("longdiv") || has("actuarial") || circle,
            boxed || has("bottom") || circle,
        );
        let (pl, pr, pt, pb) = (
            if l || circle { pad } else { 0.0 },
            if r || circle { pad } else { 0.0 },
            if tp || circle { pad } else { 0.0 },
            if bt || circle { pad } else { 0.0 },
        );
        let (pl, pr, pt, pb) = if has("longdiv") { (0.3 * sc, 0.0, pad / 2.0, 0.0) } else { (pl, pr, pt, pb) };
        let mut out = Boxx::blank(inner.w + pl + pr, inner.h + pt, inner.d + pb);
        out.put(&inner, pl, 0.0);
        let (w, top, bot) = (out.w, out.h, -out.d);
        if circle {
            let (cx, cy) = (w / 2.0, (top + bot) / 2.0);
            let (rx, ry) = (w / 2.0 * 1.2, (top - bot) / 2.0 * 1.2);
            out.items.push(Item::Path(ellipse_ring(cx, cy, rx, ry, t)));
            out.w = w + (rx - w / 2.0) * 2.0;
            let shift = rx - w / 2.0;
            for it in &mut out.items {
                *it = it.shifted(shift, 0.0);
            }
            out.h = cy + ry;
            out.d = -(cy - ry);
        } else {
            if tp {
                out.rule(0.0, top - t, w, t);
            }
            if bt {
                out.rule(0.0, bot, w, t);
            }
            if l {
                out.rule(0.0, bot, t, top - bot);
            }
            if r {
                out.rule(w - t, bot, t, top - bot);
            }
        }
        if has("updiagonalstrike") {
            out.items.push(Item::Path(line_poly(0.0, bot, w, top, t)));
        }
        if has("downdiagonalstrike") {
            out.items.push(Item::Path(line_poly(0.0, top, w, bot, t)));
        }
        if has("horizontalstrike") {
            out.rule(0.0, (top + bot) / 2.0 - t / 2.0, w, t);
        }
        if has("verticalstrike") {
            out.rule(w / 2.0 - t / 2.0, bot, t, top - bot);
        }
        if has("mathmlfolio-none") {
            return inner;
        }
        out
    }
}

fn line_poly(x0: f64, y0: f64, x1: f64, y1: f64, t: f64) -> Vec<Seg> {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = dx.hypot(dy).max(1e-9);
    let (nx, ny) = (-dy / len * t / 2.0, dx / len * t / 2.0);
    vec![Seg::M(x0 + nx, y0 + ny), Seg::L(x1 + nx, y1 + ny), Seg::L(x1 - nx, y1 - ny), Seg::L(x0 - nx, y0 - ny), Seg::Z]
}

/// A ring: the outer ellipse counter-clockwise, the inner one clockwise, so that it fills as a ring.
fn ellipse_ring(cx: f64, cy: f64, rx: f64, ry: f64, t: f64) -> Vec<Seg> {
    const K: f64 = 0.552_284_749_8;
    let ring = |rx: f64, ry: f64, ccw: bool| -> Vec<Seg> {
        let s = if ccw { 1.0 } else { -1.0 };
        vec![
            Seg::M(cx + rx, cy),
            Seg::C(cx + rx, cy + s * ry * K, cx + rx * K, cy + s * ry, cx, cy + s * ry),
            Seg::C(cx - rx * K, cy + s * ry, cx - rx, cy + s * ry * K, cx - rx, cy),
            Seg::C(cx - rx, cy - s * ry * K, cx - rx * K, cy - s * ry, cx, cy - s * ry),
            Seg::C(cx + rx * K, cy - s * ry, cx + rx, cy - s * ry * K, cx + rx, cy),
            Seg::Z,
        ]
    };
    let mut out = ring(rx, ry, true);
    out.extend(ring((rx - t).max(0.01), (ry - t).max(0.01), false));
    out
}
