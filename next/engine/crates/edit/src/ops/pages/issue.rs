//! Build a separate issue from a saved document's parts. Page ownership comes from the Pages editor.
use super::*;
use crate::Editor;
use std::collections::BTreeMap;
mod resources;
type Parts = BTreeMap<String, String>;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct IssueOptions {
    repeat_pages: BTreeSet<usize>,
    ordinary_pages: OrdinaryPages,
    include: Include,
    variables: BTreeMap<String, String>,
}

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
enum OrdinaryPages {
    #[default]
    Clear,
    Remove,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Include {
    settings: bool,
    parents: bool,
    paragraph_styles: bool,
    character_styles: bool,
    object_styles: bool,
    table_styles: bool,
    cell_styles: bool,
    swatches: bool,
    layers: bool,
    sections: bool,
    text_variables: bool,
}
impl Default for Include {
    fn default() -> Self {
        Self {
            settings: true,
            parents: true,
            paragraph_styles: true,
            character_styles: true,
            object_styles: true,
            table_styles: true,
            cell_styles: true,
            swatches: true,
            layers: true,
            sections: true,
            text_variables: true,
        }
    }
}

#[derive(Default)]
pub struct IssueResult {
    pub parts: Parts,
    pub kept: BTreeMap<String, usize>,
    pub cleared: BTreeMap<String, usize>,
    pub skipped: Vec<serde_json::Value>,
}

fn story_refs(t: &str) -> Result<BTreeSet<String>, EditError> {
    let ix = scan(t)?;
    Ok((0..ix.nodes.len())
        .filter_map(|i| ix.value(t, i, "ParentStory"))
        .filter(|id| id != "n")
        .collect())
}

fn remove_elements(
    t: &mut String,
    matches: impl Fn(&Index, &str, usize) -> bool,
) -> Result<usize, EditError> {
    let ix = scan(t)?;
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        if ranges.last().is_some_and(|r| r.end > n.start) {
            continue;
        }
        if matches(&ix, t, i) {
            ranges.push(n.start..n.end);
        }
    }
    let count = ranges.len();
    for range in ranges.into_iter().rev() {
        t.replace_range(range, "");
    }
    Ok(count)
}

impl Editor {
    pub fn issue_preview(mut self) -> Result<serde_json::Value, EditError> {
        let w = Work {
            ed: &mut self,
            splices: Vec::new(),
            recompose: Vec::new(),
            created: Vec::new(),
        };
        let book = Book::read(&w)?;
        let mut pages = Vec::new();
        for spread in &book.spreads {
            for page in &spread.pages {
                let rect = bounds(&page.xml);
                let (x, y) = mat(&page.xml).apply((rect[0], rect[1]));
                let mut items = Vec::new();
                for item in spread
                    .items
                    .iter()
                    .filter(|item| item.page.as_ref() == Some(&page.id))
                {
                    let ix = scan(&item.xml)?;
                    if let Some([l, t, r, b]) = spread_bounds(&ix, &item.xml, 0) {
                        items.push(serde_json::json!({"box":[l-x,t-y,r-l,b-t],"kind":ix.local(&item.xml,0)}));
                    }
                }
                pages.push(serde_json::json!({"width":rect[2]-rect[0],"height":rect[3]-rect[1],"items":items}));
            }
        }
        let ix = scan(&book.dm)?;
        let mut variables = BTreeMap::new();
        for (i, node) in ix.nodes.iter().enumerate() {
            if ix.local(&book.dm, i) == "TextVariable"
                && ix.attr(&book.dm, i, "VariableType") == Some("CustomTextType")
            {
                let t = &book.dm[node.start..node.end];
                let sub = scan(t)?;
                let value = sub
                    .nodes
                    .iter()
                    .enumerate()
                    .find(|(i, _)| sub.local(t, *i) == "Contents")
                    .map(|(_, n)| crate::xml::unescape(&t[n.open_end..n.close_start]))
                    .unwrap_or_default();
                variables.insert(ix.value(&book.dm, i, "Name").unwrap_or_default(), value);
            }
        }
        Ok(serde_json::json!({"pages":pages,"variables":variables}))
    }

