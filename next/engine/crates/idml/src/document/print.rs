//! Print settings, ink definitions and mixed inks.

use crate::props::{self, Props, clean_name};
use crate::xml::Element;

/// Bleed, slug and black overprint (`DocumentPreference`), colour profiles (designmap) and the
/// Ink Manager's inks (Graphic.xml `Ink`).
pub(super) fn read(dm: &Element<'_>, prefs: &[&Element<'_>], graphic: &[&Element<'_>]) -> folio_model::PrintSetup {
    let profile = |k: &str| {
        dm.attr(k).map(clean_name).filter(|v| !v.is_empty() && *v != "None" && !is_none_name(v)).map(str::to_owned)
    };
    let mut p = folio_model::PrintSetup {
        cmyk_profile: profile("CMYKProfile"),
        rgb_profile: profile("RGBProfile"),
        solid_color_intent: dm.attr("SolidColorIntent").map(str::to_owned),
        ..Default::default()
    };
    for r in prefs {
        if let Some(d) = r.child("DocumentPreference") {
            let f = |k: &str| d.f64(k).unwrap_or(0.0);
            p.bleed = [
                f("DocumentBleedTopOffset"),
                f("DocumentBleedBottomOffset"),
                f("DocumentBleedInsideOrLeftOffset"),
                f("DocumentBleedOutsideOrRightOffset"),
            ];
            p.slug = [f("SlugTopOffset"), f("SlugBottomOffset"), f("SlugInsideOrLeftOffset"), f("SlugRightOrOutsideOffset")];
            p.facing_pages = d.bool("FacingPages").unwrap_or(false);
            p.facing_pages_stored = d.bool("FacingPages").is_some();
            p.right_to_left = d.attr("PageBinding") == Some("RightToLeft");
            p.overprint_black = d.bool("OverprintBlack").unwrap_or(true);
        }
    }
    for r in graphic {
        for ink in r.children_named("Ink") {
            let name = clean_name(ink.attr("Name").unwrap_or_default()).to_owned();
            p.inks.push(folio_model::Ink {
                process: matches!(name.as_str(), "Process Cyan" | "Process Magenta" | "Process Yellow" | "Process Black"),
                convert_to_process: ink.bool("ConvertToProcess").unwrap_or(false),
                alias: ink
                    .attr("AliasInkName")
                    .map(|a| clean_name(a.strip_prefix("Ink/").unwrap_or(a)))
                    .filter(|a| !a.is_empty() && !is_none_name(a))
                    .map(str::to_owned),
                print: ink.bool("PrintInk").unwrap_or(true),
                ink_type: ink.attr("InkType").unwrap_or("Normal").to_owned(),
                neutral_density: ink.f64("NeutralDensity"),
                name,
            });
        }
        for group in r.children_named("MixedInkGroup") {
            if let Some(id) = group.attr("Self") {
                p.mixed_ink_groups.insert(id.to_owned(), r.children_named("MixedInk")
                    .filter(|m| m.attr("BaseColor") == Some(id)).filter_map(|m| m.attr("Self").map(str::to_owned)).collect());
            }
        }
        for mixed in r.children_named("MixedInk") {
            if let Some(id) = mixed.attr("Self") {
                p.mixed_inks.insert(id.to_owned(), mixed_ink_parts(mixed));
            }
        }
    }
    p
}

/// Inks and percentages of a `MixedInk` (`InkList` as space-separated, percent-encoded
/// `Ink/…` references or a list; `InkPercentages`, older files `InkValues`).
fn mixed_ink_parts(e: &Element<'_>) -> Vec<(String, f64)> {
    let decode = |s: &str| -> String {
        let s = props::percent_decode(s);
        clean_name(s.strip_prefix("Ink/").unwrap_or(&s)).to_owned()
    };
    let names: Vec<String> = match e.get("InkList") {
        Some(props::Val::Str(s)) => s.split_whitespace().map(decode).collect(),
        Some(props::Val::Elem(l)) => l.children_named("ListItem").map(|i| decode(i.text().trim())).collect(),
        None => Vec::new(),
    };
    let amounts = e.get("InkPercentages").or_else(|| e.get("InkValues")).and_then(|v| v.f64s()).unwrap_or_default();
    names.into_iter().zip(amounts).collect()
}

fn is_none_name(v: &str) -> bool {
    props::is_none_ref(v) || v == "[No Profile]" || v == "No CMYK Profile"
}
