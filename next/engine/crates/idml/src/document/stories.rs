//! Story parts in document order, including cross-story endnote numbering.

use crate::{Error, endnotes, par, text};
use crate::warn::Warnings;
use crate::xml::Element;
use folio_model::Story;
use std::collections::BTreeMap;

pub(super) fn read<'a>(
    story_reader: &text::StoryReader<'a, '_>,
    story_parts: &[&'a Element<'a>],
    dm: &Element<'_>,
    w: &mut Warnings,
) -> Result<BTreeMap<String, Story>, Error> {
    let read = par::parallel(story_parts.len(), || (), |_, i| {
        let mut sw = Warnings::default();
        let (story, extras) = story_reader.story(story_parts[i], &mut sw);
        (story, extras, sw)
    });
    if read.len() != story_parts.len() {
        return Err(Error::Package("a story reading thread failed".into()));
    }
    let mut stories: BTreeMap<String, Story> = BTreeMap::new();
    let (mut endnote_ranges, mut endnote_refs) = (Vec::new(), Vec::new());
    let mut endnote_story_of = std::collections::HashMap::new();
    for (story, extras, sw) in read {
        w.merge(sw);
        if extras.is_endnote_story {
            endnote_ranges.extend(extras.endnote_ranges);
        }
        if let Some(s) = &story {
            for r in &extras.endnote_refs { endnote_story_of.insert(r.clone(), s.id.clone()); }
        }
        endnote_refs.extend(extras.endnote_refs);
        if let Some(s) = story
            && let Some(old) = stories.insert(s.id.clone(), s)
        {
            w.add(format!("duplicate story {}", old.id));
        }
    }
    if !endnote_refs.is_empty() || !endnote_ranges.is_empty() {
        let mut all: Vec<&mut Story> = stories.values_mut().collect();
        let start = dm.child("EndnoteOption").and_then(|o|o.attr("StartEndnoteNumberAt")).and_then(|s|s.parse().ok()).unwrap_or(1);
        // the scope Story numbers each story's endnotes from the start number, whatever the restart option says (rest-c1, oracle
        // endnotes-story en-story-scope: the second story's endnote prints 1 with Continuous)
        let story_scope = dm.child("EndnoteOption").and_then(|o| o.child("Properties")).and_then(|p| p.child("ScopeValue")).is_some_and(|v| v.text() == "StoryScope");
        let restart = endnotes::options(dm).restart == "StoryRestart" || story_scope;
        text::number_endnotes(&mut all, &endnote_ranges, &endnote_refs, start, restart.then_some(&endnote_story_of));
    }
    Ok(stories)
}
