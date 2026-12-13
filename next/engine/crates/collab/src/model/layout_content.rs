//! Stage participant result bytes and derive package registration from validated IDs.
use super::{layout::Operation, permission::Resources, receive::Reason, xml};
use folio_edit::{Command, Editor, ExternalChange, Outcome, object_index::ObjectIndex, xml::Index};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

pub(super) fn check(
    op: &Operation,
    lease: RangeInclusive<u64>,
    resources: &Resources,
    blobs: &dyn crate::store::blobs::BlobStore,
) -> Result<BTreeSet<String>, Reason> {
    let Operation::Create {
        id,
        xml: item,
        story,
    } = op
    else {
        if let Operation::Arrange { order, .. } = op {
            if order.is_empty()
                || order.len() > 32_768
                || order.iter().collect::<BTreeSet<_>>().len() != order.len()
            {
                return Err(Reason::Permission);
            }
        }
        return Ok(BTreeSet::new());
    };
    let mut ids = BTreeSet::new();
    for (key, bytes, is_item) in
        std::iter::once((id, item, true)).chain(story.iter().map(|(k, v)| (k, v, false)))
    {
        let ix = xml::validate(bytes, key, &resources.assets, None).map_err(Reason::Xml)?;
        let root = ix.roots().next().ok_or(Reason::Permission)?;
        if !xml::links_available(bytes, &ix, &resources.assets, blobs) {
            return Err(Reason::Xml(xml::XmlError::Link));
        }
        if is_item {
            if !matches!(
                ix.local(bytes, root),
                "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "TextFrame" | "Group"
            ) || !ix
                .attr(bytes, root, "ItemLayer")
                .is_some_and(|v| resources.layers.contains(v))
            {
                return Err(Reason::Permission);
            }
        } else if ix.local(bytes, root) != "Story" {
            return Err(Reason::Permission);
        }
        let mut frames = 0;
        for (i, _) in ix.nodes.iter().enumerate() {
            let tag = ix.local(bytes, i);
            let parent_story = ix.attr(bytes, i, "ParentStory");
            if tag == "TextFrame" {
                frames += 1;
                if story.is_none() || parent_story != story.as_ref().map(|(id, _)| id.as_str()) {
                    return Err(Reason::Permission);
                }
            } else if parent_story.is_some() {
                return Err(Reason::Permission);
            }
            if matches!(
                tag,
                "Group" | "Rectangle" | "Oval" | "Polygon" | "TextFrame" | "GraphicLine"
            ) && ix.attr(bytes, i, "Self").is_none()
            {
                return Err(Reason::Permission);
            }
            if let Some(v) = ix.attr(bytes, i, "Self") {
                let n = v
                    .strip_prefix('u')
                    .and_then(|s| u64::from_str_radix(s, 16).ok())
                    .ok_or(Reason::Permission)?;
                if !lease.contains(&n) || v != format!("u{n:x}") || !ids.insert(v.to_owned()) {
                    return Err(Reason::Permission);
                }
            }
            for attr in ix.attrs(bytes, i) {
                let name = &bytes[attr.name.0..attr.name.1];
                let v = &bytes[attr.value.0..attr.value.1];
                let ok = match name {
                    "ItemLayer" => resources.layers.contains(v),
                    "PreviousTextFrame" | "NextTextFrame" => v == "n",
                    "AppliedObjectStyle" | "AppliedParagraphStyle" | "AppliedCharacterStyle" => {
                        resources.styles.contains(v)
                    }
                    "FillColor" | "StrokeColor" => resources.swatches.contains(v),
                    "ItemTransform" => super::permission::numbers(v, 6),
                    "GeometricBounds" => super::permission::numbers(v, 4),
                    "Anchor" | "LeftDirection" | "RightDirection" => {
                        super::permission::numbers(v, 2)
                    }
                    _ => true,
                };
                if !ok {
                    return Err(Reason::Permission);
                }
            }
        }
        if is_item && frames != usize::from(story.is_some()) {
            return Err(Reason::Permission);
        }
    }
    Ok(ids)
}

