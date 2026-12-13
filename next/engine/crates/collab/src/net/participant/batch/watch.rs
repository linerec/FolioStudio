use super::{Dirty, Editor, ObjectIndex, ParticipantStore};
use serde_json::Value;
use std::{collections::BTreeSet, io};

impl Dirty {
    pub(super) fn watched(&mut self, state: &Value, person: &str) -> io::Result<bool> {
        let document = &self.sample.document;
        let pages: BTreeSet<&str> = state["presence"]["positions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["person"] != person && p["position"]["document"] == *document)
            .filter_map(|p| p["position"]["page"].as_str())
            .collect();
        if pages.is_empty() {
            return Ok(false);
        }
        if self.changed_objects.is_none() {
            let replica = ParticipantStore::open(&self.sample.root)?.load()?;
            let editor = Editor::new(self.sample.parts.clone());
            let index = ObjectIndex::new(&editor, folio_project::hash::sha256_bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
            self.changed_objects = Some(
                index
                    .entries()
                    .filter(|r| {
                        replica
                            .replica
                            .base
                            .get(&r.id)
                            .is_some_and(|base| base.as_str() != r.sha256)
                    })
                    .map(|r| r.id.clone())
                    .collect(),
            );
        }
        Ok(self.changed_objects.iter().flatten().any(|id| {
            state["objectPages"][document][id]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|p| pages.contains(p))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::participant::batch::Sample;
    use serde_json::json;
    use tokio::time::Instant;
    #[test]
    fn only_a_second_viewer_of_the_edited_page_shortens_the_batch() {
        let mut dirty = Dirty {
            sample: Sample {
                document: "issue".into(),
                root: Default::default(),
                parts: Default::default(),
            },
            first: Instant::now(),
            last: Instant::now(),
            changed_objects: Some(vec!["story".into()]),
        };
        let mut state = json!({"objectPages":{"issue":{"story":["12","13"]}},"presence":{"positions":[
            {"person":"editor","position":{"document":"issue","page":"12"}},
            {"person":"host","position":{"document":"issue","page":"15"}}]}});
        assert!(!dirty.watched(&state, "editor").unwrap());
        state["presence"]["positions"][1]["position"]["page"] = json!("13");
        assert!(dirty.watched(&state, "editor").unwrap());
        state["presence"]["positions"][1]["position"]["document"] = json!("other");
        assert!(!dirty.watched(&state, "editor").unwrap());
    }
}
