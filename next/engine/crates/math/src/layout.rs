//! Equation layout: TeX's rules (TeXbook appendix G) with the constants of the font's OpenType
//! MATH table, over the elements of MathML presentation markup. All sizes are in em of the
//! equation's root font size; y points up from the baseline.

mod enclosures;
mod fractions;
mod glyphs;
mod radicals;
mod rows;
mod scripts;
mod tables;
mod tokens;

use crate::font::{Consts, Fonts};
use crate::xml::Node;

#[derive(Clone, Debug)]
pub enum Seg {
    M(f64, f64),
    L(f64, f64),
    C(f64, f64, f64, f64, f64, f64),
    Z,
}

#[derive(Clone, Debug)]
pub enum Item {
    /// A glyph outline of font `font`, its origin at (x, y), scaled by (sx, sy) em per em.
    Glyph { font: usize, gid: u16, x: f64, y: f64, sx: f64, sy: f64 },
    /// A filled rectangle (a fraction bar, a root's rule); y is its bottom edge.
    Rect { x: f64, y: f64, w: f64, h: f64 },
    /// A filled shape (diagonal strikes, circles).
    Path(Vec<Seg>),
}

impl Item {
    fn shifted(&self, dx: f64, dy: f64) -> Item {
        match self {
            Item::Glyph { font, gid, x, y, sx, sy } => Item::Glyph { font: *font, gid: *gid, x: x + dx, y: y + dy, sx: *sx, sy: *sy },
            Item::Rect { x, y, w, h } => Item::Rect { x: x + dx, y: y + dy, w: *w, h: *h },
            Item::Path(segs) => Item::Path(
                segs.iter()
                    .map(|s| match *s {
                        Seg::M(x, y) => Seg::M(x + dx, y + dy),
                        Seg::L(x, y) => Seg::L(x + dx, y + dy),
                        Seg::C(a, b, c, d, e, f) => Seg::C(a + dx, b + dy, c + dx, d + dy, e + dx, f + dy),
                        Seg::Z => Seg::Z,
                    })
                    .collect(),
            ),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Boxx {
    pub w: f64,
    pub h: f64,
    pub d: f64,
    pub items: Vec<Item>,
    /// Italic correction of the last glyph.
    pub ital: f64,
    /// Where an accent attaches over the top.
    pub accent: Option<f64>,
}

impl Boxx {
    fn blank(w: f64, h: f64, d: f64) -> Boxx {
        Boxx { w, h, d, ..Default::default() }
    }
    fn put(&mut self, other: &Boxx, dx: f64, dy: f64) {
        self.items.extend(other.items.iter().map(|i| i.shifted(dx, dy)));
    }
    fn rule(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if w > 0.0 && h > 0.0 {
            self.items.push(Item::Rect { x, y, w, h });
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Style {
    /// 0 display, 1 text, 2 script, 3 script-script.
    level: u8,
    cramped: bool,
}

impl Style {
    fn display(self) -> bool {
        self.level == 0
    }
    fn script(self) -> Style {
        Style { level: if self.level < 2 { 2 } else { 3 }, cramped: self.cramped }
    }
    fn sub(self) -> Style {
        Style { cramped: true, ..self.script() }
    }
    fn sup(self) -> Style {
        self.script()
    }
    fn numerator(self) -> Style {
        Style { level: (self.level + 1).clamp(1, 3), cramped: self.cramped }
    }
    fn denominator(self) -> Style {
        Style { cramped: true, ..self.numerator() }
    }
    fn cramp(self) -> Style {
        Style { cramped: true, ..self }
    }
}

/// Shared font metrics and diagnostics for laying out one equation.
pub struct Layout<'a> {
    pub fonts: &'a Fonts,
    k: Consts,
    pub notes: Vec<String>,
}

fn attr_bool(n: &Node, key: &str) -> Option<bool> {
    match n.attr(key)? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn named_space(s: &str) -> Option<f64> {
    Some(match s {
        "veryverythinmathspace" => 1.0 / 18.0,
        "verythinmathspace" => 2.0 / 18.0,
        "thinmathspace" => 3.0 / 18.0,
        "mediummathspace" => 4.0 / 18.0,
        "thickmathspace" => 5.0 / 18.0,
        "verythickmathspace" => 6.0 / 18.0,
        "veryverythickmathspace" => 7.0 / 18.0,
        "negativeveryverythinmathspace" => -1.0 / 18.0,
        "negativeverythinmathspace" => -2.0 / 18.0,
        "negativethinmathspace" => -3.0 / 18.0,
        "negativemediummathspace" => -4.0 / 18.0,
        "negativethickmathspace" => -5.0 / 18.0,
        "negativeverythickmathspace" => -6.0 / 18.0,
        "negativeveryverythickmathspace" => -7.0 / 18.0,
        _ => return None,
    })
}

/// A MathML length in em of the current font (1em = 10pt for the absolute units: the equation's
/// own size is applied later, so lengths in points scale with it).
fn length(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(v) = named_space(s) {
        return Some(v);
    }
    let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    Some(match unit.trim() {
        "" | "em" => v,
        "ex" => v * 0.45,
        "pt" => v / 10.0,
        "px" => v / 13.333,
        "pc" => v * 1.2,
        "in" => v * 7.2,
        "cm" => v * 2.8346,
        "mm" => v * 0.28346,
        "mu" => v / 18.0,
        "%" => v / 100.0,
        _ => return None,
    })
}

impl<'a> Layout<'a> {
    pub fn new(fonts: &'a Fonts) -> Layout<'a> {
        // Spacing constants are TeX's (what InDesign's MathJax uses); what belongs to the font itself
        // (the math axis its signs are drawn on, accent height, sizes of the variants) is the font's.
        // FOLIO_MATH_FONTCONSTS=1 takes every constant from the font's MATH table.
        let font_k = fonts.primary().consts();
        let k = if fonts.math && std::env::var_os("FOLIO_MATH_FONTCONSTS").is_none() {
            Consts {
                axis: font_k.axis,
                accent_base: font_k.accent_base,
                display_op_min: font_k.display_op_min,
                delimited_min: font_k.delimited_min,
                min_connector_overlap: font_k.min_connector_overlap,
                ..Consts::tex_like()
            }
        } else {
            font_k
        };
        Layout { fonts, k, notes: Vec::new() }
    }

    fn note(&mut self, text: String) {
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    fn scale(&self, style: Style) -> f64 {
        match style.level {
            0 | 1 => 1.0,
            2 => self.k.script_scale,
            _ => self.k.script_script_scale,
        }
    }

    /// Lays out a whole `math` element.
    pub fn math(&mut self, root: &Node, display: bool) -> Boxx {
        let display = attr_bool(root, "displaystyle").unwrap_or(display) || root.attr("display") == Some("block");
        let style = Style { level: if display { 0 } else { 1 }, cramped: false };
        self.element(root, style, None)
    }

    fn children_of<'n>(&self, node: &'n Node) -> Vec<&'n Node> {
        node.elems().collect()
    }

    fn element(&mut self, n: &Node, style: Style, _parent: Option<&Node>) -> Boxx {
        match n.name.as_str() {
            "math" | "mrow" | "mstyle" | "mpadded" | "merror" | "mphantom" | "maction" | "semantics" | "mlongdiv" => {
                let mut style = style;
                if n.name == "mstyle" || n.name == "math" {
                    if let Some(d) = attr_bool(n, "displaystyle") {
                        style.level = if d { 0 } else { style.level.max(1) };
                    }
                    if let Some(s) = n.attr("scriptlevel") {
                        if let Some(rest) = s.strip_prefix('+') {
                            for _ in 0..rest.parse::<u8>().unwrap_or(0) {
                                style = style.script();
                            }
                        } else if let Ok(v) = s.parse::<i32>() {
                            style.level = match v {
                                i32::MIN..=0 => style.level.min(1),
                                1 => 2,
                                _ => 3,
                            };
                        }
                    }
                }
                let kids: Vec<&Node> = match n.name.as_str() {
                    "maction" | "semantics" => self.children_of(n).into_iter().take(1).collect(),
                    _ => self.children_of(n),
                };
                let mut b = self.row(&kids, style);
                if n.name == "mphantom" {
                    b.items.clear();
                }
                if n.name == "mpadded" {
                    self.padded(n, &mut b);
                }
                b
            }
            "mi" | "mn" | "mtext" | "ms" | "mo" => self.token(n, style),
            "mspace" => {
                let w = n.attr("width").and_then(length).unwrap_or(0.0) * self.scale(style);
                let h = n.attr("height").and_then(length).unwrap_or(0.0) * self.scale(style);
                let d = n.attr("depth").and_then(length).unwrap_or(0.0) * self.scale(style);
                Boxx::blank(w, h, d)
            }
            "mfrac" => self.frac(n, style),
            "msqrt" => {
                let kids = self.children_of(n);
                let inner = self.row(&kids, style.cramp());
                self.radical(inner, None, style)
            }
            "mroot" => {
                let kids = self.children_of(n);
                if kids.len() < 2 {
                    self.note("mroot needs a base and an index".to_owned());
                    return Boxx::default();
                }
                let base = self.element(kids[0], style.cramp(), None);
                let index = self.element(kids[1], Style { level: 3, cramped: false }, None);
                self.radical(base, Some(index), style)
            }
            "msub" | "msup" | "msubsup" => self.sub_sup(n, style),
            "munder" | "mover" | "munderover" => self.under_over(n, style),
            "mmultiscripts" => self.multiscripts(n, style),
            "mtable" => self.table(n, style),
            "mfenced" => self.fenced(n, style),
            "menclose" => self.enclose(n, style),
            "mglyph" | "annotation" | "annotation-xml" | "none" | "mprescripts" => Boxx::default(),
            other => {
                self.note(format!("unsupported element <{other}> laid out as a row"));
                let kids = self.children_of(n);
                self.row(&kids, style)
            }
        }
    }

    fn padded(&mut self, n: &Node, b: &mut Boxx) {
        let size = |key: &str, from: f64| -> Option<f64> {
            let v = n.attr(key)?;
            let (sign, rest) = match v.as_bytes().first()? {
                b'+' => (1, &v[1..]),
                b'-' => (-1, &v[1..]),
                _ => (0, v),
            };
            let rel = rest.ends_with('%');
            let value = if rel { rest.trim_end_matches('%').trim().parse::<f64>().ok()? / 100.0 * from } else { length(rest)? };
            Some(match sign { 0 => value, s => from + f64::from(s) * value })
        };
        let (w0, h0, d0) = (b.w, b.h, b.d);
        let lspace = size("lspace", w0).unwrap_or(0.0);
        let voffset = size("voffset", 0.0).unwrap_or(0.0);
        if let Some(w) = size("width", w0) {
            b.w = w;
        }
        if let Some(h) = size("height", h0) {
            b.h = h;
        }
        if let Some(d) = size("depth", d0) {
            b.d = d;
        }
        if lspace != 0.0 || voffset != 0.0 {
            for it in &mut b.items {
                *it = it.shifted(lspace, voffset);
            }
            b.w += lspace;
        }
    }
}
