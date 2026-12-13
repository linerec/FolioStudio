//! Kept text threads (design 7.3, 16-23). A participant edits whole paragraphs of a story
//! that also continues on pages outside the assignment.
//!
//! - The unit is the paragraph. A paragraph belongs to the assigned frames when its first
//!   character is set in one of them, so ranges of one story never overlap.
//! - The host fixes the range when it assigns and stores it (`KeptThread`). Later it follows
//!   the host's paragraphs by comparing paragraph fingerprints, never the composition again,
//!   so text does not move between participants when lines break differently.
//! - The participant's working copy holds only the range's paragraphs (`Story::clip`). The
//!   host puts a received range back between the paragraphs before and after it
//!   (`splice`). Out-of-range text never leaves the host.
//!
//! The XML is cut only at paragraph returns (`Br` directly in the text). Inline objects,
//! tables and notes stay whole with the paragraph that holds their character.
mod sections;
pub(crate) mod tracking;

use folio_edit::xml::{Index, unescape};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

/// Inline elements that are one character of the story whatever they hold.
const ATOMS: [&str; 13] = [
    "Table", "Footnote", "Note", "TextVariableInstance", "Rectangle", "Oval", "Polygon",
    "GraphicLine", "Group", "TextFrame", "TextPath", "Button", "EPSText",
];
/// Containers whose children are story text. A cross-reference source holds its last computed
/// display text, which goes with its paragraph like any other text (design 7.3).
const TEXT: [&str; 3] = ["CharacterStyleRange", "HyperlinkTextSource", "CrossReferenceSource"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Break,
    Atom,
}
#[derive(Clone, Debug)]
struct Unit {
    node: usize,
    kind: Kind,
    paragraph: usize,
    chars: usize,
}

/// One story part, read as paragraphs.
pub struct Story {
    text: String,
    ix: Index,
    root: usize,
    units: Vec<Unit>,
    /// Paragraph returns + 1. An empty story has one empty paragraph.
    pub paragraphs: usize,
}

fn descendants(ix: &Index, n: usize) -> Range<usize> {
    let end = ix.nodes[n].end;
    n + 1..ix.nodes.partition_point(|x| x.start < end)
}

