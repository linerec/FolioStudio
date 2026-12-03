//! MathML token text, alphabet variants and operator glyph selection.

use super::{attr_bool, Boxx, Layout, Style};
use crate::xml::Node;

pub(super) fn is_largeop(c: char) -> bool {
    "\u{2211}\u{220F}\u{2210}\u{222B}\u{222C}\u{222D}\u{222E}\u{222F}\u{2230}\u{22C0}\u{22C1}\u{22C2}\u{22C3}\u{2A00}\u{2A01}\u{2A02}\u{2A04}\u{2A06}".contains(c)
}
pub(super) fn is_integral(c: char) -> bool {
    "\u{222B}\u{222C}\u{222D}\u{222E}\u{222F}\u{2230}".contains(c)
}

pub(super) fn op_char(text: &str) -> char {
    let mut it = text.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => c,
        _ => '\0',
    }
}

pub(super) fn map_op(c: char) -> char {
    match c {
        '-' => '\u{2212}',
        '*' => '\u{2217}',
        '\'' => '\u{2032}',
        _ => c,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    Normal,
    Italic,
    Bold,
    BoldItalic,
    DoubleStruck,
    Script,
    Fraktur,
    Sans,
    Mono,
}

fn parse_variant(s: &str) -> Option<Variant> {
    Some(match s {
        "normal" => Variant::Normal,
        "italic" => Variant::Italic,
        "bold" => Variant::Bold,
        "bold-italic" => Variant::BoldItalic,
        "double-struck" => Variant::DoubleStruck,
        "script" | "bold-script" => Variant::Script,
        "fraktur" | "bold-fraktur" => Variant::Fraktur,
        "sans-serif" | "bold-sans-serif" | "sans-serif-italic" | "sans-serif-bold-italic" => Variant::Sans,
        "monospace" => Variant::Mono,
        _ => return None,
    })
}

/// A letter or digit in a mathematical alphabet (Unicode "Mathematical Alphanumeric Symbols").
fn styled(c: char, v: Variant) -> char {
    let cp = c as u32;
    let (upper, lower, digit): (u32, u32, Option<u32>) = match v {
        Variant::Normal => return c,
        Variant::Italic => (0x1D434, 0x1D44E, None),
        Variant::Bold => (0x1D400, 0x1D41A, Some(0x1D7CE)),
        Variant::BoldItalic => (0x1D468, 0x1D482, None),
        Variant::DoubleStruck => (0x1D538, 0x1D552, Some(0x1D7D8)),
        Variant::Script => (0x1D49C, 0x1D4B6, None),
        Variant::Fraktur => (0x1D504, 0x1D51E, None),
        Variant::Sans => (0x1D5A0, 0x1D5BA, Some(0x1D7E2)),
        Variant::Mono => (0x1D670, 0x1D68A, Some(0x1D7F6)),
    };
    let mapped = match cp {
        0x41..=0x5A => upper + (cp - 0x41),
        0x61..=0x7A => lower + (cp - 0x61),
        0x30..=0x39 => match digit {
            Some(base) => base + (cp - 0x30),
            None => return c,
        },
        // lower-case Greek in math italic
        0x3B1..=0x3C9 if matches!(v, Variant::Italic) => 0x1D6FC + (cp - 0x3B1),
        _ => return c,
    };
    // holes of the alphabets: the letters Unicode took from the Letterlike Symbols block
    let hole = match (v, c) {
        (Variant::Italic, 'h') => Some('\u{210E}'),
        (Variant::Script, 'B') => Some('\u{212C}'),
        (Variant::Script, 'E') => Some('\u{2130}'),
        (Variant::Script, 'F') => Some('\u{2131}'),
        (Variant::Script, 'H') => Some('\u{210B}'),
        (Variant::Script, 'I') => Some('\u{2110}'),
        (Variant::Script, 'L') => Some('\u{2112}'),
        (Variant::Script, 'M') => Some('\u{2133}'),
        (Variant::Script, 'R') => Some('\u{211B}'),
        (Variant::Script, 'e') => Some('\u{212F}'),
        (Variant::Script, 'g') => Some('\u{210A}'),
        (Variant::Script, 'o') => Some('\u{2134}'),
        (Variant::Fraktur, 'C') => Some('\u{212D}'),
        (Variant::Fraktur, 'H') => Some('\u{210C}'),
        (Variant::Fraktur, 'I') => Some('\u{2111}'),
        (Variant::Fraktur, 'R') => Some('\u{211C}'),
        (Variant::Fraktur, 'Z') => Some('\u{2128}'),
        (Variant::DoubleStruck, 'C') => Some('\u{2102}'),
        (Variant::DoubleStruck, 'H') => Some('\u{210D}'),
        (Variant::DoubleStruck, 'N') => Some('\u{2115}'),
        (Variant::DoubleStruck, 'P') => Some('\u{2119}'),
        (Variant::DoubleStruck, 'Q') => Some('\u{211A}'),
        (Variant::DoubleStruck, 'R') => Some('\u{211D}'),
        (Variant::DoubleStruck, 'Z') => Some('\u{2124}'),
        _ => None,
    };
    hole.or_else(|| char::from_u32(mapped)).unwrap_or(c)
}

impl Layout<'_> {
    pub(super) fn token(&mut self, n: &Node, style: Style) -> Boxx {
        let sc = self.scale(style);
        let mut text = n.text();
        let variant = n.attr("mathvariant").and_then(parse_variant);
        match n.name.as_str() {
            "mi" => {
                let single = text.chars().count() == 1;
                let v = variant.unwrap_or_else(|| {
                    let c = text.chars().next().unwrap_or(' ');
                    if single && (c.is_ascii_alphabetic() || ('\u{3B1}'..='\u{3C9}').contains(&c)) { Variant::Italic } else { Variant::Normal }
                });
                self.text_box(&text, sc, |c| styled(c, v))
            }
            "mn" => {
                let v = variant.unwrap_or(Variant::Normal);
                self.text_box(&text, sc, |c| styled(c, v))
            }
            "mtext" => {
                let v = variant.unwrap_or(Variant::Normal);
                text = n.text();
                self.text_box(&text, sc, |c| styled(c, v))
            }
            "ms" => {
                let l = n.attr("lquote").unwrap_or("\"");
                let r = n.attr("rquote").unwrap_or("\"");
                let all = format!("{l}{text}{r}");
                self.text_box(&all, sc, |c| c)
            }
            _ => self.operator(n, style, None),
        }
    }

    /// An `mo`, large or stretched when asked to (`stretch` is the target size along the axis).
    pub(super) fn operator(&mut self, n: &Node, style: Style, stretch: Option<f64>) -> Boxx {
        let sc = self.scale(style);
        let c = op_char(&n.text());
        if c == '\0' {
            let text = n.text();
            return self.text_box(&text, sc, map_op);
        }
        let c = map_op(c);
        let large = attr_bool(n, "largeop").unwrap_or(is_largeop(c));
        if let Some(target) = stretch {
            return self.stretched(c, target, true, sc);
        }
        if large && style.display() {
            let target = self.k.display_op_min * sc;
            let mut b = self.stretched(c, target, true, sc);
            if is_integral(c) {
                // an integral's limits sit beside it; nothing more to do here
                b.ital = b.ital.max(0.0);
            }
            return b;
        }
        if large {
            // text style: the operator's own glyph centred on the axis
            let b = self.glyph_box(c, sc);
            return self.center_on_axis(b, sc);
        }
        self.glyph_box(c, sc)
    }
}
