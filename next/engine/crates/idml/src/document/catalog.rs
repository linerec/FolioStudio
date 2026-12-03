//! Layer, variable, font, swatch and style catalogs in package order.

use crate::color;
use crate::items;
use crate::props::{Props, clean_name};
use crate::xml::Element;
use folio_model::{FontInfo, Layer};
use std::collections::{BTreeMap, HashSet};

/// Layers in designmap order, from bottom to top.
pub(super) fn layers(dm: &Element<'_>) -> Vec<Layer> {
    dm.children_named("Layer")
        .enumerate()
        .map(|(i, l)| Layer {
            id: l.attr("Self").unwrap_or_default().to_owned(),
            name: l.attr("Name").map(|n| clean_name(n).to_owned()).unwrap_or_default(),
            visible: l.attr("Visible") != Some("false"),
            printable: l.attr("Printable") != Some("false"),
            order: i,
            locked: l.attr("Locked") == Some("true"),
            color: l.get("LayerColor").and_then(items::ui_color).unwrap_or_default(),
            show_guides: l.attr("ShowGuides") != Some("false"),
            lock_guides: l.attr("LockGuides") == Some("true"),
        })
        .collect()
}

/// The designmap's `TextVariable`s with their options (`MatchParagraphStylePreference`, `PageNumberVariablePreference`, …).
pub(super) fn text_variables(dm: &Element<'_>) -> BTreeMap<String, folio_model::VariableDef> {
    let mut out = BTreeMap::new();
    for v in dm.children_named("TextVariable") {
        let Some(id) = v.attr("Self") else { continue };
        let mut d = folio_model::VariableDef { id: id.to_owned(), name: v.attr("Name").unwrap_or_default().to_owned(), kind: v.attr("VariableType").unwrap_or_default().to_owned(), ..Default::default() };
        for p in v.elements().filter(|p| p.name.ends_with("VariablePreference") || p.name.ends_with("StylePreference")) {
            let a = |k: &str| p.attr(k).unwrap_or_default().to_owned();
            d.text_before = a("TextBefore");
            d.text_after = a("TextAfter");
            match p.name {
                "MatchParagraphStylePreference" => d.style = a("AppliedParagraphStyle"),
                "MatchCharacterStylePreference" => d.style = a("AppliedCharacterStyle"),
                "PageNumberVariablePreference" => d.scope = a("Scope"),
                _ => {}
            }
            // every setting as the file has it (the Define dialog shows and edits them), a custom text's contents among them
            d.settings = p.attrs.iter().map(|(k, v)| ((*k).to_owned(), v.to_string())).collect();
            if let Some(c) = p.child("Properties").and_then(|pr| pr.child("Contents")) {
                d.settings.insert("Contents".into(), c.text().trim().to_owned());
            }
            if p.name.starts_with("Match") {
                d.search = a("SearchStrategy");
                d.change_case = a("ChangeCase");
                d.delete_end_punctuation = p.attr("DeleteEndPunctuation") == Some("true");
            }
        }
        out.insert(d.id.clone(), d);
    }
    out
}

