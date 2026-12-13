//! Run through measure.py. Only aggregate counts leave the measurement directory.
use folio_edit::{Command, EditError, Editor, xml::Index};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Read, path::Path};

fn parts(path: &Path) -> BTreeMap<String, String> {
    let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut parts = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.ends_with(".xml") {
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            parts.insert(name, xml);
        }
    }
    parts
}

fn reason(error: EditError) -> String {
    let msg = error.message.as_str();
    if let Some(tag) = msg
        .strip_prefix("이 글에는 편집할 수 없는 요소(")
        .and_then(|s| s.split(')').next())
    {
        if tag.chars().all(|ch| ch.is_ascii_alphanumeric()) {
            return format!("wrapper {tag}");
        }
    }
    if msg.starts_with("상호 참조의 글") {
        return "computed cross-reference".into();
    }
    if msg.starts_with("변경 추적을 켠 글") {
        return "tracking requires author".into();
    }
    for prefix in ["text wrapper ", "paragraph wrapper ", "story wrapper "] {
        if let Some(rest) = msg.strip_prefix(prefix) {
            let tag = rest.split(';').next().unwrap_or_default();
            if tag.chars().all(|c| c.is_ascii_alphanumeric()) {
                return format!("{prefix}{tag}");
            }
        }
    }
    for known in [
        "story contains tracked changes",
        "metadata between paragraph ranges",
        "markup inside Content",
        "editing hyperlink source text",
        "story has no paragraph range",
        "story has no character range",
        "unindexed text metadata",
        "unknown text entity",
        "properties between text nodes",
        "edit outside story",
        "unsupported story-level change",
    ] {
        if msg.starts_with(known) {
            return known.into();
        }
    }
    error.code.into()
}

#[test]
#[ignore = "document survey driven by artifacts/textwrap-c1-20261023/measure.py"]
fn survey() {
    let input = std::env::var("FOLIO_TEXTWRAP_INPUT").unwrap();
    let output = std::env::var("FOLIO_TEXTWRAP_OUTPUT").unwrap();
    let docs: Vec<(String, String)> = serde_json::from_slice(&fs::read(input).unwrap()).unwrap();
    let mut report = BTreeMap::new();
    for (group, file) in docs {
        let counts: &mut BTreeMap<String, usize> = report.entry(group).or_default();
        *counts.entry("documents".into()).or_default() += 1;
        let root = std::env::var("FOLIO_TEXTWRAP_ROOT").unwrap();
        let data = parts(&Path::new(&root).join(file));
        let mut stories = Vec::new();
        for (part, xml) in &data {
            if !part.starts_with("Stories/") {
                continue;
            }
            let ix = Index::scan(xml).unwrap();
            for i in 0..ix.nodes.len() {
                if ix.local(xml, i) == "Story"
                    && let Some(id) = ix.value(xml, i, "Self")
                {
                    let length = folio_idml::editorial::contents(xml, &id)
                        .unwrap()
                        .chars()
                        .count();
                    stories.push((id, length));
                }
            }
        }
        let mut editor = Editor::new(data);
        for (story, len) in stories {
            *counts.entry("stories".into()).or_default() += 1;
            let mid = len / 2;
            let mut probes = Vec::new();
            for at in [0, mid, len] {
                probes.push((
                    "insert",
                    Command::InsertText {
                        story: story.clone(),
                        at,
                        text: "Z".into(),
                    },
                ));
            }
            if len > 0 {
                probes.push((
                    "delete",
                    Command::DeleteText {
                        story: story.clone(),
                        start: mid,
                        end: mid + 1,
                    },
                ));
                let props = BTreeMap::from([("pointSize".into(), Value::from(17.25))]);
                probes.push((
                    "format",
                    Command::TextFormat {
                        story,
                        start: mid,
                        end: mid + 1,
                        props,
                    },
                ));
            } else {
                *counts.entry("empty".into()).or_default() += 1;
            }
            for (op, command) in probes {
                let result = match editor.apply("survey", &[command]) {
                    Ok(_) => {
                        editor.undo();
                        "ok".into()
                    }
                    Err(e) => reason(e),
                };
                *counts.entry(format!("{op}/{result}")).or_default() += 1;
            }
        }
        fs::write(&output, serde_json::to_vec_pretty(&json!(report)).unwrap()).unwrap();
    }
}
