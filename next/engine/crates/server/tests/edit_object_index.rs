use folio_edit::{Editor, ExternalChange, object_index::{ObjectIndex, ObjectKind}};
use folio_preflight::ItemPages;
use folio_project::hash::sha256_bytes;
use std::{path::Path, sync::atomic::{AtomicUsize, Ordering}};

#[test]
fn ranges_pages_linked_stories_and_incremental_hashes() {
    static HASHES: AtomicUsize = AtomicUsize::new(0);
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../oracle/fixtures/basic.idml");
    let doc = folio_idml::read_package(&file, None).unwrap();
    let pages = ItemPages::new(&doc, &Default::default());
    let mut ed = Editor::new(folio_idml::read_editor_parts(&file).unwrap());
    let mut index = ObjectIndex::new(&ed, |bytes| {
        HASHES.fetch_add(1, Ordering::Relaxed);
        sha256_bytes(bytes)
    }).unwrap();
    let group = index.entries().find(|r| r.id == "u105").unwrap();
    let group_xml = &ed.part(&group.part).unwrap()[group.bytes.clone()];
    assert!(group_xml.contains("Self=\"u106\""));
    assert!(index.entries().all(|r| r.id != "u106"));
    for row in index.entries() {
        assert_eq!(row.sha256, sha256_bytes(ed.part(&row.part).unwrap()[row.bytes.clone()].as_bytes()));
    }
    let selected = index.for_pages(&[1, 2], &pages);
    assert!(selected.iter().any(|r| r.id == "u163"));
    assert_eq!(selected.iter().filter(|r| r.id == "u12e").count(), 1);
    let part = selected.iter().find(|r| r.kind == ObjectKind::Story).unwrap().part.clone();
    let before = ed.part(&part).unwrap().to_owned();
    let mut after = before.clone();
    after.push('\n');
    let change = |before, after| ExternalChange::Part { part: part.clone(), before, after };
    for c in [change(Some(before), Some(after.clone())), change(Some(after), None)] {
        let out = ed.apply_external("remote story", vec![c]).unwrap();
        HASHES.store(0, Ordering::Relaxed);
        index.refresh(&ed, &out).unwrap();
        assert_eq!(HASHES.load(Ordering::Relaxed), usize::from(ed.part(&part).is_some()));
        let fresh = ObjectIndex::new(&ed, sha256_bytes).unwrap();
        assert!(index.entries().eq(fresh.entries()));
    }
}
