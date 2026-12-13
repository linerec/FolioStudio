use super::replica::replace;
use crate::store::blobs::Digest;
use folio_edit::{
    Command, Editor,
    object_index::{Fingerprint, ObjectIndex, ObjectKind},
    xml::Index,
};
fn active(editor: &Editor) -> Result<String, String> {
    let xml = editor.part("designmap.xml").ok_or("missingDesignmap")?;
    let ix = Index::scan(xml).map_err(|e| e.to_string())?;
    ix.roots()
        .find_map(|i| ix.value(xml, i, "ActiveLayer"))
        .ok_or_else(|| "missingActiveLayer".into())
}
/// Preserve host and participant snapshots under fresh IDs, alongside the live host object
/// and clipboard. All mutations happen on a private editor until the group succeeds.
pub fn hidden_copy(
    editor: &mut Editor,
    object: &str,
    current: &Digest,
    xml: &str,
    page: &str,
    layer_name: &str,
) -> Result<(), String> {
    let mut incoming = editor.clone();
    let ix = ObjectIndex::new(&incoming, folio_project::hash::sha256_bytes)
        .map_err(|e| e.to_string())?;
    let mut rows = ix.entries().filter(|r| r.id == object);
    let row = rows.next().ok_or("unknownObject")?;
    if rows.next().is_some() {
        return Err("duplicateObjectId".into());
    }
    replace(&mut incoming, row, current, xml)?;
    let clips = [snapshot(editor.clone(), row, object, page)?, snapshot(incoming, row, object, page)?];
    let mut out = editor.clone();
    let original = out.clipboard();
    let active_before = active(&out)?;
    out.begin_group("collaboration.keepBoth")
        .map_err(|e| e.to_string())?;
    out.apply(
        "collaboration.layer",
        &[Command::NewLayer {
            name: Some(layer_name.into()),
            color: None,
            above: None,
        }],
    )
    .map_err(|e| e.to_string())?;
    let layer = active(&out)?;
    for clip in clips {
        out.set_clipboard(Some(clip));
        out.apply("collaboration.copy", &[Command::Paste {
            page: Some(page.into()), at: None, layer: Some(layer.clone()),
            into: None, remember_layers: false,
        }]).map_err(|e| e.to_string())?;
    }
    out.apply("collaboration.layer", &[
            Command::ActiveLayer { id: active_before },
            Command::SetLayer {
                id: layer,
                visible: Some(false),
                locked: None,
                printable: Some(false),
                name: None,
                color: None,
                show_guides: None,
                lock_guides: None,
            },
        ],
    )
    .map_err(|e| e.to_string())?;
    out.end_group().map_err(|e| e.to_string())?;
    out.set_clipboard(original);
    *editor = out;
    Ok(())
}

fn snapshot(mut source: Editor, row: &Fingerprint, object: &str, page: &str) -> Result<folio_edit::Clipboard, String> {
    let mut ids = vec![];
    let mut source_part = None;
    match row.kind {
        ObjectKind::PageItem => {
            ids.push(row.id.clone());
            source_part = Some(row.part.clone());
        }
        ObjectKind::Story => {
            let mut detached = Vec::new();
            for (name, part) in source
                .parts()
                .iter()
                .filter(|(n, _)| n.starts_with("Spreads/"))
            {
                let t = Index::scan(part).map_err(|e| e.to_string())?;
                if !(0..t.nodes.len())
                    .any(|i| t.local(part, i) == "Page" && t.attr(part, i, "Self") == Some(page))
                {
                    continue;
                }
                if let Some(i) = (0..t.nodes.len()).find(|&i| {
                    t.local(part, i) == "TextFrame"
                        && t.attr(part, i, "ParentStory") == Some(object)
                }) {
                    source_part = Some(name.clone());
                    ids.push(t.value(part, i, "Self").ok_or("missingFrameId")?);
                    // The story is the conflict unit. An isolated copy frame carries
                    // its complete source text, including overflow on other pages.
                    for a in t.attrs(part, i).into_iter().rev() {
                        if matches!(
                            &part[a.name.0..a.name.1],
                            "PreviousTextFrame" | "NextTextFrame"
                        ) {
                            detached.push(folio_edit::ExternalChange::Text {
                                part: name.clone(),
                                at: a.value.0,
                                removed: part[a.value.0..a.value.1].into(),
                                inserted: "n".into(),
                            });
                        }
                    }
                    break;
                }
            }
            if !detached.is_empty() {
                source
                    .apply_external("alternative.source", detached)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let src = source_part
        .and_then(|name| source.part(&name))
        .ok_or("missingAlternativeSource")?;
    let t = Index::scan(src).map_err(|e| e.to_string())?;
    if !(0..t.nodes.len())
        .any(|i| t.local(src, i) == "Page" && t.attr(src, i, "Self") == Some(page))
    {
        return Err("wrongAlternativeSpread".into());
    }
    source.collect(&ids).map_err(|e| e.to_string())
}
