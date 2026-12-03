use folio_model::{Document, PageItem};
use std::collections::HashMap;

type Index<'d> = HashMap<&'d str, &'d PageItem>;

pub(crate) struct InlineItems<'d> {
    doc: &'d Document,
    index: Option<Index<'d>>,
    reuse: bool,
}

impl<'d> InlineItems<'d> {
    pub(crate) fn new(doc: &'d Document, reuse: bool) -> Self {
        Self {
            doc,
            index: None,
            reuse,
        }
    }

    pub(crate) fn for_page(&mut self) -> &Index<'d> {
        if !self.reuse {
            self.index = None;
        }
        let doc = self.doc;
        self.index.get_or_insert_with(|| {
            doc.stories
                .values()
                .flat_map(|story| story.all_runs())
                .flat_map(|run| &run.inline)
                .map(|item| (item.id.as_str(), item))
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_model::{Note, Paragraph, Story, TextRun};

    #[test]
    fn nested_items_and_duplicate_ids_keep_story_order_for_every_page() {
        let item = |id: &str| PageItem {
            id: id.into(),
            ..Default::default()
        };
        let nested = TextRun {
            inline: vec![item("same"), item("note")],
            ..Default::default()
        };
        let paragraph = |run| Paragraph {
            runs: vec![run],
            ..Default::default()
        };
        let run = TextRun {
            inline: vec![item("same")],
            note: Some(Box::new(Note {
                paragraphs: vec![paragraph(nested)],
                ..Default::default()
            })),
            ..Default::default()
        };
        let mut doc = Document::default();
        doc.stories.insert(
            "story".into(),
            Story {
                paragraphs: vec![paragraph(run)],
                ..Default::default()
            },
        );
        let nested_run = doc.stories["story"].all_runs()[1];
        for reuse in [false, true] {
            let mut index = InlineItems::new(&doc, reuse);
            for _ in 0..2 {
                let items = index.for_page();
                assert_eq!(items.len(), 2);
                assert!(std::ptr::eq(items["same"], &nested_run.inline[0]));
                assert!(std::ptr::eq(items["note"], &nested_run.inline[1]));
            }
        }
    }
}