impl Story {
    pub fn parse(part: &str) -> Result<Self, &'static str> {
        let ix = Index::scan(part).map_err(|_| "invalidStory")?;
        let root = (0..ix.nodes.len())
            .find(|&i| ix.local(part, i) == "Story" && ix.attr(part, i, "Self").is_some())
            .ok_or("invalidStory")?;
        let mut story = Self { text: part.to_owned(), ix, root, units: Vec::new(), paragraphs: 1 };
        let mut paragraph = 0;
        story.walk(root, false, &mut paragraph)?;
        story.paragraphs = paragraph + 1;
        Ok(story)
    }
    /// The story's `Self`.
    pub fn id(&self) -> &str {
        self.ix.attr(&self.text, self.root, "Self").unwrap_or("")
    }
    fn has_text(&self, n: usize) -> bool {
        descendants(&self.ix, n).any(|k| matches!(self.ix.local(&self.text, k), "Content" | "Br"))
    }
    fn walk(&mut self, n: usize, in_text: bool, paragraph: &mut usize) -> Result<(), &'static str> {
        for &c in self.ix.children(n).to_vec().iter() {
            let name = self.ix.local(&self.text, c).to_owned();
            let unit = |kind, chars| Unit { node: c, kind, paragraph: 0, chars };
            let found = match name.as_str() {
                "Content" if in_text => {
                    let node = &self.ix.nodes[c];
                    let chars = if node.empty { 0 } else { unescape(&self.text[node.open_end..node.close_start]).chars().count() };
                    Some(unit(Kind::Text, chars))
                }
                "Br" if in_text => Some(unit(Kind::Break, 1)),
                "Content" | "Br" => return Err("unsupportedStory"),
                "Properties" => None,
                "Change" => match self.ix.attr(&self.text, c, "ChangeType") {
                    Some("InsertedText") if in_text => {
                        self.walk(c, true, paragraph)?;
                        None
                    }
                    Some("DeletedText") if in_text || n == self.root => Some(unit(Kind::Atom, 0)),
                    _ => return Err("unsupportedStory"),
                },
                "ParagraphStyleRange" if !in_text && self.ix.nodes[c].parent == Some(self.root) => {
                    self.walk(c, false, paragraph)?;
                    None
                }
                n if TEXT.contains(&n) && (in_text || self.ix.local(&self.text, self.ix.nodes[c].parent.unwrap_or(0)) == "ParagraphStyleRange") => {
                    self.walk(c, true, paragraph)?;
                    None
                }
                n if in_text && (ATOMS.contains(&n) || !self.has_text(c)) => Some(unit(Kind::Atom, 1)),
                _ if !in_text && !self.has_text(c) => None,
                _ => return Err("unsupportedStory"),
            };
            if let Some(mut u) = found {
                u.paragraph = *paragraph;
                if u.kind == Kind::Break {
                    *paragraph += 1;
                }
                self.units.push(u);
            }
        }
        Ok(())
    }
    fn xml(&self, n: usize) -> &str {
        let node = &self.ix.nodes[n];
        &self.text[node.start..node.end]
    }
    /// Paragraph fingerprints for following a range. The return is left out, so appending a
    /// paragraph after the last one leaves the old last paragraph matched.
    pub fn fingerprints(&self) -> Vec<String> {
        let mut parts = vec![String::new(); self.paragraphs];
        for u in self.units.iter().filter(|u| u.kind != Kind::Break) {
            let s = &mut parts[u.paragraph];
            for a in self.ix.ancestors(u.node).take_while(|&a| a != self.root).collect::<Vec<_>>().into_iter().rev() {
                let node = &self.ix.nodes[a];
                s.push_str(&self.text[node.start..node.open_end]);
                for &p in self.ix.children(a).iter().filter(|&&p| self.ix.local(&self.text, p) == "Properties") {
                    s.push_str(self.xml(p));
                }
            }
            s.push_str(self.xml(u.node));
            s.push('\u{1}');
        }
        parts.iter().map(|s| folio_project::hash::sha256_bytes(s.as_bytes())).collect()
    }
    /// The paragraph that holds story character `at` (the composition's index: text, a
    /// return and an inline object each count as their characters).
    pub fn paragraph_at(&self, at: usize) -> usize {
        let mut pos = 0;
        for u in &self.units {
            if at < pos + u.chars {
                return u.paragraph;
            }
            pos += u.chars;
        }
        self.paragraphs - 1
    }
    /// The story character just after paragraph `p`'s last character (before its return).
    pub fn paragraph_end(&self, p: usize) -> usize {
        let mut pos = 0;
        for u in &self.units {
            if u.paragraph > p || u.paragraph == p && u.kind == Kind::Break {
                break;
            }
            pos += u.chars;
        }
        pos
    }
    /// The story character where paragraph `p` begins.
    pub fn paragraph_start(&self, p: usize) -> usize {
        self.units.iter().take_while(|u| u.paragraph < p).map(|u| u.chars).sum()
    }
    /// Whether the text holds anything at all.
    fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    /// The working-copy story: the same part with only paragraphs `range`, without the
    /// return that ends the last of them. An empty range keeps the formatting of the place
    /// where text would go, so the participant can write there.
    pub fn clip(&self, range: Range<usize>) -> String {
        let last_break = |u: &Unit| u.kind == Kind::Break && u.paragraph + 1 == range.end;
        let kept: Vec<bool> = self.units.iter().map(|u| range.contains(&u.paragraph) && !last_break(u)).collect();
        let anchor = range.is_empty().then(|| self.anchor(range.start)).flatten();
        let mut out = String::new();
        self.render(self.root, &kept, anchor, None, &mut out);
        let node = &self.ix.nodes[self.root];
        format!("{}{}{}", &self.text[..node.start], out, &self.text[node.end..])
    }
    /// The text container an empty range at paragraph `p` writes into: the earliest one that
    /// holds the paragraph's first character or starts after the previous paragraph's return.
    fn anchor(&self, p: usize) -> Option<usize> {
        let after = self.units.iter().filter(|u| u.paragraph < p).map(|u| self.ix.nodes[u.node].end).max().unwrap_or(0);
        let first = self.units.iter().find(|u| u.paragraph >= p).and_then(|u| self.ix.nodes[u.node].parent);
        let later = (0..self.ix.nodes.len()).find(|&k| {
            self.ix.local(&self.text, k) == "CharacterStyleRange" && self.ix.nodes[k].start >= after && k > self.root
        });
        let last = (0..self.ix.nodes.len()).rev().find(|&k| self.ix.local(&self.text, k) == "CharacterStyleRange");
        match (first, later) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b).or(last),
        }
    }
    /// Writes node `n` keeping the selected units. Containers stay when they keep a unit
    /// (or hold the anchor); other elements (`Properties`, story preferences) stay with their
    /// container. `insert` puts extra text right after the given unit node.
    fn render(&self, n: usize, kept: &[bool], anchor: Option<usize>, insert: Option<(usize, &str)>, out: &mut String) -> bool {
        let t = &self.text;
        let node = &self.ix.nodes[n];
        if node.empty {
            out.push_str(&t[node.start..node.end]);
            return false;
        }
        out.push_str(&t[node.start..node.open_end]);
        let mut prev = node.open_end;
        let mut any = anchor == Some(n);
        for &c in self.ix.children(n) {
            let child = &self.ix.nodes[c];
            if let Some(i) = self.units.iter().position(|u| u.node == c) {
                if kept[i] {
                    out.push_str(&t[prev..child.end]);
                    any = true;
                    if let Some((_, extra)) = insert.filter(|(at, _)| *at == c) {
                        out.push_str(extra);
                    }
                }
            } else if matches!(self.ix.local(t, c), "ParagraphStyleRange" | "Change") || TEXT.contains(&self.ix.local(t, c)) {
                let mut inner = String::new();
                let holds = anchor.is_some_and(|a| a == c || self.ix.ancestors(a).any(|x| x == c));
                if self.render(c, kept, anchor, insert, &mut inner) || holds {
                    out.push_str(&t[prev..child.start]);
                    out.push_str(&inner);
                    if let Some((_, extra)) = insert.filter(|(at, _)| *at == c) {
                        out.push_str(extra);
                    }
                    any = true;
                }
            } else {
                out.push_str(&t[prev..child.end]);
            }
            prev = child.end;
        }
        out.push_str(&t[prev..node.end]);
        any
    }
    /// The story's top-level paragraph ranges with what precedes each, kept by `kept`.
    fn body(&self, kept: &[bool], insert: Option<(usize, &str)>, every: bool) -> String {
        let t = &self.text;
        let mut out = String::new();
        let mut prev = self.ix.nodes[self.root].open_end;
        for &c in self.ix.children(self.root) {
            let child = &self.ix.nodes[c];
            if self.ix.local(t, c) == "Change" {
                if self.units.iter().zip(kept).any(|(u, &keep)| u.node == c && keep) {
                    out.push_str(&t[prev..child.end]);
                    if insert.is_some_and(|(at, _)| at == c) {
                        out.push_str("<ParagraphStyleRange><CharacterStyleRange><Br/></CharacterStyleRange></ParagraphStyleRange>");
                    }
                }
            } else if self.ix.local(t, c) == "ParagraphStyleRange" {
                let mut inner = String::new();
                if self.render(c, kept, None, insert, &mut inner) || every {
                    out.push_str(&t[prev..child.start]);
                    out.push_str(&inner);
                }
            }
            prev = child.end;
        }
        out
    }
    /// Units kept for paragraphs `range` with their returns.
    fn keep(&self, range: Range<usize>) -> Vec<bool> {
        self.units.iter().map(|u| range.contains(&u.paragraph)).collect()
    }
    fn last_unit(&self, kept: &[bool]) -> Option<usize> {
        let node = self.units.iter().zip(kept).rfind(|(_, k)| **k)?.0.node;
        Some(self.ix.ancestors(node).find(|&p| self.ix.local(&self.text, p) == "Change").unwrap_or(node))
    }
}

