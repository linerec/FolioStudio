use super::*;

#[test]
fn incomplete_snapshot_is_invisible_and_only_two_committed_versions_survive() {
    let root =
        std::env::temp_dir().join(format!("folio-recovery-{}", folio_project::util::uuid_v4()));
    let dir = directory(&root, "project", "document").unwrap();
    fs::create_dir_all(&dir).unwrap();
    for n in 1..=3 {
        let stage = dir.join(".pending-test");
        fs::create_dir(&stage).unwrap();
        atomic::write_bytes(&stage.join("document.folio"), b"document").unwrap();
        assert!(!generations(&dir).unwrap().contains(&n));
        atomic::write_bytes(&stage.join("meta.json"), b"{}").unwrap();
        fs::rename(stage, dir.join(n.to_string())).unwrap();
        prune(&dir, 2).unwrap();
    }
    assert_eq!(generations(&dir).unwrap(), [3, 2]);
    assert!(directory(&root, "..", "document").is_err());
    prune(&dir, 0).unwrap();
    assert!(generations(&dir).unwrap().is_empty());
    fs::remove_dir_all(root).unwrap();
}
