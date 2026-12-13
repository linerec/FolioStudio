//! Which parts of an object a permission may change (design 7.6). `permissions.tsv` lists the
//! editable names; everything else is protected and must stay as the host issued it.
//!
//! Both sides are reduced to a skeleton: the protected elements in document order with their
//! depth, their protected attributes and their text. Editable values are checked (a known
//! style, swatch, layer or font; finite numbers) and then masked, editable subtrees are left
//! out, and the text flow (paragraph and character ranges, content, breaks, tracked changes)
//! contributes nothing but its checked formatting. The change is permitted when both
//! skeletons are equal: a table, footnote, hyperlink source or anchored object therefore keeps
//! its place in the order and every protected value, while the text around it is free.
use super::{space::Permission, xml::Assets};
use folio_edit::xml::Index;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Only changed fields are granted. Masking allowed values leaves a byte-exact
/// representation of everything the participant has to preserve.
#[derive(Default, Clone)]
pub struct Resources {
    pub styles: BTreeSet<String>,
    pub layers: BTreeSet<String>,
    pub assets: Assets,
    /// Swatch ids the host document defines (Graphic.xml): fill, stroke and text colours.
    pub swatches: BTreeSet<String>,
    /// Font families the host document declares (Fonts.xml): `AppliedFont` values.
    pub fonts: BTreeSet<String>,
}

impl Resources {
    /// Adds the swatches, object styles and font families of the host document parts. A
    /// participant may apply these; it cannot define new ones (7.6, 7.12).
    pub fn with_document(mut self, parts: &BTreeMap<String, String>) -> Self {
        if let Some(t) = parts.get("Resources/Graphic.xml")
            && let Ok(ix) = Index::scan(t)
        {
            for i in 0..ix.nodes.len() {
                if matches!(ix.local(t, i), "Color" | "Tint" | "Gradient" | "MixedInk" | "Swatch")
                    && let Some(id) = ix.value(t, i, "Self")
                {
                    self.swatches.insert(id);
                }
            }
        }
        if let Some(t) = parts.get("Resources/Styles.xml")
            && let Ok(ix) = Index::scan(t)
        {
            for i in 0..ix.nodes.len() {
                if ix.local(t, i) == "ObjectStyle"
                    && let Some(id) = ix.value(t, i, "Self")
                {
                    self.styles.insert(id);
                }
            }
        }
        if let Some(t) = parts.get("Resources/Fonts.xml")
            && let Ok(ix) = Index::scan(t)
        {
            for i in 0..ix.nodes.len() {
                if ix.local(t, i) == "FontFamily"
                    && let Some(name) = ix.value(t, i, "Name")
                {
                    self.fonts.insert(name);
                }
            }
        }
        self
    }
}

struct Table {
    range: BTreeSet<&'static str>,
    format: BTreeSet<String>,
    change: BTreeSet<&'static str>,
    images: BTreeSet<(&'static str, &'static str)>,
    layout: BTreeSet<&'static str>,
    subtree: BTreeSet<&'static str>,
}

const TABLE: &str = include_str!("permissions.tsv");
/// Page items: a layout attribute applies to them and to everything inside them.
const ITEMS: &[&str] = &[
    "Rectangle", "Oval", "Polygon", "GraphicLine", "TextFrame", "Group", "Button", "MultiStateObject",
    "FormField", "EPSText", "TextPath", "EndnoteTextFrame",
];

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = Table {
            range: BTreeSet::new(),
            format: BTreeSet::new(),
            change: BTreeSet::new(),
            images: BTreeSet::new(),
            layout: BTreeSet::new(),
            subtree: BTreeSet::new(),
        };
        for line in TABLE.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let mut cols = line.splitn(3, '\t');
            let (who, kind, names) = (cols.next(), cols.next(), cols.next().unwrap_or(""));
            let names = names.split(' ').filter(|s| !s.is_empty());
            match (who, kind) {
                (Some("text"), Some("range")) => t.range.extend(names),
                (Some("text"), Some("format")) => {
                    for n in names {
                        if n == "@engine" {
                            t.format.extend(super::text_format::names().iter().cloned());
                        } else {
                            t.format.insert(n.to_owned());
                        }
                    }
                }
                (Some("text"), Some("change")) => t.change.extend(names),
                (Some("images"), Some("attribute")) => {
                    t.images.extend(names.filter_map(|n| n.split_once(':')))
                }
                (Some("layout"), Some("attribute")) => t.layout.extend(names),
                (Some("layout"), Some("subtree")) => t.subtree.extend(names),
                _ => panic!("permissions.tsv: {line}"),
            }
        }
        t
    })
}

