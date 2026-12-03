use super::{text, text_file_bytes};
use serde_json::json;

#[test]
fn instructions_match_the_print_house_copy_byte_for_byte() {
    let report = json!({
        "document": {
            "name": "issue.idml", "source": "input/issue.idml", "bytes": 1048576, "sha256": "abc",
            "pages": 2, "facingPages": true, "pageSizes": [{"widthMm": 210, "heightMm": 297, "count": 2, "pages": ["i", "1"]}],
            "bleedMm": {"top": 3, "bottom": 3, "inside": 3, "outside": 3}, "profiles": {"documentRgb": "RGB"}
        },
        "createdText": "2026-01-02", "folio": {"app": "1", "engine": "2"},
        "instructions": {"contact": "편집부", "notes": "첫 줄\r\n둘째 줄"},
        "inks": {"process": [{"name": "Black", "pages": 2}], "spots": [{"name": "별색", "pages": ["i"], "aliases": ["표지"]}]},
        "fonts": {
            "summary": {"used": 2, "copied": 1, "missing": 1},
            "rows": [{"family": "A", "style": "Bold", "status": "missing", "substitute": "B"},
                     {"family": "B", "style": "Regular", "status": "copied", "file": "Document fonts/b.ttf"}]
        },
        "links": {
            "summary": {"placed": 3, "copied": 1, "bytes": 1025, "missing": 2},
            "missing": [{"name": "표지.tif", "placements": 2, "pages": ["i", "1"], "recorded": "images/표지.tif"}],
            "files": [{"path": "Links/map.tif", "copied": true, "pages": [], "bytes": 1025}]
        },
        "preflight": {"errors": 1, "rules": [{"severity": "error", "title": "넘친 글", "rule": "overset", "errors": 1}], "pagesWithErrors": ["1"]},
        "pdf": {
            "file": "issue.pdf", "standard": "PDF/X-4", "pages": 2, "bytes": 1024, "outputIntent": "CMYK", "fontsEmbedded": 1, "ms": 1500,
            "warnings": [{"kind": "document", "message": "읽기"}, {"kind": "print", "message": "인쇄"}],
            "settings": {"marks": {"pageInfo": true, "crop": true}}
        },
        "package": {"verify": "every", "fileCount": 4, "bytes": 1050626,
            "files": [{"path": "issue.idml", "bytes": 1048576}, {"path": "issue.pdf", "bytes": 1024},
                      {"path": "Document fonts/b.ttf", "bytes": 1}, {"path": "Links/map.tif", "bytes": 1025}]}
    });
    let expected = include_str!("instructions.txt").replace("\r\n", "\n");
    let actual = text(&report);
    assert_eq!(actual, expected);
    let file = format!("\u{feff}{}", expected.replace('\n', "\r\n"));
    assert_eq!(text_file_bytes(&actual), file.as_bytes());
}

#[test]
fn optional_sections_follow_the_package_results() {
    let mut report = json!({});
    let empty = text(&report);
    assert!(empty.contains("메모: -\n\n[먼저 확인할 것]\n- 없음:"));
    assert!(empty.contains("[PDF]\n넣지 않음\n\n[패키지 내용]"));
    assert!(!empty.contains("[링크 파일 전체 목록]"));

    report["pdf"] = json!({"error": "프로파일 없음"});
    let failed = text(&report);
    assert!(failed.contains("[먼저 확인할 것]\n- PDF를 만들지 못했습니다: 프로파일 없음\n\n[문서]"));
    assert!(failed.contains("[PDF]\n만들지 못함: 프로파일 없음\n\n[패키지 내용]"));
}