/// Puts a received range back into the host story: the host's paragraphs before `range`, the
/// participant's paragraphs, the host's paragraphs after `range`. Returns the new story part
/// and the range its paragraphs take. Fails when the result does not give the participant
/// exactly what it sent (a change outside the range text, such as story settings).
pub fn splice(host: &Story, range: Range<usize>, incoming: &Story) -> Result<(String, Range<usize>), &'static str> {
    if range.start > range.end || range.end > host.paragraphs {
        return Err("staleRange");
    }
    let t = &host.text;
    let mut prefix_keep = host.keep(0..range.start);
    let suffix_keep = host.keep(range.end..host.paragraphs);
    let has_suffix = range.end < host.paragraphs;
    let has_middle = !incoming.is_empty();
    // Nothing after the prefix: the story ends with the prefix's last paragraph.
    if !has_middle && !has_suffix && let Some(i) = host.units.iter().rposition(|u| u.kind == Kind::Break && u.paragraph + 1 == range.start) {
        prefix_keep[i] = false;
    }
    // The prefix ends with a return unless it is the whole story (an empty range at the end).
    let close_prefix = range.start == host.paragraphs && has_middle;
    let prefix = host.body(&prefix_keep, close_prefix.then(|| host.last_unit(&prefix_keep)).flatten().map(|n| (n, "<Br/>")), false);
    let all = vec![true; incoming.units.len()];
    // An emptied range stays as its empty paragraph range, the place the participant's copy
    // writes into next (`Story::anchor`).
    let middle = incoming.body(&all, (has_middle && has_suffix).then(|| incoming.last_unit(&all)).flatten().map(|n| (n, "<Br/>")), !has_middle);
    let suffix = host.body(&suffix_keep, None, false);
    let root = &host.ix.nodes[host.root];
    let mut out = t[..root.open_end].to_owned();
    let mut prev = root.open_end;
    let mut placed = false;
    for &c in host.ix.children(host.root) {
        let child = &host.ix.nodes[c];
        if matches!(host.ix.local(t, c), "ParagraphStyleRange" | "Change") {
            if !placed {
                out.push_str(&prefix);
                out.push_str(&middle);
                out.push_str(&suffix);
                placed = true;
            }
        } else {
            out.push_str(&t[prev..child.end]);
        }
        prev = child.end;
    }
    if !placed {
        out.push_str(&middle);
    }
    out.push_str(&t[prev..]);
    let next = Story::parse(&out)?;
    let count = if has_middle {
        next.paragraphs.checked_sub(range.start + (host.paragraphs - range.end)).ok_or("staleRange")?
    } else {
        0
    };
    let start = range.start.min(next.paragraphs);
    let new = start..start + count;
    // The host keeps an empty participant range as an empty place; the participant's copy
    // then shows the host's formatting there. Anything else must read back unchanged.
    if has_middle && next.clip(new.clone()) != incoming.text {
        return Err("outsideRange");
    }
    if !has_middle && strip(&host.clip(range.clone()))? != strip(&incoming.text)? {
        return Err("outsideRange");
    }
    Ok((out, new))
}

