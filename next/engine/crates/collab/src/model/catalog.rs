use folio_edit::object_index::{ObjectIndex, ObjectKind};
use folio_model::Document;
use folio_preflight::{ItemPages, PageUse};
use std::collections::{BTreeMap, BTreeSet};
pub mod group;

/// An object may carry the complete text of a thread crossing several pages.
/// An empty set represents an unplaced object and is never visible to a participant.
#[derive(serde::Serialize)]
#[serde(rename_all="camelCase")]
pub struct Boundary {
    pub object: String,
    pub owner_page: String,
    pub pages: Vec<String>,
}

#[derive(serde::Serialize)]
pub struct ThreadLink {
    pub frame: String,
    pub next: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

impl ThreadLink {
    pub fn crosses(&self, pages: &BTreeSet<String>) -> bool {
        let included = |p:&Option<String>| p.as_ref().is_some_and(|id| pages.contains(id));
        included(&self.from) != included(&self.to)
    }
}

/// One frame of a threaded story as the host's composition sets it.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Flow {
    pub frame: String,
    pub page: Option<String>,
    /// Story character ranges of the frame's own lines (not table cells or notes).
    pub lines: Vec<(usize, usize)>,
}

/// A story threaded across pages: its frames in thread order and its paragraphs.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ThreadFlow {
    pub frames: Vec<Flow>,
    /// First story character of each paragraph.
    pub starts: Vec<usize>,
    pub chars: usize,
    #[serde(skip)]
    pub fingerprints: Vec<String>,
    /// The story's XML has inline structure that cannot be cut at paragraphs.
    pub unsupported: bool,
}
impl ThreadFlow {
    fn first(&self, frame: &Flow) -> usize {
        frame.lines.first().map_or(self.chars, |l| l.0)
    }
    /// The paragraph range whose first characters the frames `run` (indexes into `frames`,
    /// consecutive) set (design 16-23).
    pub fn range(&self, run: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let at = |c: usize| self.starts.iter().position(|s| *s >= c).unwrap_or(self.starts.len());
        let start = at(self.first(&self.frames[run.start]));
        let end = self.frames.get(run.end).map_or(self.starts.len(), |f| at(self.first(f)));
        start..end.max(start)
    }
    /// Group adjacent paragraphs even when their first characters belong to separated frames.
    pub fn sections(&self, assigned: &[usize]) -> Vec<std::ops::Range<usize>> {
        let mut sections: Vec<std::ops::Range<usize>> = Vec::new();
        for run in super::thread::frame_runs(assigned) {
            let next = self.range(run);
            if next.is_empty() {
                continue;
            }
            if let Some(last) = sections.last_mut() && last.end == next.start {
                last.end = next.end;
            } else {
                sections.push(next);
            }
        }
        if sections.is_empty() && let Some(&first) = assigned.first() {
            sections.push(self.range(first..first + 1));
        }
        sections
    }

    /// Count lines of the assigned paragraphs that fall beyond their assigned frames.
    pub fn section_overflow(&self, sections: &[std::ops::Range<usize>], assigned: &[usize]) -> usize {
        if let ([range], [run]) = (sections, super::thread::frame_runs(assigned).as_slice()) {
            return self.overflow(range.clone(), run.clone());
        }
        let set = self.frames.iter().flat_map(|f| &f.lines).map(|line| line.1).max().unwrap_or(0);
        let spans: Vec<_> = sections.iter().filter(|r| !r.is_empty()).map(|r| {
            self.starts.get(r.start).copied().unwrap_or(self.chars)..self.starts.get(r.end).map_or(self.chars, |s| s.saturating_sub(1))
        }).collect();
        let outside = self.frames.iter().enumerate().filter(|(i, _)| !assigned.contains(i))
            .flat_map(|(_, f)| &f.lines).filter(|line| spans.iter().any(|r| r.start < line.1 && line.0 < r.end)).count();
        outside + usize::from(spans.iter().any(|r| r.end > set))
    }

