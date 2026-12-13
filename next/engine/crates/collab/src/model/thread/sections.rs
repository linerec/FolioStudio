//! A disjoint assignment has one editable story. Its paragraph returns at the joins carry
//! an ordinal in the working copy only. A missing, repeated or reordered join refuses the
//! entire change. Positions and text of omitted paragraphs stay on the host.
use super::{Kind, Story, splice};
use std::ops::Range;

const JOIN: &str = "FolioThreadJoin";

impl Story {
    pub(super) fn sections(&self, ranges: &[Range<usize>]) -> Result<String, &'static str> {
        let first = ranges.first().ok_or("invalidKeptRange")?;
        if ranges.len() == 1 {
            return Ok(self.clip(first.clone()));
        }
        if self.has_join() {
            return Err("unsupportedStory");
        }
        let first = Story::parse(&self.clip(first.clone()))?;
        let mut body = String::new();
        for (ordinal, range) in ranges[1..].iter().enumerate() {
            body.push_str(&format!("<ParagraphStyleRange><CharacterStyleRange><Br {JOIN}=\"{ordinal}\"/></CharacterStyleRange></ParagraphStyleRange>"));
            let part = Story::parse(&self.clip(range.clone()))?;
            body.push_str(&part.body(&vec![true; part.units.len()], None, true));
        }
        let last = first
            .ix
            .children(first.root)
            .iter()
            .copied()
            .rfind(|&c| matches!(first.ix.local(&first.text, c), "ParagraphStyleRange" | "Change"));
        let at = last.map_or(first.ix.nodes[first.root].close_start, |c| {
            first.ix.nodes[c].end
        });
        let mut xml = first.text;
        xml.insert_str(at, &body);
        Ok(xml)
    }

    fn has_join(&self) -> bool {
        (0..self.ix.nodes.len()).any(|i| self.ix.attr(&self.text, i, JOIN).is_some())
    }

    fn split_sections(&self, count: usize) -> Result<Vec<String>, &'static str> {
        let mut pieces = Vec::new();
        let mut start = 0;
        for unit in &self.units {
            if let Some(value) = self.ix.attr(&self.text, unit.node, JOIN) {
                if unit.kind != Kind::Break || value != pieces.len().to_string() {
                    return Err("outsideRange");
                }
                pieces.push(self.clip(start..unit.paragraph + 1));
                start = unit.paragraph + 1;
            }
        }
        pieces.push(self.clip(start..self.paragraphs));
        if pieces.len() != count
            || pieces
                .iter()
                .any(|p| Story::parse(p).map_or(true, |s| s.has_join()))
        {
            return Err("outsideRange");
        }
        Ok(pieces)
    }

    pub(super) fn restore_sections(
        &self,
        ranges: &[Range<usize>],
        incoming: &Story,
    ) -> Result<(String, Vec<Range<usize>>), &'static str> {
        if ranges.len() == 1 {
            let (xml, range) = splice(self, ranges[0].clone(), incoming)?;
            return Ok((xml, vec![range]));
        }
        let pieces = incoming.split_sections(ranges.len())?;
        let mut taken = Vec::new();
        let mut xml = self.text.clone();
        let mut shift = 0isize;
        for (range, piece) in ranges.iter().zip(pieces) {
            let start = range.start.checked_add_signed(shift).ok_or("staleRange")?;
            let at = start..start + range.len();
            let (next, new) = splice(&Story::parse(&xml)?, at, &Story::parse(&piece)?)?;
            shift += new.len() as isize - range.len() as isize;
            taken.push(new);
            xml = next;
        }
        Ok((xml, taken))
    }
}
