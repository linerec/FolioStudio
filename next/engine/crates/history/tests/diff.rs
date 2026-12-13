mod common;
use common::*;
use folio_history::*;
use std::collections::{BTreeMap, BTreeSet};
fn content(spread: &str, story: &str, style: &str) -> Snapshot {
    let mut s = snapshot(b"");
    s.parts = BTreeMap::from([
        (
            "Spreads/s.xml".into(),
            Part::Bytes(
                format!("<Spread Self='s'>{spread}</Spread>")
                    .as_bytes()
                    .into(),
            ),
        ),
        (
            "Stories/t.xml".into(),
            Part::Bytes(
                format!("<Story Self='t'><Content>{story}</Content></Story>")
                    .as_bytes()
                    .into(),
            ),
        ),
        (
            "Resources/Styles.xml".into(),
            Part::Bytes(
                format!("<Styles><ParagraphStyle Self='sty' PointSize='{style}'/></Styles>")
                    .as_bytes()
                    .into(),
            ),
        ),
    ]);
    s
}
#[test]
fn h5_seven_categories_page_and_contributor() {
    let f = Fixture::new();
    let mut s = content(
        "<Rectangle Self='r' ParentPage='p' ItemTransform='0'><Image Self='img'><Link LinkResourceURI='a'/></Image></Rectangle><Oval Self='gone'/><TextFrame Self='x' Label='A'/>",
        "one two three four",
        "11",
    );
    let a = f.store.save(&s, None).unwrap();
    s = content(
        "<Rectangle Self='r' ParentPage='p' ItemTransform='1'><Image Self='img'><Link LinkResourceURI='b'/></Image></Rectangle><Oval Self='new'/><TextFrame Self='x' Label='B'/>",
        "ONE two three FOUR",
        "12",
    );
    s.parents = vec![a.clone()];
    let b = f.store.save(&s, None).unwrap();
    let ctx = Attribution {
        host: "H".into(),
        contributors: BTreeMap::from([("t".into(), vec!["P".into()])]),
        ..Default::default()
    };
    let d = f.store.compare(&a, &b, &ctx).unwrap();
    let cats: BTreeSet<_> = d.iter().map(|d| d.change.category.clone()).collect();
    assert_eq!(cats.len(), 7);
    for (id, category) in [
        ("r", Category::Geometry),
        ("r", Category::Image),
        ("x", Category::Other),
        ("t", Category::Text),
        ("sty", Category::Style),
        ("gone", Category::Removed),
        ("new", Category::Added),
    ] {
        assert!(
            d.iter()
                .any(|r| r.change.id == id && r.change.category == category),
            "{id}"
        );
    }
    let t = d.iter().find(|d| d.change.id == "t").unwrap();
    assert_eq!(t.words.len(), 2);
    assert_eq!(t.words[1].old_start, 3);
    assert_eq!(t.change.authors, ["P"]);
    assert!(
        d.iter()
            .filter(|d| d.change.id == "r")
            .all(|d| d.change.pages == ["p"] && d.change.authors == ["H"])
    );
}