/// A story part without its paragraph ranges: what a participant may not change.
fn strip(part: &str) -> Result<String, &'static str> {
    let s = Story::parse(part)?;
    let root = &s.ix.nodes[s.root];
    let mut out = s.text[..root.open_end].to_owned();
    let mut prev = root.open_end;
    for &c in s.ix.children(s.root) {
        let child = &s.ix.nodes[c];
        if !matches!(s.ix.local(&s.text, c), "ParagraphStyleRange" | "Change") {
            out.push_str(&s.text[prev..child.end]);
        }
        prev = child.end;
    }
    out.push_str(&s.text[prev..]);
    Ok(out)
}

/// Moves `range` from paragraphs `old` to paragraphs `new` (both fingerprint lists).
/// Matched paragraphs keep their side. A changed paragraph inside the range stays inside;
/// a paragraph inserted right before or after the range is outside it.
pub fn follow(old: &[String], new: &[String], range: Range<usize>) -> Range<usize> {
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Side { Before, In, After }
    let side = |i: usize| if i < range.start { Side::Before } else if i < range.end { Side::In } else { Side::After };
    // The longest common subsequence, after the common start and end.
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (o, n) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut table = vec![vec![0u32; n.len() + 1]; o.len() + 1];
    for i in (0..o.len()).rev() {
        for j in (0..n.len()).rev() {
            table[i][j] = if o[i] == n[j] { table[i + 1][j + 1] + 1 } else { table[i + 1][j].max(table[i][j + 1]) };
        }
    }
    let mut pairs: Vec<(usize, usize)> = (0..head).map(|k| (k, k)).collect();
    let (mut i, mut j) = (0, 0);
    while i < o.len() && j < n.len() {
        if o[i] == n[j] {
            pairs.push((head + i, head + j));
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs.extend((0..tail).map(|k| (old.len() - tail + k, new.len() - tail + k)));
    let mut sides = vec![Side::Before; new.len()];
    let mut anchors = vec![(None, None)];
    anchors.extend(pairs.iter().map(|&(a, b)| (Some(a), Some(b))));
    anchors.push((None, None));
    for w in anchors.windows(2) {
        let ((oa, na), (ob, nb)) = (w[0], w[1]);
        let olds = oa.map_or(0, |x| x + 1)..ob.unwrap_or(old.len());
        let news = na.map_or(0, |x| x + 1)..nb.unwrap_or(new.len());
        if let Some(b) = na {
            sides[b] = side(oa.unwrap());
        }
        if news.is_empty() {
            continue;
        }
        if !olds.is_empty() {
            // Changed paragraphs take the side of the old paragraph in the same place.
            for (k, s) in news.clone().enumerate() {
                sides[s] = side(olds.start + k.min(olds.len() - 1));
            }
        } else {
            let left = oa.map_or(Side::Before, side);
            let right = ob.map_or(Side::After, side);
            let s = if left == Side::In && right == Side::In { Side::In } else if left == Side::After { Side::After } else if right == Side::Before { Side::Before } else if left == Side::In { Side::After } else { Side::Before };
            for k in news {
                sides[k] = s;
            }
        }
    }
    let before = sides.iter().filter(|s| **s == Side::Before).count();
    let inside = sides.iter().filter(|s| **s == Side::In).count();
    before..before + inside
}

/// Sets the thread links of text frame `frame` inside `xml` ("n": none).
pub fn relink(xml: &str, frame: &str, previous: Option<&str>, next: Option<&str>) -> Result<String, &'static str> {
    let ix = Index::scan(xml).map_err(|_| "invalidObject")?;
    let i = (0..ix.nodes.len())
        .find(|&i| ix.attr(xml, i, "Self") == Some(frame) && matches!(ix.local(xml, i), "TextFrame" | "TextPath"))
        .ok_or("invalidObject")?;
    let mut edits = Vec::new();
    for a in ix.attrs(xml, i) {
        let value = match &xml[a.name.0..a.name.1] {
            "PreviousTextFrame" => previous.unwrap_or("n"),
            "NextTextFrame" => next.unwrap_or("n"),
            _ => continue,
        };
        edits.push((a.value.0..a.value.1, value));
    }
    let mut out = xml.to_owned();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    for (r, v) in edits {
        out.replace_range(r, v);
    }
    Ok(out)
}
/// The thread links of text frame `frame` in `xml`.
pub fn links(xml: &str, frame: &str) -> Option<(String, String)> {
    let ix = Index::scan(xml).ok()?;
    let i = (0..ix.nodes.len()).find(|&i| ix.attr(xml, i, "Self") == Some(frame))?;
    let get = |name| ix.attr(xml, i, name).unwrap_or("n").to_owned();
    Some((get("PreviousTextFrame"), get("NextTextFrame")))
}

/// What `person`'s working copy holds for object `id` whose host XML is `xml`: the current
/// range of a kept story, or a kept-thread frame linked only to the assigned frames.
/// `None`: the object goes as it is.
pub fn project(space: &super::space::Space, document: &str, person: &str, id: &str, xml: &str) -> Result<Option<String>, &'static str> {
    if let Some(key) = space.kept_assignment(document, person, id) {
        let story = Story::parse(xml)?;
        let range = space.kept[document][id].current(&story.fingerprints()).remove(key).ok_or("invalidKeptRange")?;
        return story.sections(&range.sections()).map(Some);
    }
    if let Some((_, previous, next)) = space.kept_frame(document, person, id) {
        return relink(xml, id, previous, next).map(Some);
    }
    Ok(None)
}

