use folio_model::{Document, ItemKind, PageItem, layout::DocumentLayout};
use folio_preflight::{ItemPages, PageUse};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
pub(super) struct Label {
    kind: &'static str,
    name: Option<String>,
    pages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

pub(super) type Labels = BTreeMap<String, Label>;

pub(super) fn collect(doc: &Document, layout: &DocumentLayout) -> Labels {
    let placement = ItemPages::new(doc, layout);
    let pages: BTreeMap<_, _> = doc.spreads.iter().flat_map(|s| &s.pages).map(|p| (p.index, p)).collect();
    let mut labels = Labels::new();
    let mut items = Vec::new();
    let mut first_frame = BTreeMap::new();
    // Keep page order for stories threaded through several spreads.
    let mut story_pages = BTreeMap::<String, std::collections::BTreeSet<usize>>::new();
    let mut visit = |item: &PageItem| {
        let page = placement.document_page(&item.id, PageUse::ParentPage);
        let kind = match &item.kind {
            ItemKind::TextFrame(_) => "textFrame",
            ItemKind::Rectangle { .. } => "rectangle",
            ItemKind::Oval { .. } => "oval",
            ItemKind::Polygon { .. } => "polygon",
            ItemKind::GraphicLine => "line",
            ItemKind::Group { .. } => "group",
            ItemKind::Other { .. } => "other",
        };
        let name = item.name.clone().filter(|s| !s.is_empty());
        if let Some(frame) = item.text_frame() {
            first_frame.entry(frame.story.clone()).or_insert_with(|| item.id.clone());
            let entry = story_pages.entry(frame.story.clone()).or_default();
            entry.extend(page);
            let story = labels.entry(frame.story.clone()).or_insert_with(|| Label { kind: "textFrame", ..Default::default() });
            if story.name.is_none() { story.name = name.clone(); }
        }
        let pages = page.and_then(|i| pages.get(&i)).map(|p| p.name.clone()).into_iter().collect();
        items.push((item.id.clone(), item.text_frame().map(|f| f.story.clone())));
        labels.insert(item.id.clone(), Label { kind, name, pages, detail: None });
    };
    for root in doc.spreads.iter().flat_map(|s| &s.items)
        .chain(doc.stories.values().flat_map(|s| s.all_runs()).flat_map(|r| &r.inline)) {
        root.walk(&mut visit);
    }
    for (id, indices) in story_pages {
        if let Some(label) = labels.get_mut(&id) {
            label.pages = indices.iter().filter_map(|i| pages.get(i)).map(|p| p.name.clone()).collect();
        }
    }
    // Identify each physical frame once. Its story uses the same display detail.
    let mut groups = BTreeMap::new();
    for (id, story) in items {
        let label = &labels[&id];
        groups.entry((label.kind, label.name.clone(), label.pages.clone()))
            .or_insert_with(Vec::new).push((id, story));
    }
    for group in groups.values().filter(|items| items.len() > 1) {
        for (index, (id, story)) in group.iter().enumerate() {
            let excerpt: String = story.as_ref().and_then(|s| doc.stories.get(s))
                .into_iter().flat_map(|s| &s.paragraphs).flat_map(|p| &p.runs)
                .flat_map(|r| r.text.chars()).skip_while(|c| c.is_whitespace())
                .take_while(|c| !c.is_control()).take(18).collect();
            let number = index + 1;
            let detail = if excerpt.is_empty() { format!("#{number}") } else { format!("#{number} {excerpt}") };
            labels.get_mut(id).unwrap().detail = Some(detail);
        }
    }
    for (story, frame) in first_frame {
        let detail = labels[&frame].detail.clone();
        labels.get_mut(&story).unwrap().detail = detail;
    }
    for page in pages.values() {
        labels.insert(page.id.clone(), Label { kind: "page", pages: vec![page.name.clone()], ..Default::default() });
    }
    labels
}
