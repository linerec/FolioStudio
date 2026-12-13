pub(crate) mod object;
use crate::{Category, Change, Hash, Kind, Store, Tree, WordEdit, invalid, words};
use folio_edit::{Editor, object_index::ObjectIndex};
use folio_project::hash::sha256_bytes;
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Error, Result};

#[derive(Default)]
pub struct Attribution {
    pub host: String,
    /// Supplied by the caller's page placement index, including multi-page stories.
    pub pages: BTreeMap<String, Vec<String>>,
    pub contributors: BTreeMap<String, Vec<String>>,
}
impl Attribution {
    /// Pass the accepted journal records between the two revisions.
    pub fn include_journal<'a>(
        &mut self,
        records: impl IntoIterator<Item = &'a crate::EventRecord>,
    ) {
        for record in records {
            if let crate::Payload::Journal { changes, .. } = &record.event.payload {
                for detail in changes {
                    let authors = self
                        .contributors
                        .entry(detail.change.id.clone())
                        .or_default();
                    if !authors.contains(&record.event.author) {
                        authors.push(record.event.author.clone());
                    }
                }
            }
        }
    }
}
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Difference {
    pub change: Change,
    pub words: Vec<WordEdit>,
}
#[derive(Default)]
struct Unit {
    kind: String,
    hash: String,
    part: String,
    pages: Vec<String>,
    text: String,
    order: Vec<String>,
    features: BTreeMap<Category, Vec<String>>,
}
fn group(name: &str) -> Option<Category> {
    if name.contains("Style")
        || matches!(
            name,
            "FillColor"
                | "StrokeColor"
                | "PointSize"
                | "AppliedFont"
                | "FontStyle"
                | "Tracking"
                | "Leading"
        )
    {
        Some(Category::Style)
    } else if name.contains("Transform")
        || name.contains("Bounds")
        || matches!(
            name,
            "Anchor" | "LeftDirection" | "RightDirection" | "PathOpen"
        )
    {
        Some(Category::Geometry)
    } else if name.contains("Link")
        || name.contains("Image")
        || matches!(name, "ActualPpi" | "EffectivePpi" | "Space")
    {
        Some(Category::Image)
    } else {
        None
    }
}
fn describe(node: Node, kind: &str, part: &str, hash: String) -> Unit {
    let mut u = Unit {
        kind: kind.into(),
        part: part.into(),
        hash,
        ..Unit::default()
    };
    if let Some(page) = node.attribute("ParentPage") {
        u.pages.push(page.into());
    }
    if kind == "Page"
        && let Some(page) = node.attribute("Self")
    {
        u.pages.push(page.into());
    }
    for n in node.descendants().filter(|n| n.is_element()) {
        let tag = n.tag_name().name();
        if tag == "Content" {
            for child in n.children().filter(|n| n.is_text()) {
                u.text.push_str(child.text().unwrap_or(""));
            }
        }
        if matches!(tag, "Br" | "ParagraphStyleRange") {
            u.text.push(' ');
        }
        if matches!(tag, "Image" | "EPS" | "PDF" | "Link" | "ImportedPage") {
            u.features
                .entry(Category::Image)
                .or_default()
                .push(tag.into());
        }
        for a in n.attributes() {
            if let Some(cat) = group(a.name()) {
                u.features.entry(cat).or_default().push(format!(
                    "{tag}/{}={}",
                    a.name(),
                    a.value()
                ));
            }
        }
        if let Some(cat) = group(tag)
            && let Some(text) = n.text()
        {
            u.features
                .entry(cat)
                .or_default()
                .push(format!("{tag}={text}"));
        }
    }
    u
}
fn units(store: &Store, tree: &Tree, names: &BTreeSet<&String>) -> Result<BTreeMap<String, Unit>> {
    let mut text = BTreeMap::new();
    let mut out = BTreeMap::new();
    for &name in names {
        let Some(h) = tree.parts.get(name) else {
            continue;
        };
        if name.ends_with(".xml")
            && ["Stories/", "Spreads/", "Resources/Styles"]
                .iter()
                .any(|p| name.starts_with(p))
        {
            text.insert(
                name.clone(),
                String::from_utf8(store.object(h, Kind::Blob)?.0).map_err(Error::other)?,
            );
        } else {
            out.insert(
                name.clone(),
                Unit {
                    kind: "PackagePart".into(),
                    part: name.clone(),
                    hash: h.to_string(),
                    ..Unit::default()
                },
            );
        }
    }
    let editor = Editor::new(text);
    let ix = ObjectIndex::new(&editor, sha256_bytes).map_err(|e| Error::other(e.message))?;
    let rows: BTreeMap<_, _> = ix
        .entries()
        .map(|r| ((r.part.as_str(), r.id.as_str()), r))
        .collect();
    for (part, xml) in editor.parts() {
        let doc = Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .map_err(Error::other)?;
        let mut cursor = 0;
        let mut residual = String::new();
        let mut order = Vec::new();
        for n in doc.descendants().filter(|n| n.is_element()) {
            let Some(id) = n.attribute("Self") else {
                continue;
            };
            let tag = n.tag_name().name();
            let hash = if let Some(row) = rows.get(&(part.as_str(), id)) {
                row.sha256.clone()
            } else if tag == "Page"
                || (part.starts_with("Resources/Styles") && tag.ends_with("Style"))
            {
                sha256_bytes(xml[n.range()].as_bytes())
            } else {
                continue;
            };
            if out
                .insert(id.into(), describe(n, tag, part, hash))
                .is_some()
            {
                return Err(invalid("변경 항목의 식별자가 중복되었습니다."));
            }
            let range = n.range();
            if range.start >= cursor {
                residual.push_str(&xml[cursor..range.start]);
                cursor = range.end;
                order.push(id.to_owned());
            }
        }
        residual.push_str(&xml[cursor..]);
        out.insert(
            part.clone(),
            Unit {
                kind: "PackagePart".into(),
                part: part.clone(),
                hash: sha256_bytes(residual.as_bytes()),
                order,
                ..Unit::default()
            },
        );
    }
    Ok(out)
}
impl Store {
    pub fn compare(
        &self,
        before: &Hash,
        after: &Hash,
        ctx: &Attribution,
    ) -> Result<Vec<Difference>> {
        let _lock = self.guard(false)?;
        let old = self.tree_raw(&self.version_raw(before)?.revision.tree)?;
        let new = self.tree_raw(&self.version_raw(after)?.revision.tree)?;
        self.compare_trees(&old, &new, ctx)
    }
    pub(crate) fn compare_trees(&self, old: &Tree, new: &Tree, ctx: &Attribution) -> Result<Vec<Difference>> {
        let names = old
            .parts
            .keys()
            .chain(new.parts.keys())
            .filter(|p| old.parts.get(*p) != new.parts.get(*p))
            .collect();
        let a = units(self, &old, &names)?;
        let b = units(self, &new, &names)?;
        let mut out = Vec::new();
        for id in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
            let x = a.get(id);
            let y = b.get(id);
            let item = y.or(x).unwrap();
            let mut words = Vec::new();
            let mut cats = BTreeSet::new();
            match (x, y) {
                (Some(x), Some(y)) => {
                    let reordered = x.order != y.order && {
                        let old: BTreeSet<_> = x.order.iter().collect();
                        let new: BTreeSet<_> = y.order.iter().collect();
                        x.order
                            .iter()
                            .filter(|id| new.contains(id))
                            .ne(y.order.iter().filter(|id| old.contains(id)))
                    };
                    if x.hash == y.hash && x.part == y.part && !reordered {
                        continue;
                    }
                    if x.text != y.text {
                        words = words::edits(&x.text, &y.text);
                        cats.insert(Category::Text);
                    }
                    for cat in [Category::Geometry, Category::Image, Category::Style] {
                        if x.features.get(&cat) != y.features.get(&cat) {
                            cats.insert(cat);
                        }
                    }
                    if x.pages != y.pages || x.part != y.part {
                        cats.insert(Category::Geometry);
                    }
                    if cats.is_empty() {
                        cats.insert(if item.kind.ends_with("Style") {
                            Category::Style
                        } else {
                            Category::Other
                        });
                    }
                }
                (None, Some(_)) => {
                    cats.insert(Category::Added);
                }
                _ => {
                    cats.insert(Category::Removed);
                }
            }
            for category in cats {
                let edits = if category == Category::Text {
                    std::mem::take(&mut words)
                } else {
                    vec![]
                };
                out.push(Difference {
                    change: Change {
                        id: id.clone(),
                        kind: item.kind.clone(),
                        pages: ctx.pages.get(id).unwrap_or(&item.pages).clone(),
                        authors: ctx
                            .contributors
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| vec![ctx.host.clone()]),
                        category,
                    },
                    words: edits,
                });
            }
        }
        Ok(out)
    }
}