/// The part text of story `story`.
pub fn story_part<'a>(editor: &'a folio_edit::Editor, story: &str) -> Option<&'a str> {
    editor.part(&format!("Stories/Story_{story}.xml")).or_else(|| {
        let tag = format!("<Story Self=\"{story}\"");
        editor.parts().iter().find(|(n, x)| n.starts_with("Stories/") && x.contains(&tag)).map(|(_, x)| x.as_str())
    })
}

/// The kept threads of `catalog`'s document moved to the host's paragraphs now, with the
/// overflow the host composition measures (`Catalog::flows`). `None`: nothing changed.
pub fn followed(
    space: &super::space::Space,
    editor: &folio_edit::Editor,
    catalog: &super::catalog::Catalog,
) -> Option<BTreeMap<String, KeptThread>> {
    let mut stories = space.kept.get(&catalog.document)?.clone();
    let mut changed = false;
    for (id, thread) in &mut stories {
        let Some(story) = story_part(editor, id).and_then(|x| Story::parse(x).ok()) else { continue };
        changed |= thread.advance(story.fingerprints());
        let Some(flow) = catalog.flows.get(id) else { continue };
        for range in thread.ranges.values_mut() {
            let at: Vec<_> = range.frames.iter().filter_map(|f| flow.frames.iter().position(|x| &x.frame == f)).collect();
            if at.len() != range.frames.len() {
                continue;
            }
            let overflow = flow.section_overflow(&range.sections(), &at);
            changed |= overflow != range.overflow;
            range.overflow = overflow;
        }
    }
    changed.then_some(stories)
}

/// An object a kept-thread assignment edits in a projected form (design 16-23).
pub enum KeptObject {
    /// Paragraphs `range` of the story.
    Story { host: Story, ranges: Vec<Range<usize>> },
    /// An assigned frame, linked in the working copy to `shown` (previous, next) and in the
    /// host document to `host`.
    Frame { id: String, shown: (String, String), host: (String, String) },
}
impl KeptObject {
    /// `xml`: the object's host XML now. The ranges are those recorded (`followed` first).
    pub fn find(space: &super::space::Space, document: &str, assignment: &str, object: &str, xml: &str) -> Result<Option<Self>, &'static str> {
        let Some(stories) = space.kept.get(document) else { return Ok(None) };
        if let Some(range) = stories.get(object).and_then(|t| t.ranges.get(assignment)) {
            let host = Story::parse(xml)?;
            let ranges = space.kept[document][object].current(&host.fingerprints()).remove(assignment).unwrap_or_else(|| range.clone()).sections();
            return Ok(Some(Self::Story { host, ranges }));
        }
        for thread in stories.values() {
            if let Some(range) = thread.ranges.get(assignment)
                && let Some(i) = range.frames.iter().position(|f| f == object)
            {
                let previous = i.checked_sub(1).map_or("n", |p| range.frames[p].as_str()).to_owned();
                let next = range.frames.get(i + 1).map_or("n", String::as_str).to_owned();
                let host = links(xml, object).ok_or("invalidObject")?;
                return Ok(Some(Self::Frame { id: object.to_owned(), shown: (previous, next), host }));
            }
        }
        Ok(None)
    }
    /// What the participant holds for `xml`.
    pub fn shown(&self, xml: &str) -> Result<String, &'static str> {
        match self {
            Self::Story { host, ranges } => host.sections(ranges),
            Self::Frame { id, shown, .. } => relink(xml, id, Some(&shown.0).filter(|s| *s != "n").map(String::as_str), Some(&shown.1).filter(|s| *s != "n").map(String::as_str)),
        }
    }
    /// The host XML for a participant's `incoming` XML, and for a story the range its
    /// paragraphs take. Fails when `incoming` changes more than the range text, or a frame's
    /// thread links (they are locked).
    pub fn restore(&self, incoming: &str) -> Result<(String, Option<Vec<Range<usize>>>), &'static str> {
        match self {
            Self::Story { host, ranges } => {
                let (xml, range) = host.restore_sections(ranges, &Story::parse(incoming)?)?;
                Ok((xml, Some(range)))
            }
            Self::Frame { id, shown, host } => {
                if links(incoming, id).as_ref() != Some(shown) {
                    return Err("threadLocked");
                }
                fn keep(s: &str) -> Option<&str> {
                    (s != "n").then_some(s)
                }
                Ok((relink(incoming, id, keep(&host.0), keep(&host.1))?, None))
            }
        }
    }
}

