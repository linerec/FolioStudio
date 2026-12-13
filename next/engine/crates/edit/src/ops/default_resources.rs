use super::{element_span, swatches::scan};
use crate::{EditError, Work};
use folio_idml::default_resources::Resources;
use std::collections::BTreeMap;

/// Insert missing direct children without rewriting existing resources or their attributes.
pub(crate) fn ensure(w: &mut Work<'_>, resources: &Resources) -> Result<(), EditError> {
    let (text, ix) = scan(w, resources.part)?;
    let root = ix
        .nodes
        .first()
        .ok_or_else(|| EditError::new("xml", "missing XML root"))?;
    let children = ix.children(0);
    let present: Vec<_> = resources
        .elements
        .iter()
        .map(|entry| {
            children.iter().copied().find(|&i| {
                ix.local(&text, i) == entry.tag
                    && entry
                        .id
                        .is_none_or(|id| ix.attr(&text, i, "Self") == Some(id))
            })
        })
        .collect();
    let fallback = children
        .iter()
        .copied()
        .find(|&i| resources.before.contains(&ix.local(&text, i)));
    let end = children.last().map_or(root.open_end, |&i| ix.nodes[i].end);
    let mut additions = BTreeMap::<usize, String>::new();
    for (n, entry) in resources.elements.iter().enumerate() {
        if present[n].is_some() {
            continue;
        }
        let next = present[n + 1..]
            .iter()
            .flatten()
            .next()
            .copied()
            .or(fallback);
        let at = next.map_or(end, |i| element_span(&ix, &text, i).start);
        let block = additions.entry(at).or_default();
        block.push_str("\n\t");
        block.push_str(entry.xml);
    }
    if root.empty {
        if let Some(block) = additions.remove(&end) {
            let name = &text[root.name.clone()];
            return w.splice(
                resources.part,
                vec![(end - 2..end, format!(">{block}\n</{name}>"))],
            );
        }
    }
    w.splice(
        resources.part,
        additions
            .into_iter()
            .map(|(at, xml)| (at..at, xml))
            .collect(),
    )
}
