#![cfg(feature = "cli")]
use folio_preflight::{ItemPages, PageUse};

#[test]
fn second_page_item_and_its_pdf_comment_keep_their_respective_pages() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml");
    let doc = folio_idml::read_package(&file, None).unwrap();
    let pages = ItemPages::new(&doc, &Default::default());
    assert_eq!(pages.document_page("u163", PageUse::ParentPage), Some(2));
    assert_eq!(pages.document_page("u163", PageUse::PdfComment), Some(1));
    assert_eq!(pages.document_page("u106", PageUse::PdfComment), Some(0));
    assert_eq!(pages.document_page("missing", PageUse::PdfComment), None);
}

#[test]
fn assigned_pasteboard_areas_stop_at_the_spine_and_reach_the_outer_pasteboard() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml");
    let doc = folio_idml::read_package(&file, None).unwrap();
    let pages = ItemPages::new(&doc, &Default::default());
    let board = &doc.pasteboard;
    // Pages 1 and 2 face each other: each area keeps its own side of the spine.
    let left = pages.assigned_area(1, board).unwrap();
    let right = pages.assigned_area(2, board).unwrap();
    assert!((left.right - right.left).abs() < 1e-6, "{left:?} {right:?}");
    assert!(left.left < right.left - 100.0 && right.right > left.right + 100.0);
    assert_eq!((left.top, left.bottom), (right.top, right.bottom));
    // Both areas reach the pasteboard above and below the pages.
    assert!((right.bottom - right.top) > 2.0 * board.vertical + 100.0, "{right:?}");
    // An item on page 2 lies in page 2's area only.
    assert_eq!(pages.area_pages("u163", board), Some(vec![2]));
    assert_eq!(pages.area_pages("missing", board), None);
}
