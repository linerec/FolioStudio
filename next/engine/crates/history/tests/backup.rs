mod common;
use common::*;
use folio_history::*;

#[test]
fn milestone_copy_repairs_payload_and_evicts_only_local_files() {
    let f = Fixture::new();
    let mut s = snapshot(b"edition one");
    f.store.save(&s, None).unwrap();
    let dir = f.dir.join("installation/history-backups");
    assert!(!dir.exists());
    s.meta.kind = VersionKind::Named;
    let id = f.store.save(&s, None).unwrap();
    let first = dir.join(format!("{id}.fhb"));
    let size = first.metadata().unwrap().len();
    let hash = Hash::of(b"edition one");
    std::fs::remove_file(obj(&f, &hash)).unwrap();
    assert!(f.store.restore(&id).is_err());
    f.store.repair_from_backups().unwrap();
    assert_eq!(f.store.restore(&id).unwrap()["folio/content.bin"], b"edition one");
    s.meta.name = "2".into();
    let second = f.store.clone().with_backup_limit(size + 8).save(&s, None).unwrap();
    assert!(!first.exists());
    assert!(dir.join(format!("{second}.fhb")).exists());
    assert!(f.store.version(&id).is_ok());
    s.meta.name = "3".into();
    let third = f.store.clone().with_backup_limit(1).save(&s, None).unwrap();
    assert!(!dir.join(format!("{third}.fhb")).exists());
    assert!(dir.join(format!("{second}.fhb")).exists());
}
