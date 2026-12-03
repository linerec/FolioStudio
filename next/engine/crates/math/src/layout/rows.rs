//! Row spacing, operator classes and the ranges enclosed by stretchy fences.

use super::tokens::{is_largeop, map_op, op_char};
use super::{attr_bool, length, Boxx, Layout, Style};
use crate::xml::{Child, Node};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    // Retain the eighth class used by the spacing table and class_index.
    #[allow(dead_code)]
    Inner,
}

/// TeX's table of space between two atoms (TeXbook p.170), in thin (3/18 em) steps: 1 thin,
/// 2 medium, 3 thick; negative values apply only outside script styles.
const SPACING: [[i8; 8]; 8] = [
    //  Ord Op  Bin Rel Open Close Punct Inner
    [0, 1, -2, -3, 0, 0, 0, -1],
    [1, 1, 0, -3, 0, 0, 0, -1],
    [-2, -2, 0, 0, -2, 0, 0, -2],
    [-3, -3, 0, 0, -3, 0, 0, -3],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, -2, -3, 0, 0, 0, -1],
    [-1, -1, 0, -1, -1, -1, -1, -1],
    [-1, 1, -2, -3, -1, 0, -1, -1],
];

fn class_index(c: Class) -> usize {
    match c {
        Class::Ord => 0,
        Class::Op => 1,
        Class::Bin => 2,
        Class::Rel => 3,
        Class::Open => 4,
        Class::Close => 5,
        Class::Punct => 6,
        Class::Inner => 7,
    }
}

fn is_bin(c: char) -> bool {
    "+\u{2212}-\u{B1}\u{2213}\u{D7}\u{F7}\u{22C5}\u{2217}*\u{2218}\u{2219}\u{2227}\u{2228}\u{2229}\u{222A}\u{2295}\u{2296}\u{2297}\u{2298}\u{2299}\u{228E}\u{2293}\u{2294}\u{2216}\u{22C6}\u{22C4}\u{2020}\u{2021}\u{2240}\u{25CB}\u{25C7}\u{25B3}\u{25BD}".contains(c)
}
fn is_rel(c: char) -> bool {
    "=\u{2260}<>\u{2264}\u{2265}\u{226A}\u{226B}\u{2248}\u{2245}\u{2261}\u{223C}\u{2243}\u{2244}\u{221D}\u{2208}\u{2209}\u{220B}\u{2282}\u{2283}\u{2286}\u{2287}\u{2284}\u{2285}\u{228F}\u{2290}\u{2291}\u{2292}\u{2192}\u{2190}\u{2194}\u{21D2}\u{21D0}\u{21D4}\u{21A6}\u{2191}\u{2193}\u{21D1}\u{21D3}\u{2197}\u{2198}\u{2196}\u{2199}\u{2225}\u{22A5}\u{22A2}\u{22A3}\u{22A8}\u{22A9}\u{227A}\u{227B}\u{2AAF}\u{2AB0}\u{2272}\u{2273}\u{22B2}\u{22B3}\u{22C8}\u{2250}\u{27F6}\u{27F5}\u{27F7}\u{27F9}\u{27F8}\u{27FA}\u{27FC}\u{21A0}\u{21A3}\u{21C0}\u{21C1}\u{21BC}\u{21BD}\u{2223}\u{2224}\u{2226}\u{22A7}\u{2262}\u{2247}\u{226E}\u{226F}\u{2270}\u{2271}:".contains(c)
}
fn is_open(c: char) -> bool {
    "([{\u{27E8}\u{2308}\u{230A}\u{27E6}\u{27EA}\u{2983}\u{2329}".contains(c)
}
fn is_close(c: char) -> bool {
    ")]}\u{27E9}\u{2309}\u{230B}\u{27E7}\u{27EB}\u{2984}\u{232A}".contains(c)
}

fn is_fence(c: char) -> bool {
    is_open(c) || is_close(c) || "|\u{2016}\u{2225}".contains(c)
}

