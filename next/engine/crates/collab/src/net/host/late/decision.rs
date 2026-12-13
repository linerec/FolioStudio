//! Append the decision before publication. A crash before save leaves the
//! affected parts at their previous hashes, exactly like a later undo.
use super::*;
use crate::store::journal::{child, immutable};
use folio_edit::{Editor, ExternalChange};
use std::collections::{BTreeMap, BTreeSet};

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Decision {
    pub choice: String,
    time: u64,
    before: BTreeMap<String, Option<Digest>>,
}

fn hash(editor: &Editor, part: &str) -> Option<Digest> {
    editor.part(part).map(|s| Digest::of(s.as_bytes()))
}

pub(super) fn previous(
    journal: &Journal,
    key: &Digest,
    editor: &Editor,
) -> io::Result<(usize, Option<Decision>)> {
    let root = journal.late_dir("decisions")?;
    if !root.join(key.as_str()).try_exists()? {
        return Ok((0, None));
    }
    let dir = child(&root, key.as_str(), true)?;
    let n = fs::read_dir(&dir)?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    if n == 0 {
        return Ok((0, None));
    }
    let last: Decision = serde_json::from_slice(&fs::read(child(&dir, &n.to_string(), false)?)?)?;
    let undone = !last.before.is_empty()
        && last
            .before
            .iter()
            .all(|(part, old)| hash(editor, part) == *old);
    Ok((n, (!undone).then_some(last)))
}

pub(super) fn record(
    journal: &Journal,
    key: &Digest,
    n: usize,
    choice: &str,
    editor: &Editor,
    candidate: &Editor,
) -> io::Result<Option<Editor>> {
    let mut old = BTreeMap::new();
    let mut changes = Vec::new();
    if choice != "KeepHost" {
        let names: BTreeSet<_> = editor
            .parts()
            .keys()
            .chain(candidate.parts().keys())
            .collect();
        for part in names {
            if editor.part(part) == candidate.part(part) {
                continue;
            }
            old.insert(part.clone(), hash(editor, part));
            changes.push(ExternalChange::Part {
                part: part.clone(),
                before: editor.part(part).map(str::to_owned),
                after: candidate.part(part).map(str::to_owned),
            });
        }
    }
    let result = if changes.is_empty() {
        None
    } else {
        let mut single = editor.clone();
        single
            .apply_restore("종료 후 도착한 변경 적용", changes, false)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Some(single)
    };
    let dir = child(&journal.late_dir("decisions")?, key.as_str(), true)?;
    let decision = Decision {
        choice: choice.into(),
        time: super::super::now(),
        before: old,
    };
    immutable(
        &child(&dir, &(n + 1).to_string(), false)?,
        &serde_json::to_vec(&decision)?,
    )?;
    Ok(result)
}
