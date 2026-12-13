use super::*;
use std::sync::Arc;

#[derive(Debug)]
pub(super) struct Wrapper {
    open: String,
    close: String,
    source: Option<String>,
    contains_ranges: bool,
    xml_element: bool,
}

pub(super) type Path = Vec<Arc<Wrapper>>;

pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

pub(super) fn refusal(tag: &str) -> EditError {
    unsupported(format!(
        "이 글에는 편집할 수 없는 요소({tag})가 있어 원문을 보존했습니다."
    ))
}

fn supported(tag: &str) -> bool {
    matches!(tag, "HyperlinkTextSource" | "XMLElement")
}

impl Story {
    pub(super) fn read_children(
        &mut self,
        t: &str,
        ix: &Index,
        parent: usize,
        p: usize,
        character: Option<usize>,
        path: &Path,
        editorial: bool,
    ) -> Result<(), EditError> {
        check_container(t, ix, parent)?;
        for &node in ix.children(parent) {
            let tag = ix.local(t, node);
            let n = &ix.nodes[node];
            if tag == "Properties"
                && matches!(
                    ix.local(t, parent),
                    "CharacterStyleRange" | "ParagraphStyleRange"
                )
            {
                continue;
            }
            if supported(tag) {
                let start = self.atoms.len();
                let mut nested = path.clone();
                let metadata_end = ix
                    .children(node)
                    .iter()
                    .take_while(|&&child| {
                        tag == "XMLElement" && ix.local(t, child) == "XMLAttribute"
                    })
                    .last()
                    .map_or(n.open_end, |&child| ix.nodes[child].end);
                nested.push(Arc::new(Wrapper {
                    open: t[n.start..metadata_end].into(),
                    close: t[n.close_start..n.end].into(),
                    contains_ranges: character.is_none(),
                    xml_element: tag == "XMLElement",
                    source: (tag == "HyperlinkTextSource")
                        .then(|| ix.value(t, node, "Self"))
                        .flatten(),
                }));
                let nested_char = character.map(|c| {
                    let mut style = self.characters[c].clone();
                    style.path = nested.clone();
                    self.characters.push(style);
                    self.characters.len() - 1
                });
                self.read_children(t, ix, node, p, nested_char, &nested, editorial)?;
                if self.atoms.len() == start {
                    return Err(refusal(tag));
                }
            } else if tag == "XMLAttribute"
                && ix.local(t, parent) == "XMLElement"
                && ix
                    .children(parent)
                    .iter()
                    .take_while(|&&i| ix.local(t, i) == "XMLAttribute")
                    .any(|&i| i == node)
            {
                continue;
            } else if let Some(c) = character {
                self.read_inline(t, ix, node, p, c, editorial)?;
            } else if tag == "CharacterStyleRange" {
                let c = self.characters.len();
                let mut style = Style::read(t, ix, node);
                style.path = path.clone();
                self.characters.push(style);
                self.empty = (p, c);
                self.trailing = None;
                self.read_children(t, ix, node, p, Some(c), path, editorial)?;
            } else {
                return Err(refusal(tag));
            }
        }
        Ok(())
    }

    fn path(&self, atom: &Atom) -> &Path {
        &self.characters[atom.c].path
    }

    pub(super) fn check_paths(&self, footnote: bool) -> Result<(), EditError> {
        use std::collections::BTreeSet;
        let mut seen = BTreeSet::new();
        let mut previous: &[Arc<Wrapper>] = &[];
        let mut previous_style = None;
        let mut paragraphs = 1usize;
        for a in &self.atoms {
            let style = &self.paragraphs[a.p].key;
            if previous_style != Some(style) {
                previous = &[];
            }
            let path = self.path(a);
            for (depth, w) in path.iter().enumerate() {
                if previous.get(depth).is_some_and(|v| Arc::ptr_eq(v, w)) {
                    continue;
                }
                if !seen.insert(Arc::as_ptr(w)) {
                    return Err(refusal("ParagraphStyleRange"));
                }
            }
            previous = path;
            previous_style = Some(style);
            if footnote && a.ch == '\r' {
                paragraphs += 1;
                if paragraphs.is_multiple_of(32) {
                    previous = &[];
                }
            }
        }
        if self.characters.iter().flat_map(|s| &s.path)
            .any(|w| w.xml_element && !seen.contains(&Arc::as_ptr(w)))
        {
            return Err(refusal("XMLElement"));
        }
        Ok(())
    }