impl Layout<'_> {
    pub(super) fn fenced(&mut self, n: &Node, style: Style) -> Boxx {
        let open = n.attr("open").unwrap_or("(").to_owned();
        let close = n.attr("close").unwrap_or(")").to_owned();
        let seps: Vec<char> = n.attr("separators").unwrap_or(",").chars().filter(|c| !c.is_whitespace()).collect();
        let kids = self.children_of(n);
        let mk = |name: &str, text: &str, fence: bool| Node {
            name: name.to_owned(),
            attrs: if fence { vec![("fence".to_owned(), "true".to_owned())] } else { Vec::new() },
            children: vec![Child::Text(text.to_owned())],
        };
        let mut row = Node { name: "mrow".to_owned(), attrs: Vec::new(), children: Vec::new() };
        if !open.is_empty() {
            row.children.push(Child::Elem(mk("mo", &open, true)));
        }
        for (i, k) in kids.iter().enumerate() {
            if i > 0
                && let Some(s) = seps.get(i - 1).or(seps.last()) {
                row.children.push(Child::Elem(mk("mo", &s.to_string(), false)));
            }
            row.children.push(Child::Elem((*k).clone()));
        }
        if !close.is_empty() {
            row.children.push(Child::Elem(mk("mo", &close, true)));
        }
        self.element(&row, style, None)
    }

    fn class_of(&self, n: &Node) -> Class {
        match n.name.as_str() {
            "mo" => {
                let c = map_op(op_char(&n.text()));
                if is_largeop(c) {
                    Class::Op
                } else if is_open(c) {
                    Class::Open
                } else if is_close(c) {
                    Class::Close
                } else if c == ',' || c == ';' {
                    Class::Punct
                } else if is_bin(c) {
                    Class::Bin
                } else if is_rel(c) {
                    Class::Rel
                } else {
                    Class::Ord
                }
            }
            "mi" => {
                let t = n.text();
                if t.chars().count() > 1 && t.chars().all(|c| c.is_alphabetic()) { Class::Op } else { Class::Ord }
            }
            "msub" | "msup" | "msubsup" | "munder" | "mover" | "munderover" | "mmultiscripts" => {
                n.elems().next().map_or(Class::Ord, |b| self.class_of(b))
            }
            "mrow" | "mstyle" if n.elems().count() == 1 => n.elems().next().map_or(Class::Ord, |b| self.class_of(b)),
            _ => Class::Ord,
        }
    }

    fn is_stretchy(&self, n: &Node, count: usize) -> bool {
        if n.name != "mo" || count < 2 {
            return false;
        }
        let c = map_op(op_char(&n.text()));
        match attr_bool(n, "stretchy") {
            Some(v) => v && c != '\0',
            None => is_fence(c) && c != '\0',
        }
    }

    pub(super) fn row(&mut self, kids: &[&Node], style: Style) -> Boxx {
        // a lone child is the row
        if kids.len() == 1 {
            return self.element(kids[0], style, None);
        }
        let n = kids.len();
        let sc = self.scale(style);
        let stretchy: Vec<bool> = kids.iter().map(|k| self.is_stretchy(k, n)).collect();
        let mut boxes: Vec<Option<Boxx>> = Vec::with_capacity(n);
        for (k, s) in kids.iter().zip(&stretchy) {
            boxes.push(if *s { None } else { Some(self.element(k, style, None)) });
        }
        // the size a delimiter stretches to: the most the children it encloses reach above and
        // below the axis. Open and close fences pair up; a lone one reaches to the row's end.
        let axis = self.k.axis * sc;
        let ranges = fence_ranges(kids, &stretchy);
        let mut targets = vec![0.0f64; n];
        for i in 0..n {
            if !stretchy[i] {
                continue;
            }
            let (lo, hi) = ranges[i];
            let (mut up, mut down) = (0.0f64, 0.0f64);
            for entry in boxes.iter().take(hi + 1).skip(lo) {
                if let Some(b) = entry.as_ref()
                    && (b.w > 0.0 || b.h > 0.0 || b.d > 0.0) {
                    up = up.max(b.h - axis);
                    down = down.max(b.d + axis);
                }
            }
            let m = up.max(down).max(0.0);
            targets[i] = (2.0 * m * 0.901).max(2.0 * m - 0.5 * sc);
        }
        for i in 0..n {
            if stretchy[i] {
                let b = self.operator(kids[i], style, Some(targets[i]));
                boxes[i] = Some(b);
            }
        }
        // classes, with TeX's rules turning a binary operator into an ordinary atom
        let mut classes: Vec<Class> = kids.iter().map(|k| self.class_of(k)).collect();
        for i in 0..n {
            if classes[i] == Class::Bin {
                let before = if i == 0 { None } else { Some(classes[i - 1]) };
                let after = if i + 1 == n { None } else { Some(classes[i + 1]) };
                let lonely = matches!(before, None | Some(Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct));
                let trailing = matches!(after, None | Some(Class::Rel | Class::Close | Class::Punct));
                if lonely || trailing {
                    classes[i] = Class::Ord;
                }
            }
        }
        let mut out = Boxx::default();
        let mut first = true;
        for i in 0..n {
            let Some(b) = boxes[i].take() else { continue };
            let mut space = if first { 0.0 } else { self.pair_space(classes[i - 1], classes[i], style) };
            if kids[i].name == "mo" {
                // explicit spacing of the operator replaces the table's
                if let Some(l) = kids[i].attr("lspace").and_then(length) {
                    space = l * sc;
                }
            }
            if i > 0 && kids[i - 1].name == "mo"
                && let Some(r) = kids[i - 1].attr("rspace").and_then(length) {
                space = r * sc + if kids[i].name == "mo" { kids[i].attr("lspace").and_then(length).unwrap_or(0.0) * sc } else { 0.0 };
            }
            out.w += space;
            let x = out.w;
            out.put(&b, x, 0.0);
            out.w += b.w;
            out.h = out.h.max(b.h);
            out.d = out.d.max(b.d);
            out.ital = b.ital;
            out.accent = b.accent.map(|a| x + a);
            first = false;
        }
        out
    }

    fn pair_space(&self, left: Class, right: Class, style: Style) -> f64 {
        let v = SPACING[class_index(left)][class_index(right)];
        if v < 0 && style.level >= 2 {
            return 0.0;
        }
        f64::from(v.abs()) * (3.0 / 18.0) * if v.abs() == 2 { 4.0 / 6.0 } else if v.abs() == 3 { 5.0 / 9.0 } else { 1.0 } * self.scale(style)
    }
}

