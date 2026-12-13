//! IDML another program wrote may have no line breaks between its elements. An edit there gives the same elements as in a document
//! with them (regression: a guide was written in front of the spread's root element, and the spread's pages were gone after it).
//! All scenarios: `FOLIO_ORACLE_ONE_LINE=1 cargo test -p folio-edit --test oracle`.

use folio_edit::{Command, Editor};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
#[path = "support/idml_fixture.rs"]
mod idml_fixture;
use idml_fixture::{one_line, read_zip};

fn flat(parts: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    parts.iter().map(|(n, t)| (n.clone(), if n.ends_with(".xml") { one_line(t) } else { t.clone() })).collect()
}

fn same_on_one_line(steps: &[Value]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml");
    let parts = read_zip(&path);
    let start = flat(&parts);
    let (mut lines, mut one) = (Editor::new(parts), Editor::new(start.clone()));
    for step in steps {
        let command: Command = serde_json::from_value(step.clone()).unwrap();
        lines.apply("step", std::slice::from_ref(&command)).unwrap();
        one.apply("step", &[command]).unwrap();
        let (expected, got) = (flat(lines.parts()), flat(one.parts()));
        for (name, text) in &expected {
            assert_eq!(got.get(name), Some(text), "{name} after {step}");
        }
        assert_eq!(expected.len(), got.len());
    }
    for _ in steps {
        one.undo().unwrap();
    }
    assert_eq!(one.parts(), &start, "undo");
}

fn first_page() -> String {
    let parts = read_zip(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml"));
    let spread = parts.iter().find(|(n, _)| n.starts_with("Spreads/")).unwrap().1;
    spread.split("<Page Self=\"").nth(1).unwrap().split('"').next().unwrap().to_owned()
}

#[test]
fn guides_go_into_their_page() {
    let page = first_page();
    same_on_one_line(&[
        json!({"op": "newGuide", "page": page, "orientation": "horizontal", "at": 100}),
        json!({"op": "newGuide", "page": page, "orientation": "vertical", "at": 50}),
        json!({"op": "newGuide", "page": page, "orientation": "horizontal", "at": 200, "spread": true}),
    ]);
}
