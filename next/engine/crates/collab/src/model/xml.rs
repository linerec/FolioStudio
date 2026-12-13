//! Restricted XML fragments accepted from a participant. No resolver or file access.
use crate::store::blobs::Digest;
use folio_edit::xml::Index;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Assets = BTreeMap<String, Digest>;
pub const MAX_BYTES: usize = 4 << 20;
const MAX_ELEMENTS: usize = 32_768;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum XmlError {
    Size,
    Depth,
    Elements,
    Syntax,
    Declaration,
    Entity,
    Element,
    Attribute,
    Link,
    Identity,
}

/// The roots a participant object can have: a page item (`ObjectIndex` rows) or a story part.
const ROOTS: &[&str] = &[
    "Rectangle", "Oval", "Polygon", "GraphicLine", "TextFrame", "Group", "Button", "MultiStateObject", "FormField",
    "EPSText", "TextPath", "EndnoteTextFrame", "CheckBox", "ComboBox", "ListBox", "RadioButton", "TextBox",
    "SignatureField", "HtmlItem", "Movie", "Sound",
];
/// The largest attribute value or element text a fragment may carry.
pub const MAX_VALUE: usize = 64 << 10;

fn allowed_root(name: &str) -> bool {
    name == "idPkg:Story" || name == "Story" || ROOTS.contains(&name)
}

/// Rule (a): a name the engine's IDML code knows (`vocabulary.tsv`), or a property the text
/// format command writes on a range of text.
fn known_element(name: &str, parent: Option<&str>) -> bool {
    match (name, parent) {
        ("idPkg:Story", p) => p.is_none(),
        ("Story", p) => matches!(p, None | Some("idPkg:Story")),
        (n, None) => ROOTS.contains(&n),
        (n, Some(p)) => {
            super::vocabulary::element(n, Some(p))
                || p == "Properties" && super::text_format::names().contains(n)
                || n == "Properties" && matches!(p, "ParagraphStyleRange" | "CharacterStyleRange")
        }
    }
}

fn known_attribute(tag: &str, name: &str) -> bool {
    super::vocabulary::attribute(name)
        || super::permission::editable(name)
        || tag == "idPkg:Story" && matches!(name, "xmlns:idPkg" | "DOMVersion")
}

/// A value that locates a file or a place: an engine reference scheme (`folio:…-ref/`) or an
/// absolute location (`file:`, a drive, a UNC share, a POSIX root). The same test the working
/// copy applies before a part leaves the host.
pub(crate) fn locates(value: &str) -> bool {
    let v = value.trim_start();
    let b = v.as_bytes();
    v.to_ascii_lowercase().contains("file:")
        || v.contains(":\\")
        || b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
        || v.starts_with("\\\\")
        || v.starts_with('/')
        || ["folio:ref/", "folio:url-ref/", "folio:path-ref/"].iter().any(|s| v.contains(s))
}

/// An attribute whose value is an address by its name (`FilePath`, `…URI`, `…URL`). IDML's
/// empty values (`""`, `$ID/`) locate nothing.
fn address(name: &str, value: &str) -> bool {
    (name.ends_with("URI") || name.ends_with("URL") || name.ends_with("FilePath"))
        && !matches!(value, "" | "$ID/")
}

/// Rule (b): what the host base of the same object vouches for. Names unknown to Folio pass
/// when the base holds them with the same value; an element only as often as the base has it.
struct Base<'a> {
    elements: BTreeMap<(&'a str, Option<&'a str>), usize>,
    attributes: BTreeSet<(&'a str, &'a str, &'a str)>,
    texts: BTreeSet<(&'a str, &'a str)>,
}

impl<'a> Base<'a> {
    fn of(base: Option<(&'a str, &'a Index)>) -> Self {
        let mut b = Base { elements: BTreeMap::new(), attributes: BTreeSet::new(), texts: BTreeSet::new() };
        let Some((xml, ix)) = base else { return b };
        for (i, n) in ix.nodes.iter().enumerate() {
            let tag = &xml[n.name.clone()];
            let parent = n.parent.map(|p| &xml[ix.nodes[p].name.clone()]);
            *b.elements.entry((tag, parent)).or_default() += 1;
            for a in ix.attrs(xml, i) {
                b.attributes.insert((tag, &xml[a.name.0..a.name.1], &xml[a.value.0..a.value.1]));
            }
            if !n.empty && ix.children(i).is_empty() {
                b.texts.insert((tag, xml[n.open_end..n.close_start].trim()));
            }
        }
        b
    }
    fn element(&mut self, tag: &'a str, parent: Option<&'a str>) -> bool {
        self.elements.get_mut(&(tag, parent)).is_some_and(|n| {
            let left = *n > 0;
            *n = n.saturating_sub(1);
            left
        })
    }
}

