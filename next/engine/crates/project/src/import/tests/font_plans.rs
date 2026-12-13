use super::*;
use folio_model::FontInfo;
use folio_text::FontSource;

#[path = "../../../../../test_support.rs"]
mod test_support;

fn cambria_collection() -> Option<PathBuf> {
    let path = FontStore::system_dirs().into_iter()
        .filter(|(_, source)| *source == FontSource::System)
        .map(|(dir, _)| dir.join("cambria.ttc"))
        .find(|path| path.is_file());
    if path.is_none() {
        test_support::skip("Cambria system font collection is not installed");
    }
    path
}

fn prepared<'a>(source: &'a Path, doc: &'a Document, fonts: &'a FontStore, links: &'a LinkReport) -> Prepared<'a> {
    Prepared {
        source, kind: "idml", source_sha256: "test", source_bytes: 0, idml: source,
        reader_dir: None, reader_result: None, doc, fonts, links,
        allow_named_locations: true,
        resolve_uri: &|_| panic!("no file URIs"),
    }
}

fn font_plan(project: &crate::manifest::Project, source: &Path, dir: &Path, doc: &Document) -> Plan {
    let fonts = FontStore::from_dirs(&[(dir.to_owned(), FontSource::Extra)]);
    plan(project, &RelPath::parse("test.folio").unwrap(), &prepared(source, doc, &fonts, &LinkReport::default()))
}

