use crate::Session;
use folio_edit::Editor;
use folio_model::ItemKind;
use std::collections::BTreeMap;

fn overflow(session: &Session) -> BTreeMap<&str, usize> {
    let mut shown: BTreeMap<_, usize> = session.layout.overset.iter().map(|s| (s.as_str(), 0)).collect();
    if shown.is_empty() { return shown; }
    for spread in session.doc.spreads.iter().chain(session.doc.master_spreads.iter()) {
        for item in &spread.items {
            item.walk(&mut |item| {
                if let ItemKind::TextFrame(frame) = &item.kind {
                    if let Some(end) = shown.get_mut(frame.story.as_str()) {
                        if let Some(lines) = session.layout.frames.get(&item.id) {
                            *end = (*end).max(lines.lines.iter().map(|line| line.end).max().unwrap_or(0));
                        }
                    }
                }
            });
        }
    }
    for (id, count) in &mut shown {
        let total = session.doc.stories.get(*id).map(folio_idml::story_chars).unwrap_or(0);
        *count = total.saturating_sub(*count);
    }
    shown
}

pub(super) fn change(old: &Session, before: &Editor, next: &Session, after: &Editor) -> Option<(bool, bool)> {
    let applied: BTreeMap<_, _> = old.doc.spreads.iter().flat_map(|s| &s.pages)
        .map(|p| (&p.id, &p.master)).collect();
    let parent = next.doc.spreads.iter().flat_map(|s| &s.pages)
        .any(|p| applied.get(&p.id).is_some_and(|m| **m != p.master))
        || before.parts().iter().filter(|(path, _)| path.starts_with("MasterSpreads/"))
            .ne(after.parts().iter().filter(|(path, _)| path.starts_with("MasterSpreads/")));
    if !parent && before.part("Resources/Styles.xml") == after.part("Resources/Styles.xml") { return None; }
    let overset = overflow(old) != overflow(next);
    (parent || overset).then_some((parent, overset))
}
