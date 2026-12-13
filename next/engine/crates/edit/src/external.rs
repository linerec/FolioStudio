//! Apply checked byte changes from outside the local history. Callers validate document semantics.
use super::{EditError, Editor, Outcome, Splice, Txn};
use std::collections::BTreeMap;

/// Byte offsets refer to the UTF-8 part immediately before this change in the batch.
#[derive(Clone, Debug)]
pub enum ExternalChange {
    Text { part: String, at: usize, removed: String, inserted: String },
    Part { part: String, before: Option<String>, after: Option<String> },
}

impl ExternalChange {
    fn part(&self) -> &str {
        match self { Self::Text { part, .. } | Self::Part { part, .. } => part }
    }

    fn unchanged(&self) -> bool {
        match self { Self::Text { removed, inserted, .. } => removed == inserted,
                     Self::Part { before, after, .. } => before == after }
    }

    fn stage(&self, value: &mut Option<String>) -> Result<(), EditError> {
        let stale = || EditError::new("stale", format!("part changed: {}", self.part()));
        match self {
            Self::Text { at, removed, inserted, .. } => {
                let end = at.checked_add(removed.len()).ok_or_else(stale)?;
                let text = value.as_mut().ok_or_else(stale)?;
                if text.get(*at..end) != Some(removed) { return Err(stale()); }
                text.replace_range(*at..end, inserted);
            }
            Self::Part { before, after, .. } => {
                if value != before { return Err(stale()); }
                value.clone_from(after);
            }
        }
        Ok(())
    }
}

impl From<ExternalChange> for Splice {
    fn from(value: ExternalChange) -> Self {
        match value {
            ExternalChange::Text { part, at, removed, inserted } => Splice::Text { part, at, removed, inserted },
            ExternalChange::Part { part, before, after } => Splice::Part { part, before, after },
        }
    }
}

/// Number of unreachable steps beyond the end of each history stack.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryBoundary { pub undo: usize, pub redo: usize }

fn rebase(history: &mut Vec<Txn>, change: &ExternalChange, undo: bool) -> usize {
    let mut x = match change { ExternalChange::Text { at, .. } => *at, _ => 0 };
    for i in (0..history.len()).rev() {
        let splices = &mut history[i].splices;
        let mut cross = |s: &mut Splice| {
            let (Splice::Text { part, at, removed, inserted },
                 ExternalChange::Text { removed: old, inserted: new, .. }) = (&mut *s, change) else {
                return match s { Splice::Text { part, .. } | Splice::Part { part, .. } => part != change.part() };
            };
            if part != change.part() { return true; }
            let (here, there) = if undo { (inserted.len(), removed.len()) } else { (removed.len(), inserted.len()) };
            if x == *at && old.is_empty() && here == 0 { return false; }
            if x + old.len() <= *at {
                *at = *at - old.len() + new.len();
            } else if *at + here <= x {
                x = x - here + there;
            } else { return false; }
            true
        };
        let safe = if undo { splices.iter_mut().rev().all(&mut cross) } else { splices.iter_mut().all(&mut cross) };
        if !safe {
            history.drain(..=i);
            return i + 1;
        }
    }
    0
}

impl Editor {
    pub fn history_boundary(&self) -> HistoryBoundary { self.history_boundary }

    /// Applies the batch atomically without creating a local undo step. Only touched parts are staged.
    pub fn apply_external(&mut self, label: &str, changes: Vec<ExternalChange>) -> Result<Outcome, EditError> {
        self.apply_checked(label, changes, None)
    }

    /// A user-requested restore is one local step, including part creation and removal.
    pub fn apply_restore(&mut self, label: &str, changes: Vec<ExternalChange>, whole: bool) -> Result<Outcome, EditError> {
        self.apply_checked(label, changes, Some(whole))
    }

    fn apply_checked(&mut self, label: &str, changes: Vec<ExternalChange>, restore: Option<bool>) -> Result<Outcome, EditError> {
        let local = restore.is_some();
        if self.group.is_some() || self.preview.is_some() {
            return Err(EditError::new("busy", "finish the group or preview first"));
        }
        let mut staged = BTreeMap::new();
        for change in &changes {
            let part = change.part();
            change.stage(staged.entry(part.to_owned()).or_insert_with(|| self.parts.get(part).cloned()))?;
        }
        staged.retain(|part, value| self.parts.get(part) != value.as_ref());
        let changes: Vec<_> = changes.into_iter().filter(|c| staged.contains_key(c.part()) && !c.unchanged()).collect();
        if !local { for change in &changes {
            self.history_boundary.undo += rebase(&mut self.undo, change, true);
            self.history_boundary.redo += rebase(&mut self.redo, change, false);
        }}
        for (part, content) in staged {
            match content {
                Some(text) => { self.observe_external_ids(&text); self.parts.insert(part.to_owned(), text); }
                None => { self.parts.remove(&part); }
            }
            self.bump(&part);
        }
        let splices: Vec<_> = changes.into_iter().map(Splice::from).collect();
        if splices.is_empty() { return Ok(Outcome { rev: self.rev, label: label.into(), ..Default::default() }); }
        if !local { self.history_epoch += 1; }
        let text_before = if local { self.text_state.clone() } else { Default::default() };
        self.where_is.clear();
        self.merged_cells.clear();
        self.text_state.clear();
        if !local { for step in self.undo.iter_mut().chain(&mut self.redo) {
            step.text_before.clear();
            step.text_after.clear();
        }}
        let previous_lines = (restore == Some(true)).then(|| std::mem::take(&mut self.recompose));
        let recompose = self.parts.keys().filter(|_| previous_lines.is_none()).filter_map(|p| p.strip_prefix("Stories/Story_")?.strip_suffix(".xml").map(str::to_owned)).collect();
        let txn = Txn { stamp: self.part_tick, label: label.into(), commands: vec![], splices, recompose, previous_lines,
                        text_before, text_after: Default::default() };
        let outcome = self.finish(&txn);
        if local {
            self.redo.clear();
            self.history_boundary.redo = 0;
            self.undo.push(txn);
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests;
