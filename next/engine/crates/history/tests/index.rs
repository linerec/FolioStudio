mod common;
use common::*;
use folio_history::*;
#[test]
fn index_rebuilds_after_damage_deletion_and_arriving_versions() {
    let f = Fixture::new();
    let mut s = snapshot(b"one");
    s.meta.changes.push(Change {
        id: "frame".into(),
        kind: "TextFrame".into(),
        pages: vec!["left".into(), "right".into()],
        category: Category::Geometry,
        authors: vec!["a".into()],
    });
    let id = f.store.save(&s, None).unwrap();
    let index = f.store.index("document").unwrap();
    assert_eq!(index.pages["left"], vec![IndexEntry::Version(id.clone())]);
    assert_eq!(index.objects["frame"], index.pages["right"]);
    let file = f.project.join(".folio/cache/history-index/document.idx");
    std::fs::write(&file, b"damaged").unwrap();
    assert!(
        f.store
            .verify()
            .unwrap()
            .issues
            .iter()
            .any(|e| e.finding == Finding::Index)
    );
    assert_eq!(f.store.index("document").unwrap(), index);
    std::fs::remove_file(file).unwrap();
    assert_eq!(f.store.index("document").unwrap(), index);
    s.parents = vec![id];
    let second = f.store.save(&s, None).unwrap();
    let recent = f.store.index("document").unwrap();
    assert_eq!(recent.versions.len(), 2);
    assert_eq!(recent.versions[0].id, second);
    assert_eq!(f.store.rebuild_index("document").unwrap(), recent);
}
#[test]
fn history_copied_to_nested_unicode_path_restores_every_byte() {
    use std::{fs, path::Path};
    fn copy(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target)
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let f = Fixture::new();
    let mut versions = vec![];
    let mut parents = vec![];
    for step in 0..24u8 {
        let bytes = vec![0, 255, step];
        let mut snap = snapshot(&bytes);
        snap.parents = parents;
        let h = f.store.save(&snap, None).unwrap();
        parents = vec![h.clone()];
        versions.push((h, bytes));
    }
    let nested = f.dir.join("다른 위치").join("日本語").join("edition B");
    copy(&f.project, &nested);
    fs::rename(&f.project, f.dir.join("disconnected")).unwrap();
    let restored = Store::open(&nested, &f.dir.join("other device")).unwrap();
    for (h, b) in versions {
        assert_eq!(restored.restore(&h).unwrap()["folio/content.bin"], b);
    }
    assert!(restored.verify().unwrap().issues.is_empty());
}
