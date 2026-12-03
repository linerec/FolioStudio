//! Text, view and pasteboard settings from the preference parts.

use crate::props::Props;
use crate::xml::Element;
use folio_model::TextPreferences;

pub(super) fn text(roots: &[&Element<'_>]) -> TextPreferences {
    let mut p = TextPreferences::default();
    for r in roots {
        if let Some(t) = r.child("TextPreference") {
            let set = |k: &str, f: &mut f64| {
                if let Some(v) = t.f64(k) {
                    *f = v;
                }
            };
            set("SmallCap", &mut p.small_cap);
            set("SuperscriptSize", &mut p.superscript_size);
            set("SuperscriptPosition", &mut p.superscript_position);
            set("SubscriptSize", &mut p.subscript_size);
            set("SubscriptPosition", &mut p.subscript_position);
            if let Some(v) = t.bool("UseParagraphLeading") {
                p.use_paragraph_leading = v;
            }
            if let Some(v) = t.bool("ZOrderTextWrap") {
                p.z_order_text_wrap = v;
            }
        }
        if let Some(g) = r.child("GridPreference") {
            if let Some(v) = g.f64("BaselineStart") {
                p.baseline_start = v;
            }
            if let Some(v) = g.f64("BaselineDivision") {
                p.baseline_division = v;
            }
            if let Some(v) = g.str("BaselineGridRelativeOption") {
                p.baseline_relative_to = v.to_owned();
            }
        }
    }
    p
}

/// Units, ruler origin and guide settings (`ViewPreference`, `GuidePreference`).
pub(super) fn view(roots: &[&Element<'_>]) -> folio_model::ViewPreferences {
    let mut v = folio_model::ViewPreferences::default();
    for r in roots {
        if let Some(p) = r.child("ViewPreference") {
            let s = |k: &str, f: &mut String| {
                if let Some(x) = p.str(k).filter(|x| !x.is_empty()) {
                    *f = x.to_owned();
                }
            };
            s("HorizontalMeasurementUnits", &mut v.horizontal_units);
            s("VerticalMeasurementUnits", &mut v.vertical_units);
            s("RulerOrigin", &mut v.ruler_origin);
            s("StrokeMeasurementUnits", &mut v.stroke_units);
            v.cursor_key_increment = p.f64("CursorKeyIncrement").unwrap_or(v.cursor_key_increment);
            v.snap_zone = p.f64("GuideSnaptoZone").unwrap_or(v.snap_zone);
        }
        if let Some(t) = r.child("TextPreference") {
            v.leading_key_increment = t.f64("LeadingKeyIncrement").unwrap_or(v.leading_key_increment);
            v.baseline_shift_key_increment = t.f64("BaselineShiftKeyIncrement").unwrap_or(v.baseline_shift_key_increment);
            v.kerning_key_increment = t.f64("KerningKeyIncrement").unwrap_or(v.kerning_key_increment);
        }
        if let Some(p) = r.child("PasteboardPreference") {
            if let Some(m) = p.str("PasteboardMargins").and_then(crate::props::nums).filter(|m| m.len() == 2) {
                v.pasteboard_margins = [m[0], m[1]];
            }
            v.match_preview_background = p.bool("MatchPreviewBackgroundToThemeColor").unwrap_or(v.match_preview_background);
            for (key, into) in [("PreviewBackgroundColor", &mut v.preview_background_color), ("BleedGuideColor", &mut v.bleed_guide_color), ("SlugGuideColor", &mut v.slug_guide_color)] {
                if let Some(c) = p.get(key).and_then(crate::items::ui_color) {
                    *into = c;
                }
            }
        }
        if let Some(g) = r.child("GuidePreference") {
            v.guides_locked = g.bool("GuidesLocked").unwrap_or(v.guides_locked);
            v.guides_shown = g.bool("GuidesShown").unwrap_or(v.guides_shown);
            v.guides_in_back = g.bool("GuidesInBack").unwrap_or(v.guides_in_back);
            v.guides_snap = g.bool("GuidesSnapto").unwrap_or(v.guides_snap);
            v.ruler_guides_threshold = g.f64("RulerGuidesViewThreshold").unwrap_or(v.ruler_guides_threshold);
            if let Some(c) = g.get("RulerGuidesColor").and_then(crate::items::ui_color) {
                v.ruler_guides_color = c;
            }
        }
        if let Some(d) = r.child("DocumentPreference") {
            v.column_guides_locked = d.bool("ColumnGuideLocked").unwrap_or(v.column_guides_locked);
        }
        if let Some(g) = r.child("GridPreference") {
            let n = &mut v.grid;
            n.baseline_shown = g.bool("BaselineGridShown").unwrap_or(n.baseline_shown);
            n.baseline_start = g.f64("BaselineStart").unwrap_or(n.baseline_start);
            n.baseline_division = g.f64("BaselineDivision").filter(|d| *d > 0.0).unwrap_or(n.baseline_division);
            n.baseline_threshold = g.f64("BaselineViewThreshold").unwrap_or(n.baseline_threshold);
            if let Some(o) = g.str("BaselineGridRelativeOption") {
                n.baseline_relative_to = o.to_owned();
            }
            n.document_shown = g.bool("DocumentGridShown").unwrap_or(n.document_shown);
            n.document_snap = g.bool("DocumentGridSnapto").unwrap_or(n.document_snap);
            n.horizontal_division = g.f64("HorizontalGridlineDivision").filter(|d| *d > 0.0).unwrap_or(n.horizontal_division);
            n.vertical_division = g.f64("VerticalGridlineDivision").filter(|d| *d > 0.0).unwrap_or(n.vertical_division);
            n.horizontal_subdivision = g.f64("HorizontalGridSubdivision").filter(|d| *d >= 1.0).unwrap_or(n.horizontal_subdivision);
            n.vertical_subdivision = g.f64("VerticalGridSubdivision").filter(|d| *d >= 1.0).unwrap_or(n.vertical_subdivision);
            n.grids_in_back = g.bool("GridsInBack").unwrap_or(n.grids_in_back);
            for (key, into) in [("GridColor", &mut n.grid_color), ("BaselineColor", &mut n.baseline_color)] {
                if let Some(c) = g.get(key).and_then(crate::items::ui_color) {
                    *into = c;
                }
            }
        }
    }
    v
}

pub(super) fn pasteboard(prefs_parts: &[&Element<'_>]) -> folio_model::Pasteboard {
    prefs_parts.iter().find_map(|r| r.child("PasteboardPreference")).map(|p| {
        let m = p.attr("PasteboardMargins").and_then(crate::props::nums).unwrap_or_default();
        folio_model::Pasteboard {
            horizontal: m.first().copied().unwrap_or(-1.0),
            vertical: p.f64("MinimumSpaceAboveAndBelow").or(m.get(1).copied()).unwrap_or(72.0),
        }
    }).unwrap_or_default()
}