    pub fn new_issue(
        mut self,
        opt: IssueOptions,
        name: &str,
        defaults: &Parts,
        graphic_tags: &[&str],
    ) -> Result<IssueResult, EditError> {
        let mut result = IssueResult::default();
        let mut w = Work {
            ed: &mut self,
            splices: Vec::new(),
            recompose: Vec::new(),
            created: Vec::new(),
        };
        let mut book = Book::read(&w)?;
        let order = book.order();
        let previous_parents = book.masters.len();
        let previous_sections = book.sections.len();
        if order.is_empty() {
            return Err(EditError::new("invalid", "empty document"));
        }
        set(&mut book.dm, "Name", name);
        let repeat: BTreeSet<_> = opt
            .repeat_pages
            .iter()
            .map(|n| {
                n.checked_sub(1)
                    .and_then(|i| order.get(i))
                    .cloned()
                    .ok_or_else(|| {
                        EditError::new("invalid", format!("page {n} is outside the document"))
                    })
            })
            .collect::<Result<_, _>>()?;
        let remove = opt.ordinary_pages == OrdinaryPages::Remove;
        if remove && repeat.is_empty() {
            return Err(EditError::new(
                "repeatPageRequired",
                "select at least one repeat page",
            ));
        }
        let mut kept = BTreeSet::new();
        let mut ordinary = BTreeSet::new();
        if opt.include.parents {
            for master in &book.masters {
                kept.extend(story_refs(&master.xml)?);
            }
        } else {
            for master in &book.masters {
                w.remove_part(&master.part);
            }
            book.masters.clear();
            remove_elements(&mut book.dm, |ix, t, i| {
                ix.local(t, i) == "MasterSpread" && ix.attr(t, i, "src").is_some()
            })?;
        }
        for spread in &mut book.spreads {
            for item in &mut spread.items {
                let preserve = item.page.as_ref().is_some_and(|p| repeat.contains(p));
                let ids = story_refs(&item.xml)?;
                if preserve {
                    kept.extend(ids);
                } else {
                    ordinary.extend(ids);
                    remove_elements(&mut item.xml, |ix, t, i| {
                        graphic_tags.contains(&ix.local(t, i))
                    })?;
                    remove_elements(&mut item.xml, |ix, t, i| {
                        ix.local(t, i) == "KeyValuePair"
                            && ix.attr(t, i, "Key") == Some("folio.ref")
                    })?;
                }
            }
            if remove {
                spread
                    .items
                    .retain(|item| item.page.as_ref().is_some_and(|p| repeat.contains(p)));
                spread.pages.retain(|page| repeat.contains(&page.id));
            }
            if !opt.include.parents {
                for page in &mut spread.pages {
                    set(&mut page.xml, "AppliedMaster", "n");
                }
            }
        }
        book.spreads.retain(|s| !s.pages.is_empty());
        let first = book.order()[0].clone();
        if !opt.include.sections {
            book.sections.clear();
            book.set_section(&mut w, &first, (Some(1), "Arabic"), "", false, "")?;
        } else if remove {
            // Move each section start to its first surviving page. A section with no page disappears.
            let mut section_starts = BTreeMap::new();
            let mut current = None;
            for id in order.iter() {
                if let Some(i) = book
                    .sections
                    .iter()
                    .position(|s| get(s, "PageStart") == *id)
                {
                    current = Some(i);
                }
                if repeat.contains(id)
                    && let Some(i) = current
                {
                    section_starts.entry(i).or_insert(id);
                }
            }
            book.sections = std::mem::take(&mut book.sections)
                .into_iter()
                .enumerate()
                .filter_map(|(i, mut s)| {
                    set(&mut s, "PageStart", section_starts.get(&i)?);
                    Some(s)
                })
                .collect();
        }
        if remove {
            book.shuffle_and_position(&mut w)?;
        }
        let count = book.order().len();
        let kept_sections = if opt.include.sections {
            book.sections.len()
        } else {
            0
        };
        result
            .cleared
            .insert("parents".into(), previous_parents - book.masters.len());
        result
            .cleared
            .insert("sections".into(), previous_sections - kept_sections);
        result.kept.extend([
            ("pages".into(), count),
            ("repeatPages".into(), repeat.len()),
            ("parents".into(), book.masters.len()),
            ("sections".into(), kept_sections),
        ]);
        result.cleared.insert("pages".into(), order.len() - count);
        if remove {
            book.set_pref("PagesPerDocument", &count.to_string());
        }
        if !remove && opt.include.sections {
            for spread in &book.spreads {
                rewrite(&mut w, &spread.part, spread.output()?)?;
            }
            rewrite(&mut w, "designmap.xml", book.dm)?;
        } else {
            book.write(&mut w)?;
        }
        let mut stories = BTreeMap::new();
        for part in w.parts_named("Stories/") {
            let t = w.text(&part)?;
            let ix = scan(t)?;
            if let Some(id) = (0..ix.nodes.len()).find_map(|i| {
                (ix.local(t, i) == "Story")
                    .then(|| ix.value(t, i, "Self"))
                    .flatten()
            }) {
                stories.insert(id, part);
            }
        }
        // Anchored frames on retained pages can lead to further stories.
        let mut pending: Vec<_> = kept.iter().cloned().collect();
        while let Some(id) = pending.pop() {
            if let Some(part) = stories.get(&id) {
                for child in story_refs(w.text(part)?)? {
                    if kept.insert(child.clone()) {
                        pending.push(child);
                    }
                }
            }
        }
        if let Some(id) = ordinary.intersection(&kept).next() {
            return Err(EditError::new(
                "mixedThread",
                format!(
                    "story {id} spans repeat and ordinary pages; select all its pages together"
                ),
            ));
        }
        let mut dropped = BTreeSet::new();
        for (id, part) in &stories {
            if kept.contains(id) {
                continue;
            }
            *result.cleared.entry("stories".into()).or_default() += 1;
            if remove || !ordinary.contains(id) {
                dropped.insert(part.clone());
                w.remove_part(part);
            } else {
                let t = w.text(part)?;
                let ix = scan(t)?;
                let s = ix
                    .by_self(t, id)
                    .ok_or_else(|| EditError::new("xml", "missing story"))?;
                if ix.nodes[s].empty {
                    continue;
                }
                let mut body = String::new();
                for &child in ix.children(s) {
                    if matches!(
                        ix.local(t, child),
                        "StoryPreference" | "InCopyExportOption" | "Properties"
                    ) {
                        body.push_str(&element(t, &ix, child));
                    }
                }
                body.push_str("<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/$ID/[No paragraph style]\"><CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"><Content/></CharacterStyleRange></ParagraphStyleRange>");
                w.splice(
                    part,
                    vec![(ix.nodes[s].open_end..ix.nodes[s].close_start, body)],
                )?;
            }
        }
        if !dropped.is_empty() {
            let mut dm = w.text("designmap.xml")?.to_string();
            remove_elements(&mut dm, |ix, t, i| {
                ix.attr(t, i, "src")
                    .is_some_and(|src| dropped.contains(src))
            })?;
            let old = get(&dm, "StoryList");
            let list = old
                .split_whitespace()
                .filter(|id| !stories.get(*id).is_some_and(|p| dropped.contains(p)))
                .collect::<Vec<_>>()
                .join(" ");
            set(&mut dm, "StoryList", &list);
            rewrite(&mut w, "designmap.xml", dm)?;
        }
        result.kept.insert("stories".into(), kept.len());
        resources::apply(&mut w, &opt, defaults, &mut result)?;
        result.parts = self.parts;
        Ok(result)
    }
}
