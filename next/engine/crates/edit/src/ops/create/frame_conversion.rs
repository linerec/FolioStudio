//! Convert an existing shape to a text frame or restore its shape when the story is empty.
use super::{
    EditError, INCOPY_SPACED, Index, Mat, Work, check_item, delete_story, element_span, find_tag,
    new_story, own_bounds, own_path, raw, resolved_child, story_copy, text_preferences, textframe,
};

const FOOTNOTE: &str = r#"<TextFrameFootnoteOptionsObject EnableOverrides="false" SpanFootnotesAcross="false" MinimumSpacingOption="12" SpaceBetweenFootnotes="6" />"#;

/// The element `i` again with its tag, its leading attributes, and its children changed: the
/// children named in `drop` go, the elements `add` come (one per line, like the children) before
/// the first child named `before`, else after the last. Nothing else changes, so a shape made a
/// text frame and back is the text it was.
fn recast(ix: &Index, t: &str, i: usize, tag: &str, lead: &[(&str, &str)], skip: &[&str], drop: &[&str], before: &str, add: &[&str]) -> String {
    let mut open = format!("<{tag}");
    for (k, v) in lead {
        open.push_str(&format!(" {k}=\"{v}\""));
    }
    for a in ix.attrs(t, i) {
        let name = &t[a.name.0..a.name.1];
        if !skip.contains(&name) {
            open.push_str(&format!(" {name}=\"{}\"", &t[a.value.0..a.value.1]));
        }
    }
    let n = &ix.nodes[i];
    let children = ix.children(i).to_vec();
    // the children's indentation: the whitespace before the first one on its line
    let indent = children.first().map_or("", |&c| {
        let st = ix.nodes[c].start;
        let line = t[..st].rfind(char::from(10)).map_or(0, |k| k + 1);
        if t[line..st].trim().is_empty() { &t[line..st] } else { "" }
    });
    let lines: String = add.iter().map(|e| format!("{}{indent}{e}", char::from(10))).collect();
    // where the new elements go, and which children go
    let at = children.iter().find(|&&c| ix.local(t, c) == before).map(|&c| element_span(ix, t, c).start)
        .or_else(|| children.last().map(|&c| ix.nodes[c].end)).unwrap_or(n.close_start);
    let mut inner = String::new();
    let mut from = n.open_end;
    let mut inserted = false;
    for &c in &children {
        let span = element_span(ix, t, c);
        if !inserted && span.start >= at {
            inner.push_str(&t[from..at]);
            inner.push_str(&lines);
            from = at;
            inserted = true;
        }
        if drop.contains(&ix.local(t, c)) {
            inner.push_str(&t[from..span.start]);
            from = span.end;
        }
    }
    if !inserted {
        inner.push_str(&t[from..at]);
        inner.push_str(&lines);
        from = at;
    }
    inner.push_str(&t[from..n.close_start]);
    format!("{open}>{inner}</{tag}>")
}

/// Object ▸ Content ▸ Text on an empty Rectangle, Oval or Polygon: the shape becomes a text
/// frame with a new empty story. What InDesign writes (obj-content-text*): the element is a
/// TextFrame with `ParentStory`, `PreviousTextFrame`, `NextTextFrame` after `Self` and
/// `ContentType="TextType"`, no `StoryTitle`; the text frame, baseline grid and footnote
/// options of the document's defaults (in full: the shape's object style has none) come before
/// the wrap options; `InCopyExportOption` and `FrameFittingOption` go. The column is the
/// frame's width less what its stroke takes inside (158 of 160 with a 2 pt stroke), and a shape
/// that is not a rectangle has one inset (`unit`), not four.
pub(in crate::ops) fn to_text_frame(w: &mut Work<'_>, id: &str) -> Result<(), EditError> {
    let (part, ix, i) = w.find(id)?;
    let t = w.text(&part)?.to_owned();
    check_item(&ix, &t, i, id)?;
    let tag = ix.local(&t, i).to_owned();
    if !matches!(tag.as_str(), "Rectangle" | "Oval" | "Polygon") {
        return Err(EditError::new("unsupported", format!("{id}: not an empty shape")));
    }
    let b = own_bounds(&ix, &t, i, &Mat::ID).ok_or_else(|| EditError::new("unsupported", format!("{id} has no path")))?;
    let width = (b[2] - b[0]) - 2.0 * textframe::stroke_inset(w, &ix, &t, i);
    let prefs = w.text("Resources/Preferences.xml")?.to_owned();
    let px = Index::scan(&prefs).map_err(|e| EditError::new("xml", e))?;
    let styles = w.text("Resources/Styles.xml")?.to_owned();
    let sx = Index::scan(&styles).map_err(|e| EditError::new("xml", e))?;
    let style = ix.attr(&t, i, "AppliedObjectStyle").unwrap_or("ObjectStyle/$ID/[None]");
    let (base, style_properties) = resolved_child(&sx, &styles, style, Some("TextFramePreference"))?;
    let (frame_prefs, _) = text_preferences::convert(&px, &prefs, &base, style_properties, width, tag != "Rectangle")?;
    let grid = raw(&px, &prefs, find_tag(&px, &prefs, "BaselineFrameGridOption")?);
    let dm = w.text("designmap.xml")?.to_owned();
    let dx = Index::scan(&dm).map_err(|e| EditError::new("xml", e))?;
    let di = find_tag(&dx, &dm, "Document")?;
    let story = w.new_id();
    let text = new_story(&px, &prefs, &sx, &styles, &story, dx.attr(&dm, di, "DOMVersion").unwrap_or("20.4"))?;
    w.add_part(format!("Stories/Story_{story}.xml"), text)?;
    story_copy::register(w, &story)?;
    w.recompose(&story);
    let self_id = ix.attr(&t, i, "Self").unwrap_or(id).to_owned();
    let element = recast(
        &ix,
        &t,
        i,
        "TextFrame",
        &[("Self", &self_id), ("ParentStory", &story), ("PreviousTextFrame", "n"), ("NextTextFrame", "n"), ("ContentType", "TextType")],
        &["Self", "ContentType", "StoryTitle"],
        &["InCopyExportOption", "FrameFittingOption"],
        "TextWrapPreference",
        &[frame_prefs.as_str(), grid.as_str(), FOOTNOTE],
    );
    w.splice(&part, vec![(ix.nodes[i].start..ix.nodes[i].end, element)])
}