    pub(super) fn insertion_path(&self, at: usize) -> Path {
        if at == 0 || at == self.atoms.len() {
            return Vec::new();
        }
        self.path(&self.atoms[at - 1])
            .iter()
            .zip(self.path(&self.atoms[at]))
            .take_while(|(l, r)| Arc::ptr_eq(l, r))
            .map(|(l, _)| l.clone())
            .collect()
    }

    pub(super) fn removed_sources(&self) -> std::collections::BTreeSet<&str> {
        let mut sources: std::collections::BTreeSet<_> = self
            .characters
            .iter()
            .flat_map(|s| &s.path)
            .filter_map(|w| w.source.as_deref())
            .collect();
        if !sources.is_empty() {
            for a in &self.atoms {
                for w in self.path(a) {
                    if let Some(s) = w.source.as_deref() {
                        sources.remove(s);
                    }
                }
                if sources.is_empty() {
                    break;
                }
            }
        }
        sources
    }

    fn group_end(&self, atoms: &[Atom], depth: usize, wrapper: &Arc<Wrapper>) -> usize {
        atoms
            .iter()
            .take_while(|a| {
                self.path(a)
                    .get(depth)
                    .is_some_and(|w| Arc::ptr_eq(w, wrapper))
            })
            .count()
    }

    fn same_run(&self, a: &Atom, b: &Atom) -> bool {
        self.characters[a.c].key == self.characters[b.c].key && a.is_marker() == b.is_marker()
    }

    fn inline_xml(&self, mut atoms: &[Atom], depth: usize, separator: &str) -> String {
        let mut pieces = Vec::new();
        while let Some(first) = atoms.first() {
            let count;
            if let Some(w) = self.path(first).get(depth) {
                count = self.group_end(atoms, depth, w);
                pieces.push(format!(
                    "{}{}{}",
                    w.open,
                    self.inline_xml(&atoms[..count], depth + 1, separator),
                    w.close
                ));
            } else if first.content {
                count = atoms
                    .iter()
                    .take_while(|a| a.content && self.path(a).len() == depth)
                    .count();
                let raw: String = atoms[..count].iter().map(|a| a.raw.as_str()).collect();
                pieces.push(format!("<Content>{raw}</Content>"));
            } else {
                count = 1;
                pieces.push(first.raw.clone());
            }
            atoms = &atoms[count..];
        }
        pieces.join(separator)
    }

    pub(super) fn character_ranges(&self, atoms: &[Atom], depth: usize, separator: &str) -> String {
        let mut pieces = Vec::new();
        let mut start = 0;
        let mut at = 0;
        let flush = |slice: &[Atom], out: &mut Vec<String>| {
            if let Some(a) = slice.first() {
                let style = &self.characters[a.c];
                out.push(style.wrap(&self.inline_xml(slice, depth, &style.separator)));
            }
        };
        while at < atoms.len() {
            let a = &atoms[at];
            if at > start && !self.same_run(&atoms[start], a) {
                flush(&atoms[start..at], &mut pieces);
                start = at;
            }
            if let Some(w) = self.path(a).get(depth) {
                let end = at + self.group_end(&atoms[at..], depth, w);
                if w.contains_ranges || atoms[at..end].iter().any(|b| !self.same_run(a, b)) {
                    flush(&atoms[start..at], &mut pieces);
                    pieces.push(format!(
                        "{}{}{}",
                        w.open,
                        self.character_ranges(&atoms[at..end], depth + 1, separator),
                        w.close
                    ));
                    start = end;
                }
                at = end;
            } else {
                at += 1;
            }
        }
        flush(&atoms[start..], &mut pieces);
        pieces.join(separator)
    }
}