    /// Lines of paragraphs `range` that the composition sets after the frames `run`; one
    /// more when the range also reaches text that does not fit at all.
    pub fn overflow(&self, range: std::ops::Range<usize>, run: std::ops::Range<usize>) -> usize {
        if range.is_empty() {
            return 0;
        }
        let end = self.starts.get(range.end).map_or(self.chars, |s| s.saturating_sub(1));
        let later = self.frames[run.end.min(self.frames.len())..].iter().flat_map(|f| &f.lines).filter(|l| l.0 < end).count();
        let set = self.frames.iter().flat_map(|f| &f.lines).map(|l| l.1).max().unwrap_or(0);
        later + usize::from(end > set)
    }
}

#[derive(Default)]
pub struct Catalog {
    pub threads: Vec<ThreadLink>,
    /// Stories threaded across pages (`collect_flows`), by story id.
    pub flows: BTreeMap<String, ThreadFlow>,
    pub boundaries: Vec<Boundary>,
    pub document: String,
    pub pages: BTreeSet<String>,
    pub objects: BTreeMap<String, BTreeSet<String>>,
    /// Pages whose assigned pasteboard areas (design 16-21) hold a page item or a story
    /// reached from one. `None` when the item reaches past the pasteboard or sits on a parent
    /// page. Objects absent here (stories on pages) are not limited by the areas.
    pub areas: BTreeMap<String, Option<BTreeSet<String>>>,
}
impl Catalog {
    pub fn from_document(
        document: &str,
        doc: &Document,
        placement: &ItemPages<'_>,
        index: &ObjectIndex,
        editor: &folio_edit::Editor,
    ) -> Result<Self, &'static str> {
        let mut out = Self {
            document: document.into(),
            ..Default::default()
        };
        for row in index.entries() {
            if out
                .objects
                .insert(row.id.clone(), BTreeSet::new())
                .is_some()
            {
                return Err("duplicateObjectId");
            }
        }
        for page in doc.spreads.iter().flat_map(|s| &s.pages) {
            out.pages.insert(page.id.clone());
            for row in index.for_pages(&[page.index], placement) {
                out.objects
                    .get_mut(&row.id)
                    .unwrap()
                    .insert(page.id.clone());
            }
        }
        let page_ids: BTreeMap<_, _> = doc
            .spreads
            .iter()
            .flat_map(|s| &s.pages)
            .map(|page| (page.index, page.id.clone()))
            .collect();
        for row in index.entries().filter(|r| r.kind == ObjectKind::PageItem) {
            let area = placement
                .area_pages(&row.id, &doc.pasteboard)
                .map(|v| v.iter().filter_map(|i| page_ids.get(i).cloned()).collect());
            out.areas.insert(row.id.clone(), area);
        }
        for item in doc.spreads.iter().flat_map(|s| &s.items)
            .filter(|item| matches!(item.kind, folio_model::ItemKind::Group { .. })) {
            let Some(home) = out.objects.get_mut(&item.id) else { continue };
            home.clear();
            let area = group::placement(item, doc, placement).map(|g| {
                let pages: BTreeSet<_> = g.areas.iter().filter_map(|i| page_ids.get(i).cloned()).collect();
                if g.on_pages { home.clone_from(&pages); }
                pages
            });
            out.areas.insert(item.id.clone(), area);
        }
        // Include threads reached from the pasteboard in the privacy boundary. They keep the
        // assigned areas of every frame that reaches them.
        fn merge(
            map: &mut BTreeMap<String, Option<BTreeSet<String>>>,
            id: &str,
            area: Option<BTreeSet<String>>,
        ) {
            let next = match (map.get(id), area) {
                (None, a) => a,
                (Some(Some(old)), Some(a)) => Some(old.union(&a).cloned().collect()),
                _ => None,
            };
            map.insert(id.to_owned(), next);
        }
        let mut reached: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
        let mut references = BTreeMap::new();
        let mut hidden = Vec::new();
        for row in index.entries() {
            let xml = editor
                .part(&row.part)
                .and_then(|s| s.get(row.bytes.clone()))
                .ok_or("staleIndex")?;
            let ix = folio_edit::xml::Index::scan(xml).map_err(|_| "invalidObject")?;
            let stories: Vec<_> = (0..ix.nodes.len())
                .filter_map(|n| ix.value(xml, n, "ParentStory"))
                .collect();
            if row.kind == ObjectKind::PageItem {
                let area = out.areas.get(&row.id).cloned().flatten();
                for story in &stories {
                    merge(&mut reached, story, area.clone());
                }
                if out.objects[&row.id].is_empty() {
                    hidden.extend(stories.iter().cloned());
                } else {
                    for story in &stories {
                        let pages = out.objects[&row.id].clone();
                        if let Some(home) = out.objects.get_mut(story) { home.extend(pages); }
                    }
                }
            }
            references.insert(&row.id, stories);
        }
        let mut visited = BTreeSet::new();
        while let Some(id) = hidden.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            if let Some(pages) = out.objects.get_mut(&id) {
                pages.clear();
            }
            if let Some(children) = references.get(&id) {
                let area = reached.get(&id).cloned().flatten();
                for child in children {
                    merge(&mut reached, child, area.clone());
                }
                hidden.extend(children.iter().cloned());
            }
        }
        for id in visited {
            if out.objects.contains_key(&id) && !out.areas.contains_key(&id) {
                let area = reached.get(&id).cloned().flatten();
                out.areas.insert(id, area);
            }
        }
        Ok(out)
    }
    pub fn collect_boundaries(&mut self, doc: &Document, placement: &ItemPages<'_>) {
        let ids: BTreeMap<_,_> = doc.spreads.iter().flat_map(|s| &s.pages)
            .map(|page| (page.index, &page.id)).collect();
        let page_of = |id: &str| placement.document_page(id, PageUse::ParentPage)
            .and_then(|i| ids.get(&i)).map(|s| (*s).clone());
        for item in doc.spreads.iter().flat_map(|s| &s.items) {
            item.walk(&mut |frame| {
                if let Some(next) = frame.text_frame().and_then(|f| f.next.as_ref()) {
                    let from = page_of(&frame.id);
                    let to = page_of(next);
                    if from != to {
                        self.threads.push(ThreadLink { frame:frame.id.clone(), next:next.clone(), from, to });
                    }
                }
            });
        }
        for object in self.objects.keys() {
            let pages = placement.overlapping_pages(object);
            if pages.len() < 2 { continue; }
            if let Some(owner) = placement.document_page(object, PageUse::ParentPage).and_then(|i| ids.get(&i)) {
                self.boundaries.push(Boundary {
                    object: object.clone(), owner_page: (*owner).clone(),
                    pages: pages.iter().filter_map(|i| ids.get(i).map(|s| (*s).clone())).collect(),
                });
            }
        }
    }

    /// Records each story whose frames sit on more than one page or off the pages, with the
    /// host composition's lines per frame (`layout`) and the story's paragraphs.
    pub fn collect_flows(
        &mut self,
        doc: &Document,
        placement: &ItemPages<'_>,
        layout: &folio_model::layout::DocumentLayout,
        editor: &folio_edit::Editor,
    ) {
        let ids: BTreeMap<_, _> = doc.spreads.iter().flat_map(|s| &s.pages).map(|page| (page.index, page.id.clone())).collect();
        let mut frames: BTreeMap<String, (String, Option<String>, Option<String>)> = BTreeMap::new();
        for item in doc.spreads.iter().flat_map(|s| &s.items) {
            item.walk(&mut |frame| {
                if let Some(t) = frame.text_frame() {
                    frames.insert(frame.id.clone(), (t.story.clone(), t.previous.clone(), t.next.clone()));
                }
            });
        }
        let mut stories: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, (story, previous, _)) in &frames {
            if previous.as_ref().is_some_and(|p| frames.contains_key(p)) {
                continue;
            }
            let mut chain = vec![id.clone()];
            while let Some(next) = frames.get(chain.last().unwrap()).and_then(|f| f.2.clone()) {
                if !frames.contains_key(&next) || chain.contains(&next) {
                    break;
                }
                chain.push(next);
            }
            stories.entry(story.clone()).or_default().extend(chain);
        }
        for (story, chain) in stories {
            let flow: Vec<Flow> = chain
                .into_iter()
                .map(|frame| {
                    let page = placement.document_page(&frame, PageUse::ParentPage).and_then(|i| ids.get(&i)).cloned();
                    let lines = layout.frames.get(&frame).map(|f| f.lines.iter().filter(|l| l.cell.is_none()).map(|l| (l.start, l.end)).collect()).unwrap_or_default();
                    Flow { frame, page, lines }
                })
                .collect();
            let first = flow.first().and_then(|f| f.page.clone());
            if flow.len() < 2 || flow.iter().all(|f| f.page.is_some() && f.page == first) {
                continue;
            }
            let parsed = super::thread::story_part(editor, &story).and_then(|x| super::thread::Story::parse(x).ok()).filter(|s| s.id() == story);
            let mut out = ThreadFlow { frames: flow, unsupported: true, ..Default::default() };
            if let Some(s) = parsed {
                out.starts = (0..s.paragraphs).map(|p| s.paragraph_start(p)).collect();
                out.chars = s.paragraph_end(s.paragraphs - 1);
                out.fingerprints = s.fingerprints();
                out.unsupported = false;
            }
            self.flows.insert(story, out);
        }
    }

    pub fn visible(&self, id: &str, pages: &BTreeSet<String>) -> bool {
        self.objects
            .get(id)
            .is_some_and(|p| !p.is_empty() && p.is_subset(pages))
    }

    /// Off every page, inside the assigned pasteboard areas of some pages.
    pub fn on_pasteboard(&self, id: &str) -> bool {
        self.objects.get(id).is_some_and(BTreeSet::is_empty)
            && matches!(self.areas.get(id), Some(Some(a)) if !a.is_empty())
    }

    /// Where the owner of `pages` may keep an object (design 16-21): on those pages or on
    /// their assigned pasteboard areas, and nowhere beyond them.
    pub fn writable(&self, id: &str, pages: &BTreeSet<String>) -> bool {
        let inside = match self.areas.get(id) {
            None => true,
            Some(None) => false,
            Some(Some(a)) => !a.is_empty() && a.is_subset(pages),
        };
        inside && (self.visible(id, pages) || self.on_pasteboard(id))
    }

    /// The pages an object belongs to: the pages it is on, or for a pasteboard object the
    /// pages whose assigned areas hold it.
    pub fn home(&self, id: &str) -> BTreeSet<String> {
        match self.objects.get(id) {
            Some(p) if !p.is_empty() => p.clone(),
            _ if self.on_pasteboard(id) => self.areas[id].clone().unwrap_or_default(),
            _ => BTreeSet::new(),
        }
    }

    /// A participant reads the objects of its visible pages, and pasteboard objects only
    /// when one of its own active assignments owns them and may keep them there. Reference
    /// pages of other people never carry pasteboard objects.
    pub fn shown_to(&self, id: &str, pages: &BTreeSet<String>, space: &super::space::Space, person: &str) -> bool {
        space.kept_assignment(&self.document, person, id).is_some()
            || self.visible(id, pages)
            || self.on_pasteboard(id)
                && space
                    .owners
                    .get(&self.document)
                    .and_then(|m| m.get(id))
                    .and_then(|a| space.assignments.get(a))
                    .is_some_and(|a| a.person == person && a.active() && self.writable(id, &a.pages))
    }
}