#[test]
fn copied_collection_reserves_one_destination_for_both_faces() {
    let Some(font) = cambria_collection() else { return };
    let (dir, project, source) = project_with_source("<Document/>");
    let input = dir.join("input");
    std::fs::create_dir(&input).unwrap();
    let bytes = std::fs::copy(font, input.join("book.ttc")).unwrap();
    let destination = project.root.join("fonts");
    std::fs::create_dir_all(&destination).unwrap();
    std::fs::write(destination.join("book.ttc"), b"existing file").unwrap();
    let doc = Document {
        fonts_used: [("Cambria Math", "Regular"), ("Unknown", "Regular"),
            ("Cambria", "Regular"), ("Cambria", "Unknown Style")]
            .map(|(family, style)| (family.into(), style.into())).into(),
        ..Default::default()
    };
    let plan = font_plan(&project, &source, &input, &doc);
    assert_eq!(plan.font_counts, json!({"used":4,"copy":2,"record":0,"missing":1,"substituted":1}));
    assert_eq!((plan.copy.count, plan.copy.bytes), (1, bytes));
    let rows: Vec<_> = plan.fonts.iter().map(|r| (r.family.as_str(), r.action, r.file.as_deref())).collect();
    assert_eq!(rows, [
        ("Cambria Math", "copy", Some("fonts/book (2).ttc")), ("Unknown", "missing", None),
        ("Cambria", "copy", Some("fonts/book (2).ttc")), ("Cambria", "substituted", None),
    ]);
    assert_eq!(plan.renamed.len(), 1);
    assert_eq!(plan.items.iter().map(|i| i.status).collect::<Vec<_>>(),
        [Some("missing"), Some("substituted"), Some("copied")]);
    let item = &plan.items[2];
    assert_eq!(item.dest.as_ref().unwrap().as_str(), "fonts/book (2).ttc");
    assert_eq!(item.original_name.as_deref(), Some("book.ttc"));
    assert_eq!(item.font.as_ref().unwrap().family, "Cambria Math");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restricted_collection_records_each_row_and_hashes_the_shared_source() {
    let Some(font) = cambria_collection() else { return };
    let (dir, project, source) = project_with_source("<Document/>");
    let path = dir.join("book.ttc");
    let bytes = std::fs::copy(font, &path).unwrap();
    // The last name resolves to the first face again, this time with a Korean script.
    let doc = Document {
        fonts_used: ["Cambria", "Cambria Math", "Alias"].map(|f| (f.into(), "Regular".into())).into(),
        font_table: vec![FontInfo {
            family: "Alias".into(), style: "Regular".into(), postscript_name: "Cambria".into(),
            writing_script: Some(3), ..Default::default()
        }],
        ..Default::default()
    };
    let plan = font_plan(&project, &source, &dir, &doc);
    assert_eq!(plan.font_counts, json!({"used":3,"copy":0,"record":3,"missing":0,"substituted":0}));
    assert_eq!((plan.copy.count, plan.copy.bytes), (0, 0));
    assert_eq!(plan.fonts.len(), 3);
    assert_eq!(plan.items.len(), 3);
    for ((row, item), (family, style)) in plan.fonts.iter().zip(&plan.items).zip(&doc.fonts_used) {
        let facts = item.font.as_ref().unwrap();
        assert_eq!((&row.family, &row.style), (family, style));
        assert_eq!(row.action, "record");
        assert_eq!(row.file.as_deref(), Some("book.ttc"));
        assert_eq!(row.code, Some("nonAdobeCjk"));
        assert!(row.reason.is_some());
        assert_eq!((&facts.family, &facts.style, &facts.reason), (family, style, &row.reason));
        assert_eq!(Some(facts.status.as_str()), row.code);
        assert_eq!(row.version.as_deref(), Some(facts.version.as_str()));
        assert_eq!(item.hash_only.as_ref(), Some(&path));
        assert_eq!(item.bytes, bytes);
        assert_eq!(item.status, Some("notCopied"));
        assert!(item.dest.is_none());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn kept_collection_report_matches_the_saved_reference() {
    let Some(font) = cambria_collection() else { return };
    let (dir, project, source) = project_with_source("<Document/>");
    let input = project.root.join("fonts");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::copy(font, input.join("book.ttc")).unwrap();
    let fonts = FontStore::from_dirs(&[(input, FontSource::Extra)]);
    let doc = Document {
        fonts_used: ["Cambria", "Cambria Math"].map(|family| (family.into(), "Regular".into())).into(),
        ..Default::default()
    };
    let links = LinkReport::default();
    let prepared = prepared(&source, &doc, &fonts, &links);
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    let out = run(&project, &prepared, &plan, json!({}), &false.into(), &|_| {}).unwrap();
    let (manifest, _) = crate::format::read_manifest(&out.path).unwrap();
    assert_eq!(out.files_written, 0);
    assert_eq!(manifest.references.len(), 1);
    let path = manifest.references[0].path.as_ref().unwrap();
    assert_eq!(path.as_str(), "fonts/book.ttc");
    assert!(path.on_disk(&project.root).is_file());
    let rows = out.report["fonts"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["file"], path.as_str());
    }
    assert_eq!(out.report["renamed"], json!([]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn deduplicated_collection_reports_the_existing_file_for_both_faces() {
    let Some(font) = cambria_collection() else { return };
    let (dir, project, source) = project_with_source("<Document/>");
    let input = dir.join("input");
    std::fs::create_dir(&input).unwrap();
    std::fs::copy(&font, input.join("incoming.ttc")).unwrap();
    let existing = RelPath::parse("fonts/existing.ttc").unwrap();
    std::fs::create_dir_all(project.root.join("fonts")).unwrap();
    std::fs::copy(font, existing.on_disk(&project.root)).unwrap();
    let fonts = FontStore::from_dirs(&[(input, FontSource::Extra)]);
    let doc = Document {
        fonts_used: ["Cambria", "Cambria Math"].map(|family| (family.into(), "Regular".into())).into(),
        ..Default::default()
    };
    let links = LinkReport::default();
    let prepared = prepared(&source, &doc, &fonts, &links);
    let plan = plan(&project, &RelPath::parse("test.folio").unwrap(), &prepared);
    assert_eq!(plan.copy.count, 1);
    assert_eq!(plan.fonts.iter().map(|row| row.file.as_deref()).collect::<Vec<_>>(),
               [Some("fonts/incoming.ttc"); 2]);

    let out = run(&project, &prepared, &plan, json!({}), &false.into(), &|_| {}).unwrap();
    assert_eq!((out.deduplicated, out.files_written), (1, 0));
    assert!(!project.root.join("fonts/incoming.ttc").exists());
    let (manifest, _) = crate::format::read_manifest(&out.path).unwrap();
    assert_eq!(manifest.references.len(), 1);
    assert_eq!(manifest.references[0].path.as_ref(), Some(&existing));
    let bytes = crate::format::read_part(&out.path, crate::format::REPORT_PART).unwrap().unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(out.report, saved);
    let rows = saved["fonts"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["file"], existing.as_str());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
