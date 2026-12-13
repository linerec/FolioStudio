use super::describe;
use crate::{WordEdit, words};
use roxmltree::Document;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

#[derive(Default, Serialize)]
struct ObjectVersion {
    text: String,
    fields: BTreeMap<String, String>,
}

impl ObjectVersion {
    fn read(xml: Option<&str>) -> io::Result<Self> {
        let Some(xml) = xml.filter(|s| !s.is_empty()) else {
            return Ok(Self::default());
        };
        let doc = Document::parse(xml).map_err(io::Error::other)?;
        let root = doc.root_element();
        let text = describe(root, root.tag_name().name(), "", String::new()).text;
        let mut fields = BTreeMap::new();
        for (index, node) in root.descendants().filter(|n| n.is_element()).enumerate() {
            let name = node
                .attribute("Self")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} [{}]", node.tag_name().name(), index));
            for attr in node.attributes() {
                fields.insert(format!("{name} / {}", attr.name()), attr.value().to_owned());
            }
            if node.tag_name().name() != "Content"
                && node.children().all(|child| !child.is_element())
                && let Some(value) = node.text().filter(|text| !text.trim().is_empty())
            {
                fields.insert(name, value.to_owned());
            }
        }
        Ok(Self { text, fields })
    }
}

#[derive(Serialize)]
pub struct FieldChange {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

#[derive(Serialize)]
pub struct ObjectComparison {
    base: String,
    left: String,
    right: String,
    words: Vec<WordEdit>,
    changes: Vec<FieldChange>,
}

/// Describe the same stored object in a common original and two competing revisions.
pub fn compare_object(
    base: &str,
    host: Option<&str>,
    incoming: &str,
) -> io::Result<ObjectComparison> {
    let left = ObjectVersion::read(host)?;
    let right = ObjectVersion::read(Some(incoming))?;
    let names: BTreeSet<_> = left.fields.keys().chain(right.fields.keys()).collect();
    let changes = names
        .into_iter()
        .filter_map(|name| {
            let before = left.fields.get(name);
            let after = right.fields.get(name);
            (before != after).then(|| FieldChange {
                name: name.clone(),
                before: before.cloned(),
                after: after.cloned(),
            })
        })
        .collect();
    Ok(ObjectComparison {
        base: ObjectVersion::read(Some(base))?.text,
        words: words::edits(&left.text, &right.text),
        left: left.text,
        right: right.text,
        changes,
    })
}

#[test]
fn compares_content_properties_and_deleted_objects() {
    let a = r#"<Story Self="a"><Content>First old word</Content><Size>12</Size></Story>"#;
    let b = a.replace("old", "new").replace("12", "14");
    let diff = compare_object(a, Some(a), &b).unwrap();
    assert_eq!(diff.words[0].removed, ["old"]);
    assert_eq!(diff.words[0].inserted, ["new"]);
    assert_eq!(diff.changes[0].before.as_deref(), Some("12"));
    assert_eq!(
        compare_object(a, None, &b).unwrap().words[0].inserted.len(),
        3
    );
}