/// One assignment's part of a kept thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Paragraphs [start, end) of the story.
    pub start: usize,
    pub end: usize,
    /// Later, disjoint paragraph ranges in frame order. Older records contain only start/end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub following: Vec<Range<usize>>,
    /// The assigned frames of the story in thread order.
    pub frames: Vec<String>,
    /// Lines of the range that the host's composition sets outside these frames (0: it fits).
    #[serde(default)]
    pub overflow: usize,
    /// Whether the host thread has frames before / after the assigned ones.
    #[serde(default)]
    pub before: bool,
    #[serde(default)]
    pub after: bool,
}
pub fn frame_runs(indices: &[usize]) -> Vec<Range<usize>> {
    indices.chunk_by(|a, b| a + 1 == *b).map(|run| run[0]..run[run.len() - 1] + 1).collect()
}
impl Kept {
    pub fn sections(&self) -> Vec<Range<usize>> {
        std::iter::once(self.range()).chain(self.following.iter().cloned()).collect()
    }
    pub fn set_sections(&mut self, sections: Vec<Range<usize>>) {
        let mut iter = sections.into_iter();
        let first = iter.next().expect("a kept assignment has a first range");
        (self.start, self.end) = (first.start, first.end);
        self.following = iter.collect();
    }

    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// A story kept threaded across assignments. Host-only state (`.folio/collab/`): the
/// paragraph fingerprints never leave the host.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KeptThread {
    /// The story's paragraph fingerprints when the ranges were last moved.
    pub paragraphs: Vec<String>,
    /// Assignment id → its range.
    pub ranges: BTreeMap<String, Kept>,
}
impl KeptThread {
    /// The ranges for the story as it is now, without recording anything.
    pub fn current(&self, now: &[String]) -> BTreeMap<String, Kept> {
        self.ranges
            .iter()
            .map(|(k, r)| {
                let mut moved = r.clone();
                if self.paragraphs.as_slice() != now {
                    moved.set_sections(r.sections().into_iter().map(|part| follow(&self.paragraphs, now, part)).collect());
                }
                (k.clone(), moved)
            })
            .collect()
    }
    /// Records the story's current paragraphs and the ranges moved to them.
    pub fn advance(&mut self, now: Vec<String>) -> bool {
        if self.paragraphs == now {
            return false;
        }
        self.ranges = self.current(&now);
        self.paragraphs = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(paragraphs: &[&str]) -> String {
        let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><idPkg:Story xmlns:idPkg="x" DOMVersion="20.0"><Story Self="u10"><StoryPreference OpticalMarginAlignment="false"/>"#);
        for (i, p) in paragraphs.iter().enumerate() {
            s.push_str("\n\t<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/$ID/NormalParagraphStyle\"><CharacterStyleRange AppliedCharacterStyle=\"n\">");
            s.push_str(&format!("<Content>{p}</Content>"));
            if i + 1 < paragraphs.len() {
                s.push_str("<Br/>");
            }
            s.push_str("</CharacterStyleRange></ParagraphStyleRange>");
        }
        s.push_str("\n</Story></idPkg:Story>");
        s
    }
    fn texts(part: &str) -> Vec<String> {
        let s = Story::parse(part).unwrap();
        let mut out = vec![String::new(); s.paragraphs];
        for u in &s.units {
            if u.kind == Kind::Text {
                let n = &s.ix.nodes[u.node];
                out[u.paragraph].push_str(&s.text[n.open_end..n.close_start]);
            }
        }
        out
    }

    #[test]
    fn disjoint_sections_keep_the_gap_and_apply_as_one_story() {
        let host = Story::parse(&story(&["before", "first", "hidden", "second", "after"])).unwrap();
        let sections = [1..2, 3..4];
        let shown = host.sections(&sections).unwrap();
        assert_eq!(texts(&shown), ["first", "second"]);
        assert!(!shown.contains("hidden"));
        let edited = shown.replace("first", "one</Content><Br/><Content>two").replace("second", "three");
        let (next, taken) = host.restore_sections(&sections, &Story::parse(&edited).unwrap()).unwrap();
        assert_eq!(texts(&next), ["before", "one", "two", "hidden", "three", "after"]);
        assert_eq!(taken, [1..3, 4..5]);
        assert!(!next.contains("FolioThreadJoin"));
        assert_eq!(Story::parse(&next).unwrap().sections(&taken).unwrap(), edited);
        for changed in [edited.replace("FolioThreadJoin", "Lost"), edited.replace("Join=\"0\"", "Join=\"1\""),
                        edited.replace("<Br/>", "<Br FolioThreadJoin=\"0\"/>")] {
            assert!(host.restore_sections(&sections, &Story::parse(&changed).unwrap()).is_err());
        }
    }

    #[test]
    fn a_clip_holds_only_the_range_paragraphs() {
        let host = Story::parse(&story(&["P1-A", "P2-B", "P2-C", "P3-D"])).unwrap();
        assert_eq!(host.paragraphs, 4);
        let clip = host.clip(1..3);
        assert_eq!(texts(&clip), ["P2-B", "P2-C"]);
        assert!(!clip.contains("P1-A") && !clip.contains("P3-D"));
        assert!(clip.contains("<StoryPreference"));
        // The last paragraph of the range keeps no return.
        assert_eq!(clip.matches("<Br/>").count(), 1);
        let empty = host.clip(2..2);
        assert_eq!(texts(&empty), [""]);
        assert!(!empty.contains("P2-") && empty.contains("CharacterStyleRange"));
    }

    #[test]
    fn a_spliced_range_reads_back_exactly() {
        let host = Story::parse(&story(&["P1-A", "P2-B", "P3-C"])).unwrap();
        let sent = host.clip(1..2).replace("P2-B", "P2-B1</Content><Br/><Content>P2-B2");
        let (next, range) = splice(&host, 1..2, &Story::parse(&sent).unwrap()).unwrap();
        assert_eq!(texts(&next), ["P1-A", "P2-B1", "P2-B2", "P3-C"]);
        assert_eq!(range, 1..3);
        assert_eq!(Story::parse(&next).unwrap().clip(range), sent);
        // The range at the end and at the start.
        let end = host.clip(2..3).replace("P3-C", "P3-X");
        let (next, range) = splice(&host, 2..3, &Story::parse(&end).unwrap()).unwrap();
        assert_eq!(texts(&next), ["P1-A", "P2-B", "P3-X"]);
        assert_eq!(range, 2..3);
        let start = host.clip(0..1).replace("P1-A", "P1-X");
        let (next, _) = splice(&host, 0..1, &Story::parse(&start).unwrap()).unwrap();
        assert_eq!(texts(&next), ["P1-X", "P2-B", "P3-C"]);
    }

    #[test]
    fn an_emptied_range_keeps_its_place_and_takes_new_text() {
        let host = Story::parse(&story(&["P1-A", "P2-B", "P3-C"])).unwrap();
        let empty = host.clip(1..2).replace("<Content>P2-B</Content>", "");
        let (next, range) = splice(&host, 1..2, &Story::parse(&empty).unwrap()).unwrap();
        assert_eq!(texts(&next), ["P1-A", "P3-C"]);
        assert_eq!(range, 1..1);
        let host = Story::parse(&next).unwrap();
        let sent = host.clip(1..1).replace("<CharacterStyleRange AppliedCharacterStyle=\"n\">", "<CharacterStyleRange AppliedCharacterStyle=\"n\"><Content>NEW</Content>");
        let (next, range) = splice(&host, 1..1, &Story::parse(&sent).unwrap()).unwrap();
        assert_eq!(texts(&next), ["P1-A", "NEW", "P3-C"]);
        assert_eq!(range, 1..2);
    }

    #[test]
    fn story_settings_and_outside_text_are_refused() {
        let host = Story::parse(&story(&["P1-A", "P2-B", "P3-C"])).unwrap();
        let sent = host.clip(1..2).replace("OpticalMarginAlignment=\"false\"", "OpticalMarginAlignment=\"true\"");
        assert_eq!(splice(&host, 1..2, &Story::parse(&sent).unwrap()).err(), Some("outsideRange"));
    }

    #[test]
    fn ranges_follow_host_paragraphs() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let old = f(&["a", "b", "c", "d"]);
        // A paragraph added before the range moves it.
        assert_eq!(follow(&old, &f(&["x", "a", "b", "c", "d"]), 1..3), 2..4);
        // Inserted right before or right after the range: outside.
        assert_eq!(follow(&old, &f(&["a", "x", "b", "c", "d"]), 1..3), 2..4);
        assert_eq!(follow(&old, &f(&["a", "b", "c", "x", "d"]), 1..3), 1..3);
        // Inserted inside: inside. A changed paragraph stays inside.
        assert_eq!(follow(&old, &f(&["a", "b", "x", "c", "d"]), 1..3), 1..4);
        assert_eq!(follow(&old, &f(&["a", "B", "c", "d"]), 1..3), 1..3);
        // All range paragraphs removed: an empty range in their place.
        assert_eq!(follow(&old, &f(&["a", "d"]), 1..3), 1..1);
        // Two ranges of one story never overlap.
        let new = f(&["a", "b", "x", "c", "d", "y"]);
        let (one, two) = (follow(&old, &new, 1..2), follow(&old, &new, 2..4));
        assert!(one.end <= two.start, "{one:?} {two:?}");
    }

