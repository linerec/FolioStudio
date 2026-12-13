//! Existing revisions are protected in a kept paragraph. When tracking is enabled, undoing
//! only the new revision records must reproduce the host-issued text around those records.
use super::Story;
use folio_edit::xml::unescape;

fn records(s: &Story) -> Vec<usize> {
    (0..s.ix.nodes.len())
        .filter(|&i| {
            s.ix.local(&s.text, i) == "Change"
                && !s
                    .ix
                    .ancestors(i)
                    .any(|p| s.ix.local(&s.text, p) == "Change")
        })
        .collect()
}

fn text(s: &Story, node: usize) -> String {
    let n = &s.ix.nodes[node];
    if n.empty {
        String::new()
    } else {
        unescape(&s.text[n.open_end..n.close_start])
    }
}

// Old records separate the text into spans, so moving a record across unchanged tracked
// text also fails. New deletions contribute their original text; new insertions contribute
// nothing. Formatting and non-text objects have their own permission checks.
fn spans(s: &Story, old: &[&str], tracking: bool) -> Option<Vec<String>> {
    let mut result = vec![String::new()];
    let mut end = 0;
    for (i, n) in s.ix.nodes.iter().enumerate() {
        if n.start < end {
            continue;
        }
        match s.ix.local(&s.text, i) {
            "Change" => {
                if old.get(result.len() - 1) == Some(&s.xml(i)) {
                    result.push(String::new());
                    end = n.end;
                } else {
                    if !tracking {
                        return None;
                    }
                    match s.ix.attr(&s.text, i, "ChangeType")? {
                        "InsertedText" => end = n.end,
                        "DeletedText" => {
                            if super::descendants(&s.ix, i)
                                .any(|j| s.ix.local(&s.text, j) == "Change")
                            {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                }
            }
            "Content" if tracking => result.last_mut()?.push_str(&text(s, i)),
            "Br" if tracking => result.last_mut()?.push('\r'),
            _ => {}
        }
    }
    (result.len() == old.len() + 1).then_some(result)
}

pub(crate) fn preserves(base: &str, incoming: &str) -> bool {
    if !base.contains("<Change") && !incoming.contains("<Change") && !base.contains("TrackChanges")
    {
        return true;
    }
    let (Ok(before), Ok(after)) = (Story::parse(base), Story::parse(incoming)) else {
        return false;
    };
    let tracking = before.ix.attr(base, before.root, "TrackChanges") == Some("true");
    let old: Vec<_> = records(&before)
        .into_iter()
        .map(|i| before.xml(i))
        .collect();
    spans(&before, &old, tracking)
        .is_some_and(|expected| spans(&after, &old, tracking) == Some(expected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracked_input_preserves_old_records_and_reconstructs_the_issued_text() {
        let record =
            r#"<Change ChangeType="InsertedText" UserName="Host"><Content>old</Content></Change>"#;
        let added = r#"<Change ChangeType="InsertedText" UserName="Editor"><Content>new</Content></Change>"#;
        let base = format!(
            r#"<Story Self="s" TrackChanges="true"><ParagraphStyleRange><CharacterStyleRange><Content>ab</Content>{record}</CharacterStyleRange></ParagraphStyleRange></Story>"#
        );
        assert!(preserves(
            &base,
            &base.replace(record, &format!("{added}{record}"))
        ));
        assert!(!preserves(&base, &base.replace("old", "new")));
        assert!(!preserves(&base, &base.replace("ab", "abcd")));
        assert!(preserves(&base, &base.replace("<Content>ab</Content>", r#"<Content>a</Content><Change ChangeType="DeletedText"><ParagraphStyleRange><CharacterStyleRange><Content>b</Content></CharacterStyleRange></ParagraphStyleRange></Change>"#)));
        let off = base.replace("true", "false");
        assert!(preserves(&off, &off.replace("ab", "abcd")));
        assert!(!preserves(&off, &off.replace(record, added)));
        assert!(!preserves(&off, &off.replace(record, "")));
    }
}