/// For each stretchy operator of a row, the children (first, last) whose height it stretches to.
fn fence_ranges(kids: &[&Node], stretchy: &[bool]) -> Vec<(usize, usize)> {
    let n = kids.len();
    let ch = |i: usize| map_op(op_char(&kids[i].text()));
    let mut out = vec![(0, n.saturating_sub(1)); n];
    let mut stack: Vec<usize> = Vec::new();
    let mut open_bar: Option<usize> = None;
    for i in 0..n {
        if !stretchy[i] {
            continue;
        }
        let c = ch(i);
        if is_open(c) {
            stack.push(i);
        } else if is_close(c) {
            if let Some(o) = stack.pop() {
                out[o] = (o + 1, i.saturating_sub(1).max(o + 1).min(n - 1));
                out[i] = out[o];
                if i == o + 1 {
                    out[o] = (o, o);
                    out[i] = (o, o);
                }
            } else {
                out[i] = (0, i.saturating_sub(1));
            }
        } else if "|\u{2016}\u{2225}".contains(c) {
            match open_bar.take() {
                Some(o) if ch(o) == c => {
                    out[o] = (o + 1, i.saturating_sub(1).max(o + 1).min(n - 1));
                    out[i] = out[o];
                }
                _ => open_bar = Some(i),
            }
        }
    }
    for o in stack {
        out[o] = ((o + 1).min(n - 1), n - 1);
    }
    out
}
