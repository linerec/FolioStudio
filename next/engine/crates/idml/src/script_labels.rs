//! Keyed labels attached directly to their document or page item in an IDML part.
use crate::xml::{self, Element};

pub fn read(text: &str, key: &str) -> Vec<(String, String)> {
    fn visit(node: &Element<'_>, key: &str, out: &mut Vec<(String, String)>) {
        if let Some(labels) = node.child("Properties").and_then(|p| p.child("Label")) {
            for pair in labels.children_named("KeyValuePair") {
                if pair.attr("Key") == Some(key) && let Some(value) = pair.attr("Value") {
                    let owner = if node.name == "Document" { Some("") } else { node.attr("Self") };
                    if let Some(id) = owner { out.push((id.to_owned(), value.to_owned())); }
                }
            }
        }
        for child in node.elements() { visit(child, key, out); }
    }
    let mut out = Vec::new();
    if text.contains(key) && let Ok(root) = xml::parse(text) { visit(&root, key, &mut out); }
    out
}
