use super::*;
use crate::model::space::Permission;
use folio_edit::object_index::ObjectIndex;

/// A single physical file can be shared by several placed graphics. Keep the
/// participant's changes if any visible placement permits image editing.
pub(crate) fn read_only(
    editor: &Editor,
    catalog: &Catalog,
    space: &Space,
    person: &str,
    manifest: &DocManifest,
    hash: &Digest,
) -> io::Result<bool> {
    let references: BTreeSet<_> = manifest
        .references
        .iter()
        .filter(|r| r.sha256.as_deref() == Some(hash.as_str()))
        .map(|r| r.id.as_str())
        .collect();
    if references.is_empty() {
        return Ok(false);
    }
    let graphics: BTreeSet<_> = manifest
        .graphics
        .iter()
        .filter(|g| {
            [&g.link, &g.preview, &g.embedded]
                .into_iter()
                .flatten()
                .any(|id| references.contains(id.as_str()))
        })
        .flat_map(|g| std::iter::once(g.self_id.as_str()).chain(g.frame.as_deref()))
        .collect();
    let pages = space.visible(person, &catalog.document);
    let index = ObjectIndex::new(editor, folio_project::hash::sha256_bytes).map_err(err)?;
    let mut placed = false;
    for row in index
        .entries()
        .filter(|row| catalog.shown_to(&row.id, &pages, space, person))
    {
        let xml = editor
            .part(&row.part)
            .and_then(|s| s.get(row.bytes.clone()))
            .ok_or_else(|| err("staleIndex"))?;
        let ix = Index::scan(xml).map_err(err)?;
        if !(0..ix.nodes.len()).any(|n| {
            ix.attr(xml, n, "Self")
                .is_some_and(|id| graphics.contains(id))
                || ix
                    .attr(xml, n, "LinkResourceURI")
                    .and_then(|uri| uri.strip_prefix("folio:ref/"))
                    .is_some_and(|id| references.contains(id))
        }) {
            continue;
        }
        placed = true;
        if let Some(owner) = space
            .owners
            .get(&catalog.document)
            .and_then(|m| m.get(&row.id))
            && space.assignments.get(owner).is_some_and(|a| {
                a.active()
                    && a.person == person
                    && a.document == catalog.document
                    && a.permission != Permission::Text
                    && catalog.writable(&row.id, &a.pages)
            })
            && !space.locked(owner, &catalog.document, &row.id, &catalog.home(&row.id))
        {
            return Ok(false);
        }
    }
    Ok(placed)
}
