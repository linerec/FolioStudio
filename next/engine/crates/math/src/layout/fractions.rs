//! Fraction bars and the placement of their numerator and denominator.

use super::{length, Boxx, Layout, Style};
use crate::xml::Node;

impl Layout<'_> {
    pub(super) fn frac(&mut self, n: &Node, style: Style) -> Boxx {
        let kids = self.children_of(n);
        if kids.len() < 2 {
            self.note("mfrac needs a numerator and a denominator".to_owned());
            return Boxx::default();
        }
        let sc = self.scale(style);
        let k = self.k.clone();
        let num = self.element(kids[0], style.numerator(), None);
        let den = self.element(kids[1], style.denominator(), None);
        let display = style.display();
        let default_rule = k.frac_rule * sc;
        let rule = match n.attr("linethickness") {
            None => default_rule,
            Some("thin") => default_rule * 0.5,
            Some("medium") => default_rule,
            Some("thick") => default_rule * 2.0,
            Some(v) => {
                let has_unit = v.chars().any(|c| c.is_ascii_alphabetic() || c == '%');
                match length(v) {
                    Some(l) if has_unit => l * sc,
                    Some(l) => l * default_rule,
                    None => default_rule,
                }
            }
        };
        let axis = k.axis * sc;
        let (num_up, den_down) = if rule > 0.0 {
            if display { (k.frac_num_up_display * sc, k.frac_den_down_display * sc) } else { (k.frac_num_up * sc, k.frac_den_down * sc) }
        } else if display {
            (k.stack_top_up_display * sc, k.stack_bottom_down_display * sc)
        } else {
            (k.stack_top_up * sc, k.stack_bottom_down * sc)
        };
        let (mut up, mut down) = (num_up, den_down);
        if rule > 0.0 {
            let (gap_n, gap_d) = if display { (k.frac_num_gap_display * sc, k.frac_den_gap_display * sc) } else { (k.frac_num_gap * sc, k.frac_den_gap * sc) };
            up = up.max(axis + rule / 2.0 + gap_n + num.d);
            down = down.max(den.h + gap_d - axis + rule / 2.0);
        } else {
            let gap_min = if display { k.stack_gap_min_display * sc } else { k.stack_gap_min * sc };
            let gap = (up - num.d) - (den.h - down);
            if gap < gap_min {
                let extra = (gap_min - gap) / 2.0;
                up += extra;
                down += extra;
            }
        }
        let pad = if rule > 0.0 { 0.1 * sc } else { 0.0 };
        let side = 0.12 * sc;
        let inner = num.w.max(den.w) + 2.0 * pad;
        let mut out = Boxx::blank(inner + 2.0 * side, up + num.h, down + den.d);
        out.put(&num, side + pad + (inner - 2.0 * pad - num.w) / 2.0, up);
        out.put(&den, side + pad + (inner - 2.0 * pad - den.w) / 2.0, -down);
        out.rule(side, axis - rule / 2.0, inner, rule);
        out
    }
}