pub(super) fn fonts(roots: &[&Element<'_>]) -> Vec<FontInfo> {
    let mut found = Vec::new();
    for r in roots {
        r.descendants_named("Font", &mut found);
    }
    found
        .into_iter()
        .map(|f| {
            let a = |k: &str| f.attr(k).unwrap_or_default().to_owned();
            FontInfo {
                family: a("FontFamily"),
                style: a("FontStyleName"),
                postscript_name: a("PostScriptName"),
                full_name: a("FullName"),
                font_type: a("FontType"),
                version: a("Version"),
                status: a("Status"),
                writing_script: f.attr("WritingScript").and_then(|v| v.trim().parse().ok()),
            }
        })
        .collect()
}

/// The Swatches panel order (`Document::swatch_order`): the designmap's colour groups (the
/// root group first) list the panel's swatches; without them, the visible swatches of
/// Graphic.xml in order, None, Registration, Paper and Black first. Only swatches and
/// gradients the document read are listed.
pub(super) fn swatch_order(dm: &Element<'_>, graphic: &[&Element<'_>], colors: &color::Colors) -> Vec<String> {
    let known = |id: &str| colors.swatches.contains_key(id) || colors.gradients.contains_key(id);
    let mut groups: Vec<&Element<'_>> = dm.children_named("ColorGroup").collect();
    // The root group first, the others in their order.
    groups.sort_by_key(|g| g.attr("IsRootColorGroup") != Some("true"));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for g in &groups {
        for s in g.children_named("ColorGroupSwatch") {
            if let Some(id) = s.attr("SwatchItemRef").filter(|id| known(id))
                && seen.insert(id)
            {
                out.push(id.to_owned());
            }
        }
    }
    if !groups.is_empty() {
        return out;
    }
    const FIRST: [&str; 4] = ["Swatch/None", "Color/Registration", "Color/Paper", "Color/Black"];
    let mut listed: Vec<&str> = Vec::new();
    for r in graphic {
        for e in r.elements() {
            if matches!(e.name, "Color" | "Swatch" | "Tint" | "MixedInk" | "Gradient")
                && e.attr("Visible") != Some("false")
                && let Some(id) = e.attr("Self").filter(|id| known(id))
            {
                listed.push(id);
            }
        }
    }
    for id in FIRST.iter().copied().filter(|f| listed.contains(f)).chain(listed.iter().copied().filter(|id| !FIRST.contains(id))) {
        if seen.insert(id) {
            out.push(id.to_owned());
        }
    }
    out
}

/// Paragraph, character and object styles in Styles.xml order with their style groups.
pub(super) fn style_catalog(roots: &[&Element<'_>]) -> folio_model::StyleCatalog {
    fn walk(group: &Element<'_>, style: &str, sub: &str, path: &mut Vec<String>, out: &mut Vec<folio_model::StyleEntry>, groups: &mut Vec<String>) {
        for c in group.elements() {
            if c.name == style {
                let id = c.attr("Self").unwrap_or_default();
                let name = c.attr("Name").map(str::to_owned).unwrap_or_else(|| id.split_once('/').map_or(id, |(_, n)| n).to_owned());
                let (mut based_on, mut settings) = (String::new(), std::collections::BTreeMap::new());
                if style == "CellStyle" || style == "TableStyle" {
                    based_on = c.child("Properties").and_then(|p| p.child("BasedOn")).map(|b| b.text().trim().to_owned()).filter(|b| !b.is_empty() && !b.starts_with("$ID/"))
                        .map(|b| if b.starts_with(style) { b } else { format!("{style}/{b}") }).unwrap_or_default();
                    settings = c.attrs.iter().filter(|(k, _)| !matches!(*k, "Self" | "Name" | "KeyboardShortcut" | "ExtendedKeyboardShortcut")).map(|(k, v)| ((*k).to_owned(), v.to_string())).collect();
                }
                out.push(folio_model::StyleEntry { id: id.to_owned(), name, group: path.clone(), based_on, settings });
            } else if c.name == sub {
                // a group in a group is named with the groups before it ("$ID/Grp:Sub"): its own name is the last part
                let name = c.attr("Name").unwrap_or_default();
                path.push(if path.is_empty() { name } else { name.rsplit(':').next().unwrap_or(name) }.to_owned());
                groups.push(c.attr("Self").unwrap_or_default().to_owned());
                walk(c, style, sub, path, out, groups);
                path.pop();
            }
        }
    }
    let mut cat = folio_model::StyleCatalog::default();
    for r in roots {
        for g in r.elements() {
            let (style, sub, out, groups) = match g.name {
                "RootParagraphStyleGroup" => ("ParagraphStyle", "ParagraphStyleGroup", &mut cat.paragraph, &mut cat.paragraph_groups),
                "RootCharacterStyleGroup" => ("CharacterStyle", "CharacterStyleGroup", &mut cat.character, &mut cat.character_groups),
                "RootObjectStyleGroup" => ("ObjectStyle", "ObjectStyleGroup", &mut cat.object, &mut cat.object_groups),
                "RootCellStyleGroup" => ("CellStyle", "CellStyleGroup", &mut cat.cell, &mut cat.cell_groups),
                "RootTableStyleGroup" => ("TableStyle", "TableStyleGroup", &mut cat.table, &mut cat.table_groups),
                _ => continue,
            };
            walk(g, style, sub, &mut Vec::new(), out, groups);
        }
    }
    cat
}
