use super::*;
use folio_text::FontSource;
use serde_json::json;

#[path = "../../../../test_support.rs"]
mod test_support;

#[test]
fn collection_summary_counts_faces_even_when_the_file_copy_fails() {
    let collection = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == FontSource::System)
        .map(|(dir, _)| dir.join("cambria.ttc"))
        .find(|path| path.is_file());
    let Some(collection) = collection else {
        test_support::skip("Cambria system font collection is not installed");
        return;
    };
    let mut f = fixture("font-report");
    let source = f.base.join("book.ttc");
    let bytes = std::fs::copy(collection, &source).unwrap();
    f.fonts = FontStore::from_dirs(&[(f.base.clone(), FontSource::Extra)]);
    f.doc.fonts_used = [("Cambria", "Regular"), ("Cambria Math", "Regular"),
        ("Unknown", "Regular"), ("Cambria", "Unknown Style")]
        .map(|(family, style)| (family.into(), style.into())).into();
    let inp = f.inputs();
    let options = opts();
    let plan = plan(&inp, &options, true).unwrap();
    assert_eq!(plan.counts()["fonts"], json!({
        "used": 4, "files": 1, "bytes": bytes, "copied": 2, "notCopied": 0,
        "notSelected": 0, "missing": 1, "substituted": 1, "placedNotEmbedded": 0
    }));

    std::fs::remove_file(&source).unwrap();
    let out = run(&plan, &inp, &options, &f.out.join("pkg"), None, &quiet, &AtomicBool::new(false)).unwrap();
    let fonts = &out.report["fonts"];
    assert_eq!(fonts["summary"], json!({
        "used": 4, "files": 1, "copied": 2, "notCopied": 0, "notSelected": 0,
        "missing": 1, "substituted": 1, "cjkFontsCopied": false
    }));
    assert_eq!(out.failures.len(), 1);
    assert_eq!(out.failures[0].dest, "Document fonts/book.ttc");
    assert_eq!(fonts["files"][0]["faces"], json!(["Cambria Regular", "Cambria Math Regular"]));
    assert_eq!(fonts["files"][0]["copied"], false);
}