/// Embedded images and links are part of the outer edit unit and therefore
/// absent from ObjectIndex. Check their identities against all document parts.
pub(super) fn occupied(editor: &Editor, ids: &BTreeSet<String>) -> Result<bool, Reason> {
    for (_, text) in editor.parts().iter().filter(|(n, _)| n.ends_with(".xml")) {
        let ix = parse(text)?;
        if (0..ix.nodes.len())
            .filter_map(|i| ix.value(text, i, "Self"))
            .any(|id| ids.contains(&id))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn parse(s: &str) -> Result<Index, Reason> {
    Index::scan(s).map_err(|_| Reason::Permission)
}
fn part(name: &str, before: Option<&str>, after: String) -> ExternalChange {
    ExternalChange::Part {
        part: name.into(),
        before: before.map(str::to_owned),
        after: Some(after),
    }
}
// Keep the local undo stack outside the affected span when a native deletion
// updates a part. Compare scalar boundaries because the edits use UTF-8 offsets.
fn between(name: &str, old: Option<&str>, new: Option<&str>) -> ExternalChange {
    if let (Some(a), Some(b)) = (old, new) {
        let start: usize = a
            .chars()
            .zip(b.chars())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum();
        let tail: usize = a[start..]
            .chars()
            .rev()
            .zip(b[start..].chars().rev())
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum();
        return ExternalChange::Text {
            part: name.into(),
            at: start,
            removed: a[start..a.len() - tail].into(),
            inserted: b[start..b.len() - tail].into(),
        };
    }
    ExternalChange::Part {
        part: name.into(),
        before: old.map(str::to_owned),
        after: new.map(str::to_owned),
    }
}
pub(super) fn stage(
    ed: &mut Editor,
    original: &Editor,
    ix: &ObjectIndex,
    page: &str,
    op: &Operation,
    can_order: impl Fn(&str) -> bool,
) -> Result<(Outcome, Vec<ExternalChange>), Reason> {
    let invalid = Reason::Permission;
    let edits = match op {
        Operation::Delete { id } => {
            let result = ed
                .apply(
                    "layout deletion",
                    &[Command::Delete {
                        ids: vec![id.clone()],
                    }],
                )
                .map_err(|_| invalid)?;
            let changes = result
                .parts
                .iter()
                .map(|name| between(name, original.part(name), ed.part(name)))
                .collect();
            return Ok((result, changes));
        }
        Operation::Create { id, xml, story } => {
            let mut edits = vec![];
            let mut spread = None;
            for (p, t) in ed.parts().iter().filter(|(p, _)| p.starts_with("Spreads/")) {
                let index = parse(t)?;
                for (_, n) in index.nodes.iter().enumerate().filter(|(i, _)| {
                    index.local(t, *i) == "Page" && index.attr(t, *i, "Self") == Some(page)
                }) {
                    let parent = n.parent.ok_or(Reason::Permission)?;
                    if spread.is_some() || index.local(t, parent) != "Spread" {
                        return Err(invalid);
                    }
                    spread = Some(ExternalChange::Text {
                        part: p.clone(),
                        at: index.nodes[parent].close_start,
                        removed: String::new(),
                        inserted: xml.clone(),
                    });
                }
            }
            edits.push(spread.ok_or(Reason::Ownership)?);
            if let Some((key, bytes)) = story {
                let name = format!("Stories/Story_{key}.xml");
                if key == id || ed.part(&name).is_some() {
                    return Err(invalid);
                }
                let t = ed.part("designmap.xml").ok_or(Reason::Permission)?;
                let index = parse(t)?;
                let root = index.roots().next().ok_or(Reason::Permission)?;
                let mut design = t.to_owned();
                design.insert_str(
                    index.nodes[root].close_start,
                    &format!(r#"<idPkg:Story src="{name}"/>"#),
                );
                if let Some(a) = index
                    .attrs(t, root)
                    .into_iter()
                    .find(|a| &t[a.name.0..a.name.1] == "StoryList")
                {
                    let list = t[a.value.0..a.value.1].trim_end();
                    design.replace_range(a.value.0..a.value.1, &format!("{list} {key}"));
                } else {
                    design.insert_str(
                        index.nodes[root].name.end,
                        &format!(r#" StoryList="{key}""#),
                    );
                }
                edits.push(between("designmap.xml", Some(t), Some(&design)));
                edits.push(part(&name, None, bytes.clone()));
            }
            edits
        }
        Operation::Arrange { id, order } => {
            let selected: BTreeSet<_> = order.iter().collect();
            if !selected.contains(id) || !order.iter().all(|i| can_order(i)) {
                return Err(invalid);
            }
            let rows: Vec<_> = ix.entries().filter(|r| selected.contains(&r.id)).collect();
            if rows.len() != order.len()
                || !rows[0].part.starts_with("Spreads/")
                || rows.iter().any(|r| r.part != rows[0].part)
            {
                return Err(invalid);
            }
            let name = &rows[0].part;
            let t = ed.part(name).ok_or(Reason::Permission)?;
            let mut items = BTreeMap::new();
            let mut layers = BTreeSet::new();
            for r in &rows {
                let bytes = &t[r.bytes.clone()];
                let i = parse(bytes)?;
                layers.insert(i.attr(
                    bytes,
                    i.roots().next().ok_or(Reason::Permission)?,
                    "ItemLayer",
                ));
                items.insert(&r.id, bytes);
            }
            if layers.len() != 1 {
                return Err(invalid);
            }
            rows.iter()
                .zip(order)
                .rev()
                .filter_map(|(r, id)| {
                    let old = &t[r.bytes.clone()];
                    let new = items[id];
                    (old != new).then(|| ExternalChange::Text {
                        part: name.clone(),
                        at: r.bytes.start,
                        removed: old.into(),
                        inserted: new.into(),
                    })
                })
                .collect()
        }
    };
    let outcome = ed
        .apply_external("layout state", edits.clone())
        .map_err(|_| Reason::Permission)?;
    Ok((outcome, edits))
}