/// Only the five predefined entities and numeric references to characters XML allows (no
/// control characters but tab and line ends): no entity can name anything else.
fn escaped(text: &str) -> bool {
    text.split('&').skip(1).all(|s| {
        ["amp;", "lt;", "gt;", "quot;", "apos;"].iter().any(|e| s.starts_with(e))
            || s.strip_prefix('#').and_then(|r| r.split_once(';')).is_some_and(|(n, _)| {
                let code = match n.strip_prefix('x') {
                    Some(hex) if (1..=6).contains(&hex.len()) => u32::from_str_radix(hex, 16).ok(),
                    None if (1..=7).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) => n.parse().ok(),
                    _ => None,
                };
                code.and_then(char::from_u32).is_some_and(|c| {
                    !(c < ' ' && !matches!(c, '\n' | '\r' | '\t') || matches!(c, '\u{fffe}' | '\u{ffff}'))
                })
            })
    })
}

/// The special characters of IDML text (`<?ACE 18?>`: the page number): the only processing
/// instructions allowed after the root starts.
fn special_characters_only(rest: &str) -> bool {
    rest.match_indices("<?").all(|(at, _)| {
        rest[at + 2..].split_once("?>").is_some_and(|(body, _)| {
            body.strip_prefix("ACE ").is_some_and(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

/// Text may stand in `Content` and in a typed IDML property value (`<Leading type="unit">`).
/// A special character (`<?ACE n?>`) only in `Content`.
fn text_ok(tag: &str, typed: bool, text: &str) -> bool {
    tag == "Content" || text.trim().is_empty() || typed && !text.contains("<?")
}

/// Checks a fragment a participant sent (5.1). The structure limits are fixed; the names are
/// those Folio knows (`vocabulary.tsv`, rule a) or those the host `base` of the same object
/// already has with the same value (rule b). Values that locate files keep the strict rules:
/// `LinkResourceURI` names a verified asset, and any other address must equal the base.
pub fn validate(
    xml: &str,
    id: &str,
    assets: &Assets,
    base: Option<(&str, &Index)>,
) -> Result<Index, XmlError> {
    use XmlError::*;
    if xml.len() > MAX_BYTES {
        return Err(Size);
    }
    if xml
        .bytes()
        .filter(|&b| b == b'<')
        .take(2 * MAX_ELEMENTS + 2)
        .count()
        > 2 * MAX_ELEMENTS + 1
    {
        return Err(Elements);
    }
    if xml.contains("<!") {
        return Err(Declaration);
    }
    if !escaped(xml) {
        return Err(Entity);
    }
    if xml.chars().any(|c| {
        c < ' ' && !matches!(c, '\n' | '\r' | '\t') || matches!(c, '\u{fffe}' | '\u{ffff}')
    }) || xml.contains("]]>")
    {
        return Err(Syntax);
    }
    let ix = Index::scan(xml).map_err(|_| Syntax)?;
    if ix.nodes.len() > MAX_ELEMENTS {
        return Err(Elements);
    }
    let mut roots = ix.roots();
    let root = roots.next().ok_or(Syntax)?;
    let node = &ix.nodes[root];
    let prefix = xml[..node.start].trim_end();
    if roots.next().is_some() || !xml[node.end..].trim().is_empty() {
        return Err(Syntax);
    }
    drop(roots);
    if !matches!(
        prefix,
        "" | "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>"
            | "<?xml version='1.0' encoding='utf-8'?>"
            | "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
            | "<?xml version=\"1.0\"?>"
    ) || !special_characters_only(&xml[node.start..])
    {
        return Err(Declaration);
    }
    let mut vouched = Base::of(base);
    let mut ids = BTreeSet::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        if ix.ancestors(i).take(MAX_DEPTH + 1).count() >= MAX_DEPTH {
            return Err(Depth);
        }
        let tag = &xml[n.name.clone()];
        let parent = n.parent.map(|p| &xml[ix.nodes[p].name.clone()]);
        if !super::vocabulary::well_formed(tag)
            || n.parent.is_none() && !allowed_root(tag)
            || !known_element(tag, parent) && !vouched.element(tag, parent)
        {
            return Err(Element);
        }
        let mut cursor = n.name.end;
        let mut names = BTreeSet::new();
        let mut typed = false;
        for a in ix.attrs(xml, i) {
            let name = &xml[a.name.0..a.name.1];
            let value = &xml[a.value.0..a.value.1];
            let gap = &xml[cursor..a.name.0];
            if gap.is_empty()
                || !gap.trim().is_empty()
                || xml[a.name.1..a.value.0 - 1].trim() != "="
                || value.contains('<')
            {
                return Err(Syntax);
            }
            let same = vouched.attributes.contains(&(tag, name, value));
            if !super::vocabulary::well_formed(name)
                || value.len() > MAX_VALUE
                || !names.insert(name)
                || !(known_attribute(tag, name) || same)
            {
                return Err(Attribute);
            }
            typed |= name == "type";
            if name == "Self" && (value.is_empty() || !ids.insert(value)) {
                return Err(Identity);
            }
            if name == "LinkResourceURI" {
                if !value.strip_prefix("folio:ref/").is_some_and(|key| {
                    key.strip_prefix('r')
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_hexdigit()))
                        && assets.contains_key(key)
                }) {
                    return Err(Link);
                }
            } else if (address(name, value) || locates(value)) && !same && !name.starts_with("xmlns") {
                return Err(Link);
            }
            cursor = a.value.1 + 1;
        }
        if !xml[cursor..n.open_end - if n.empty { 2 } else { 1 }]
            .trim()
            .is_empty()
        {
            return Err(Syntax);
        }
        if tag == "idPkg:Story"
            && ix.attr(xml, i, "xmlns:idPkg")
                != Some("http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging")
        {
            return Err(Attribute);
        }
        if tag == "Link" && !names.contains("LinkResourceURI") {
            return Err(Link);
        }
        let mut pos = n.open_end;
        for &c in ix.children(i) {
            if !text_ok(tag, typed, &xml[pos..ix.nodes[c].start]) {
                return Err(Syntax);
            }
            pos = ix.nodes[c].end;
        }
        let tail = &xml[pos..n.close_start];
        if !text_ok(tag, typed, tail) {
            return Err(Syntax);
        }
        if tag != "Content" && !n.empty && ix.children(i).is_empty() {
            let text = tail.trim();
            if text.len() > MAX_VALUE {
                return Err(Attribute);
            }
            if locates(text) && !vouched.texts.contains(&(tag, text)) {
                return Err(Link);
            }
        }
    }
    let identity = if &xml[node.name.clone()] == "idPkg:Story" {
        let [story] = ix.children(root) else {
            return Err(Identity);
        };
        *story
    } else {
        root
    };
    if ix.attr(xml, identity, "Self") != Some(id) {
        return Err(Identity);
    }
    Ok(ix)
}

/// Only the references named in this validated fragment are read from the host store.
pub(super) fn links_available(
    xml: &str,
    ix: &Index,
    assets: &Assets,
    store: &dyn crate::store::blobs::BlobStore,
) -> bool {
    let mut checked = BTreeSet::new();
    ix.nodes
        .iter()
        .enumerate()
        .filter_map(|(i, _)| ix.attr(xml, i, "LinkResourceURI"))
        .all(|uri| {
            uri.strip_prefix("folio:ref/")
                .and_then(|key| assets.get(key))
                .is_some_and(|key| {
                    !checked.insert(key) || store.contains_verified(key)
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragment_limits_and_asset_identity() {
        let assets = Assets::from([("r1".into(), Digest::of(b"image"))]);
        let link = r#"<Rectangle Self="u1"><Image><Link LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#;
        assert!(validate(link, "u1", &assets, None).is_ok());
        assert_eq!(
            validate(link, "u1", &Assets::new(), None).unwrap_err(),
            XmlError::Link
        );
        for bad in [
            link.replace("folio:ref/r1", "file:///x"),
            link.replace("<Link ", "<Link hint=\"x\" "),
            format!("<!DOCTYPE x>{link}"),
            link.replace("u1", "&custom;"),
            link.replace("Self=", "Self bad="),
            format!("junk{link}"),
            link.replace("LinkResourceURI", "ExternalURI"),
        ] {
            assert!(validate(&bad, "u1", &assets, None).is_err());
        }
        let deep = format!(
            "<Group Self=\"u1\">{}{}</Group>",
            "<Group>".repeat(65),
            "</Group>".repeat(65)
        );
        assert_eq!(validate(&deep, "u1", &assets, None).unwrap_err(), XmlError::Depth);
        assert_eq!(
            validate(&" ".repeat(MAX_BYTES + 1), "u1", &assets, None).unwrap_err(),
            XmlError::Size
        );
    }

    fn check(xml: &str, base: Option<&str>) -> Result<(), XmlError> {
        let assets = Assets::from([("r1".into(), Digest::of(b"image"))]);
        let base = base.map(|b| (b, Index::scan(b).unwrap()));
        validate(xml, "u1", &assets, base.as_ref().map(|(b, ix)| (*b, ix))).map(|_| ())
    }

    /// Rule (b): a name Folio does not know passes only as the host base of the same object
    /// has it, with the same value; a changed value or a new unknown name is refused.
    #[test]
    fn unknown_names_pass_only_as_the_base_has_them() {
        let base = r#"<Rectangle Self="u1" ZzVendorFlag="7"><ZzVendorData ZzMode="a"/></Rectangle>"#;
        assert_eq!(check(base, Some(base)), Ok(()));
        assert_eq!(check(base, None), Err(XmlError::Attribute));
        let moved = base.replace("Self=\"u1\"", "Self=\"u1\" ItemTransform=\"1 0 0 1 5 5\"");
        assert_eq!(check(&moved, Some(base)), Ok(()));
        assert_eq!(check(&base.replace("\"7\"", "\"8\""), Some(base)), Err(XmlError::Attribute));
        assert_eq!(check(&base.replace("ZzMode=\"a\"", "ZzMode=\"b\""), Some(base)), Err(XmlError::Attribute));
        assert_eq!(check(&base.replace("ZzVendorFlag", "ZzOther"), Some(base)), Err(XmlError::Attribute));
        let twice = base.replace("<ZzVendorData ZzMode=\"a\"/>", "<ZzVendorData ZzMode=\"a\"/><ZzVendorData ZzMode=\"a\"/>");
        assert_eq!(check(&twice, Some(base)), Err(XmlError::Element));
        let other = base.replace("<ZzVendorData", "<ZzNew");
        assert_eq!(check(&other, Some(base)), Err(XmlError::Element));
        // Folio's own names need no base: what the editor writes on a new object.
        let made = r#"<Rectangle Self="u1" FillColor="Color/Black" TopLeftCornerOption="RoundedCorner" TopLeftCornerRadius="12"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/></PathPointArray></GeometryPathType></PathGeometry></Properties><TransparencySetting><DropShadowSetting Mode="Drop" Distance="7"/></TransparencySetting><TextWrapPreference TextWrapMode="BoundingBoxTextWrap"/></Rectangle>"#;
        assert_eq!(check(made, None), Ok(()));
    }

    #[test]
    fn names_and_values_have_limits() {
        let long = format!(r#"<Rectangle Self="u1" {}="1"/>"#, "A".repeat(65));
        assert_eq!(check(&long, Some(&long)), Err(XmlError::Attribute));
        let big = format!(r#"<Rectangle Self="u1" Name="{}"/>"#, "x".repeat(MAX_VALUE + 1));
        assert_eq!(check(&big, Some(&big)), Err(XmlError::Attribute));
        let odd = r#"<Rectangle Self="u1" na-me="1"/>"#;
        assert!(check(odd, Some(odd)).is_err());
    }

    /// Rule 3: addresses keep the strict rules. Any value that locates a file or a place
    /// passes only unchanged from the base; a new absolute path is refused anywhere.
    #[test]
    fn addresses_only_as_the_base_has_them() {
        let base = r#"<Rectangle Self="u1" Name="a"><Image AssetURL="$ID/" ZzMovieFilePath="folio:path-ref/r2"><Link LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#;
        assert_eq!(check(base, Some(base)), Ok(()));
        assert_eq!(check(&base.replace("r2", "r3"), Some(base)), Err(XmlError::Attribute));
        assert_eq!(check(&base.replace("folio:ref/r1", "folio:ref/r9"), Some(base)), Err(XmlError::Link));
        for absolute in ["file:///C:/x.png", "C:/x.png", "C:\\x.png", "\\\\nas\\x.png", "/Users/x.png", "folio:url-ref/r4"] {
            let named = base.replace("Name=\"a\"", &format!("Name=\"{absolute}\""));
            assert_eq!(check(&named, Some(base)), Err(XmlError::Link), "{absolute}");
        }
        let url = r#"<Rectangle Self="u1"><Properties><ZzURL type="string">https://example.com</ZzURL></Properties></Rectangle>"#;
        assert!(check(url, None).is_err());
        let typed = r#"<Rectangle Self="u1"><Properties><Label type="string">x</Label></Properties></Rectangle>"#;
        assert!(check(typed, None).is_err(), "stripped names are not in the vocabulary");
        let path = r#"<TextFrame Self="u1"><Properties><Leading type="unit">/etc/passwd</Leading></Properties></TextFrame>"#;
        assert!(check(path, None).is_err());
    }

    /// IDML text: character references and the special characters (`<?ACE n?>`) inside
    /// `Content`; nothing else.
    #[test]
    fn idml_text_specials() {
        let story = |content: &str| {
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="20.0"><Story Self="u1"><ParagraphStyleRange><CharacterStyleRange><Content>{content}</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
            )
        };
        for ok in ["a&#x9;b", "&#9;&#xA;", "<?ACE 18?>", "x<?ACE 4?>&#x9;y", "&#x1F600;"] {
            assert_eq!(check(&story(ok), None), Ok(()), "{ok}");
        }
        for (bad, err) in [
            ("&#x1;", XmlError::Entity),
            ("&#0;", XmlError::Entity),
            ("&#xD800;", XmlError::Entity),
            ("&#xFFFE;", XmlError::Entity),
            ("&#x110000;", XmlError::Entity),
            ("&#12345678;", XmlError::Entity),
            ("&ent;", XmlError::Entity),
            ("<?php x?>", XmlError::Declaration),
            ("<?ACE x?>", XmlError::Declaration),
            ("<?ACE 1234?>", XmlError::Declaration),
        ] {
            assert_eq!(check(&story(bad), None), Err(err), "{bad}");
        }
        let outside = story("a").replace("<Content>", "<?ACE 4?><Content>");
        assert_eq!(check(&outside, None), Err(XmlError::Syntax));
    }

    /// Rule 1: the structure limits stay as they were, whatever the base vouches for.
    #[test]
    fn structure_attacks_are_refused_even_with_a_base() {
        let base = r#"<Rectangle Self="u1"><ZzData/></Rectangle>"#;
        let many = format!(r#"<Rectangle Self="u1">{}</Rectangle>"#, "<ZzData/>".repeat(MAX_ELEMENTS + 1));
        assert_eq!(check(&many, Some(&many)), Err(XmlError::Elements));
        let deep = format!(r#"<Rectangle Self="u1">{}{}</Rectangle>"#, "<Group>".repeat(70), "</Group>".repeat(70));
        assert_eq!(check(&deep, Some(&deep)), Err(XmlError::Depth));
        for (bad, err) in [
            (format!("<!DOCTYPE x [<!ENTITY e \"x\">]>{base}"), XmlError::Declaration),
            (base.replace("<ZzData/>", "<![CDATA[x]]>"), XmlError::Declaration),
            (base.replace("<ZzData/>", "<!-- x -->"), XmlError::Declaration),
            (format!("{base}<?x?>"), XmlError::Syntax),
            (base.replace("<ZzData/>", "<?x?>"), XmlError::Declaration),
            (base.replace("<ZzData/>", "\u{1}"), XmlError::Syntax),
            (format!("{base}{base}"), XmlError::Syntax),
            (base.replace("Self=\"u1\"", "Self=\"u1\" Name=\"<\""), XmlError::Syntax),
            (base.replace("<ZzData/>", "<ZzData Self=\"u1\"/>"), XmlError::Identity),
            (base.replace("u1", "u2"), XmlError::Identity),
            (format!("<ZzRoot Self=\"u1\"/>"), XmlError::Element),
        ] {
            assert_eq!(check(&bad, Some(&bad)), Err(err), "{bad}");
        }
        let huge = format!(r#"<Rectangle Self="u1" Name="{}"/>"#, "x".repeat(MAX_BYTES));
        assert_eq!(check(&huge, Some(&huge)), Err(XmlError::Size));
    }
}