/// Object ▸ Content ▸ Graphic / Unassigned on an empty text frame: the shape it was drawn as
/// (from its path: four curved points an Oval, four square corners a Rectangle, else a
/// Polygon) with its story gone (obj-content-text-back, -to-graphic, -oval-back, -poly-back:
/// the document is as before the frame became text).
pub(in crate::ops) fn from_text_frame(w: &mut Work<'_>, id: &str, graphic: bool) -> Result<(), EditError> {
    let (part, ix, i) = w.find(id)?;
    let t = w.text(&part)?.to_owned();
    check_item(&ix, &t, i, id)?;
    let no = |m: &str| Err(EditError::new("unsupported", format!("{id}: {m}")));
    if ix.local(&t, i) != "TextFrame" {
        return no("not a text frame");
    }
    if ix.attr(&t, i, "PreviousTextFrame").is_some_and(|v| v != "n") || ix.attr(&t, i, "NextTextFrame").is_some_and(|v| v != "n") {
        return no("a threaded text frame keeps its text");
    }
    let story = ix.attr(&t, i, "ParentStory").unwrap_or_default().to_owned();
    let empty = w.parts_named("Stories/").into_iter().any(|p| {
        w.text(&p).ok().is_some_and(|s| s.contains(&format!("Self=\"{story}\"")) && crate::text::contents(s, &story).is_ok_and(|c| c.is_empty()))
    });
    if !empty {
        return no("a text frame with text keeps it");
    }
    let path = own_path(&ix, &t, i).ok_or_else(|| EditError::new("unsupported", format!("{id} has no path")))?;
    let points = path.subpaths.first().map(|s| s.1.clone()).unwrap_or_default();
    let curved = points.iter().any(|p| p.left != p.anchor || p.right != p.anchor);
    let square = points.len() == 4 && (0..4).all(|k| {
        let (a, b) = (points[k].anchor, points[(k + 1) % 4].anchor);
        a.0 == b.0 || a.1 == b.1
    });
    let tag = if points.len() == 4 && curved { "Oval" } else if square && !curved { "Rectangle" } else { "Polygon" };
    let prefs = w.text("Resources/Preferences.xml")?.to_owned();
    let px = Index::scan(&prefs).map_err(|e| EditError::new("xml", e))?;
    let fitting = raw(&px, &prefs, find_tag(&px, &prefs, "FrameFittingOption")?);
    let self_id = ix.attr(&t, i, "Self").unwrap_or(id).to_owned();
    let content = if graphic { "GraphicType" } else { "Unassigned" };
    let element = recast(
        &ix,
        &t,
        i,
        tag,
        &[("Self", &self_id), ("ContentType", content), ("StoryTitle", "$ID/")],
        &["Self", "ContentType", "ParentStory", "PreviousTextFrame", "NextTextFrame", "StoryTitle"],
        &["TextFramePreference", "BaselineFrameGridOption", "TextFrameFootnoteOptionsObject"],
        "ObjectExportOption",
        &[INCOPY_SPACED, fitting.as_str()],
    );
    w.splice(&part, vec![(ix.nodes[i].start..ix.nodes[i].end, element)])?;
    delete_story(w, &story)
}