    #[test]
    fn characters_map_to_paragraphs() {
        let host = Story::parse(&story(&["ab", "cd", "ef"])).unwrap();
        // a b ⏎ c d ⏎ e f
        assert_eq!([0, 2, 3, 5, 6, 7].map(|c| host.paragraph_at(c)), [0, 0, 1, 1, 2, 2]);
        assert_eq!(host.paragraph_start(2), 6);
        assert_eq!(host.paragraph_end(1), 5);
    }

    #[test]
    fn inline_objects_go_with_their_paragraph() {
        let part = r#"<idPkg:Story><Story Self="u1"><ParagraphStyleRange><CharacterStyleRange><Content>a</Content><Table Self="t"><Cell><ParagraphStyleRange><CharacterStyleRange><Content>cell</Content><Br/></CharacterStyleRange></ParagraphStyleRange></Cell></Table><Br/><Content>b</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
        let s = Story::parse(part).unwrap();
        assert_eq!(s.paragraphs, 2);
        assert!(s.clip(0..1).contains("cell") && !s.clip(1..2).contains("cell"));
        let xref = part.replace("<Content>b</Content>", r#"<CrossReferenceSource Self="x1" AppliedFormat="f"><Content>see page 9</Content></CrossReferenceSource>"#);
        let x = Story::parse(&xref).unwrap();
        assert!(x.clip(1..2).contains("see page 9") && !x.clip(0..1).contains("see page 9"));
        let tracked = part.replace("<Content>b</Content>", "<Change><Content>b</Content></Change>");
        assert_eq!(Story::parse(&tracked).err(), Some("unsupportedStory"));
    }

    #[test]
    fn a_new_range_leaves_paragraphs_of_another_range_and_old_records_read() {
        use super::super::space::{Assignment, Permission, Phase, Space};
        // A space record written before 16-23 has no ranges.
        let mut record = serde_json::to_value(Space::default()).unwrap();
        assert!(record.get("kept").is_none());
        record.as_object_mut().unwrap().remove("kept");
        let old: Space = serde_json::from_value(record).unwrap();
        assert!(old.kept.is_empty());
        let mut space = Space::default();
        let paragraphs: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        for key in ["a", "b", "c"] {
            space.assignments.insert(key.into(), Assignment {
                person: key.into(), document: "d".into(), pages: [key.to_string()].into(), reference_pages: Default::default(),
                permission: Permission::Text, deadline: None, phase: Phase::Ready, edited_since_submission: false,
            });
        }
        let kept = |start, end, frame: &str| Kept { start, end, following: vec![], frames: vec![frame.into()], overflow: 0, before: true, after: true };
        space.keep_threads("a", vec![("s".into(), kept(2, 5, "f2"), paragraphs.clone())]).unwrap();
        // The composition put a's last paragraph on b's page: b starts after it.
        let fitted = space.fit_kept("d", vec![("s".into(), kept(4, 8, "f3"), paragraphs.clone())]).unwrap();
        assert_eq!((fitted[0].1.start, fitted[0].1.end), (5, 8));
        space.keep_threads("b", vec![("s".into(), kept(4, 8, "f3"), paragraphs.clone())]).unwrap();
        assert_eq!(space.kept["d"]["s"].ranges["b"].range(), 5..8);
        // A range inside the new one, or a shared frame, refuses.
        assert_eq!(space.fit_kept("d", vec![("s".into(), kept(1, 9, "f9"), paragraphs.clone())]).err(), Some("keptThreadOverlap"));
        assert_eq!(space.fit_kept("d", vec![("s".into(), kept(8, 9, "f3"), paragraphs.clone())]).err(), Some("keptThreadOverlap"));
        // Ranges of an ended assignment do not count.
        space.assignments.get_mut("a").unwrap().phase = Phase::Revoked;
        let fitted = space.fit_kept("d", vec![("s".into(), kept(1, 5, "f2"), paragraphs)]).unwrap();
        assert_eq!(fitted[0].1.range(), 1..5);
    }

    #[test]
    fn kept_frames_show_only_assigned_links_and_refuse_link_changes() {
        use super::super::space::Space;
        let mut space = Space::default();
        let mut thread = KeptThread::default();
        thread.ranges.insert("a".into(), Kept { start: 0, end: 1, following: vec![], frames: vec!["f2".into()], overflow: 0, before: true, after: true });
        space.kept.entry("d".into()).or_default().insert("s".into(), thread);
        let host = r#"<TextFrame Self="f2" ParentStory="s" PreviousTextFrame="f1" NextTextFrame="f3"/>"#;
        let k = KeptObject::find(&space, "d", "a", "f2", host).unwrap().unwrap();
        let shown = k.shown(host).unwrap();
        assert_eq!(links(&shown, "f2"), Some(("n".into(), "n".into())));
        // The working copy's own links come back as the host's links.
        assert_eq!(k.restore(&shown).unwrap().0, host);
        let moved = shown.replace("ParentStory", "ItemTransform=\"1 0 0 1 5 0\" ParentStory");
        assert!(k.restore(&moved).unwrap().0.contains("NextTextFrame=\"f3\""));
        // Linking or unlinking in the working copy is refused.
        let linked = relink(&shown, "f2", None, Some("f9")).unwrap();
        assert_eq!(k.restore(&linked).err(), Some("threadLocked"));
        // Another assignment's frame is not a kept object of this one.
        assert!(KeptObject::find(&space, "d", "b", "f2", host).unwrap().is_none());
    }
}