/// The attribute names a permission may change: names the editor writes, so the vocabulary
/// knows them even before a document uses them.
pub(super) fn editable(name: &str) -> bool {
    let t = table();
    t.layout.contains(name) || t.format.contains(name) || t.change.contains(name) || t.images.iter().any(|(_, a)| *a == name)
}

pub(super) fn numbers(value: &str, count: usize) -> bool {
    let mut values = value.split_ascii_whitespace();
    (0..count).all(|_| {
        values
            .next()
            .is_some_and(|v| v.parse::<f64>().is_ok_and(f64::is_finite))
    }) && values.next().is_none()
}

fn number(value: &str) -> Option<f64> {
    value.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The value check of an editable attribute: references name what the host defines,
/// numbers are finite and in range, other values are short plain text.
fn valid(name: &str, value: &str, resources: &Resources) -> bool {
    match name {
        "AppliedParagraphStyle" => value.starts_with("ParagraphStyle/") && resources.styles.contains(value),
        "AppliedCharacterStyle" => value.starts_with("CharacterStyle/") && resources.styles.contains(value),
        "ItemLayer" => resources.layers.contains(value),
        "LinkResourceURI" => true, // checked by xml::validate against the verified assets
        "FillColor" | "StrokeColor" | "GapColor" | "UnderlineColor" | "StrikeThroughColor" | "UnderlineGapColor"
        | "StrikeThroughGapColor" => resources.swatches.contains(value),
        "ItemTransform" => numbers(value, 6),
        "Anchor" | "LeftDirection" | "RightDirection" | "GradientFillStart" | "GradientStrokeStart" => {
            numbers(value, 2)
        }
        "Leading" if value == "Auto" => true,
        "PointSize" | "Leading" => number(value).is_some_and(|n| n > 0. && n <= 1296.),
        "Tracking" => value.parse::<i32>().is_ok_and(|n| (-1000..=10000).contains(&n)),
        "StrokeWeight" | "MiterLimit" => number(value).is_some_and(|n| (0. ..=1000.).contains(&n)),
        "FillTint" | "StrokeTint" | "GapTint" => number(value).is_some_and(|n| n == -1. || (0. ..=100.).contains(&n)),
        "StrokeDashAndGap" => value.split_ascii_whitespace().all(|v| number(v).is_some_and(|n| n >= 0.)),
        "StrokeType" => value.starts_with("StrokeStyle/") && value.len() <= 256,
        n if n.starts_with("Gradient") || n.ends_with("CornerRadius") || n.ends_with("ArrowHeadScale") => {
            number(value).is_some()
        }
        _ => value.len() <= 1024 && !value.chars().any(char::is_control),
    }
}

/// What the base already has. Text may be rearranged freely, so a range attribute or a
/// property value the base text has is accepted anywhere in the text (`text`); an editable
/// value is accepted when the base has it on any element (`values`) or when it is valid.
struct Known {
    text: BTreeSet<(String, String)>,
    values: BTreeSet<(String, String)>,
}

fn known(xml: &str, ix: &Index) -> Known {
    let t = table();
    let mut k = Known { text: BTreeSet::new(), values: BTreeSet::new() };
    for (i, n) in ix.nodes.iter().enumerate() {
        let tag = ix.local(xml, i);
        let pairs = ix.attrs(xml, i).into_iter().map(|a| {
            (xml[a.name.0..a.name.1].to_owned(), xml[a.value.0..a.value.1].to_owned())
        });
        if t.range.contains(tag) {
            k.text.extend(pairs.clone());
        } else if format_property(xml, ix, i) {
            k.text.insert((format!("<{tag}"), xml[n.open_end..n.close_start].to_owned()));
        }
        k.values.extend(pairs);
    }
    k
}

/// A property element of a paragraph or character range (`<Properties><Leading …>`).
fn format_property(xml: &str, ix: &Index, i: usize) -> bool {
    ix.nodes[i].parent.is_some_and(|p| {
        ix.local(xml, p) == "Properties"
            && ix.nodes[p].parent.is_some_and(|g| matches!(ix.local(xml, g), "ParagraphStyleRange" | "CharacterStyleRange"))
    })
}

fn skeleton(
    xml: &str,
    ix: &Index,
    permission: Permission,
    resources: &Resources,
    known: &Known,
) -> Option<String> {
    let t = table();
    let layout = permission == Permission::Layout;
    let images = permission != Permission::Text;
    let mut out = String::with_capacity(xml.len() / 2);
    let mut skip_until = 0;
    for (i, n) in ix.nodes.iter().enumerate() {
        if n.start < skip_until {
            continue;
        }
        let tag = ix.local(xml, i);
        if t.range.contains(tag) {
            for a in ix.attrs(xml, i) {
                let (k, v) = (&xml[a.name.0..a.name.1], &xml[a.value.0..a.value.1]);
                let editable = if tag == "Change" { t.change.contains(k) } else { t.format.contains(k) };
                if !(known.text.contains(&(k.to_owned(), v.to_owned())) || editable && valid(k, v, resources)) {
                    return None;
                }
            }
            continue;
        }
        if tag == "Properties" && n.parent.is_some_and(|p| t.range.contains(ix.local(xml, p))) {
            continue;
        }
        if format_property(xml, ix, i) {
            let inner = &xml[n.open_end..n.close_start];
            let value = folio_edit::xml::unescape(inner.trim());
            let ok = known.text.contains(&(format!("<{tag}"), inner.to_owned()))
                || t.format.contains(tag)
                    && match tag {
                        "AppliedFont" => resources.fonts.contains(&value),
                        // a list (tab stops, insets): its records were checked by xml::validate
                        _ if !ix.children(i).is_empty() => true,
                        _ => valid(tag, &value, resources),
                    };
            if !ok {
                return None;
            }
            skip_until = n.end;
            continue;
        }
        let in_item = std::iter::once(i)
            .chain(ix.ancestors(i))
            .any(|a| ITEMS.contains(&ix.local(xml, a)));
        if layout && in_item && t.subtree.contains(tag) {
            skip_until = n.end;
            continue;
        }
        // A protected element: its depth among protected elements, name, attributes, text.
        let depth = ix.ancestors(i).filter(|&a| !t.range.contains(ix.local(xml, a))).count();
        out.push_str(&format!("\n{depth}<{tag}"));
        for a in ix.attrs(xml, i) {
            let (k, v) = (&xml[a.name.0..a.name.1], &xml[a.value.0..a.value.1]);
            let editable = images && t.images.contains(&(tag, k)) || layout && in_item && t.layout.contains(k);
            if editable {
                if !(known.values.contains(&(k.to_owned(), v.to_owned())) || valid(k, v, resources)) {
                    return None;
                }
                // an editable value may be set, changed or cleared: it is left out
                continue;
            }
            out.push_str(&format!(" {k}={v:?}"));
        }
        out.push('>');
        if !n.empty && ix.children(i).is_empty() {
            out.push_str(xml[n.open_end..n.close_start].trim());
        }
    }
    Some(out)
}

pub fn permits(
    before: (&str, &Index),
    after: (&str, &Index),
    permission: Permission,
    resources: &Resources,
) -> bool {
    let known = known(before.0, before.1);
    skeleton(before.0, before.1, permission, resources, &known).is_some_and(|b| {
        skeleton(after.0, after.1, permission, resources, &known).as_ref() == Some(&b)
    })
}

#[cfg(test)]
mod tests;
