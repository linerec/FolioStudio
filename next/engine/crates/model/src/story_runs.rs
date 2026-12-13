//! Read a story's runs in text order, including text inside tables and notes.

use crate::{Paragraph, Story, TextRun};

impl Story {
    /// Whether any run matches, in the same text order as `for_each_run`.
    pub fn any_run(&self, mut matches: impl FnMut(&TextRun) -> bool) -> bool {
        self.paragraphs.iter().any(|paragraph| paragraph.any_run(&mut matches))
    }

    /// Visit each run before its table cells and note, then continue with its sibling.
    pub fn for_each_run<'a>(&'a self, visit: &mut impl FnMut(&'a TextRun)) {
        for paragraph in &self.paragraphs {
            paragraph.for_each_run(visit);
        }
    }

    /// Collect all runs in text order.
    pub fn all_runs(&self) -> Vec<&TextRun> {
        let mut runs = Vec::new();
        self.for_each_run(&mut |run| runs.push(run));
        runs
    }
}

impl Paragraph {
    /// Append the paragraph's runs, including nested text, in text order.
    pub fn collect_runs<'a>(&'a self, out: &mut Vec<&'a TextRun>) {
        self.for_each_run(&mut |run| out.push(run));
    }

    fn for_each_run<'a>(&'a self, visit: &mut impl FnMut(&'a TextRun)) {
        self.any_run(&mut |run| {
            visit(run);
            false
        });
    }

    fn any_run<'a>(&'a self, matches: &mut impl FnMut(&'a TextRun) -> bool) -> bool {
        for run in &self.runs {
            if matches(run) {
                return true;
            }
            for table in &run.tables {
                for cell in &table.cells {
                    if cell.paragraphs.iter().any(|paragraph| paragraph.any_run(matches)) {
                        return true;
                    }
                }
            }
            if let Some(note) = &run.note
                && note.paragraphs.iter().any(|paragraph| paragraph.any_run(matches))
            {
                return true;
            }
        }
        false
    }
}
