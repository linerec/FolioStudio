mod common;
use common::*;
use folio_history::*;
use std::collections::BTreeSet;
use std::fs;

#[test]
fn preview_protects_signed_versions_pins_and_active_references() {
    let f = Fixture::new();
    let mut snap = snapshot(b"submitted");
    snap.meta.kind = VersionKind::Submit;
    let key = SigningKey::from_bytes(&[7; 32]);
    let v = f
        .store
        .save(&snap, Some(&Credential::Key(key.into())))
        .unwrap();
    let signed = f.store.archive_asset(b"submitted").unwrap();
    let pinned = f.store.archive_collaboration_blob(b"chat").unwrap();
    f.store.mark_archived_asset(&pinned).unwrap();
    let active = f.store.archive_asset(b"current").unwrap();
    let keep = BTreeSet::from([active.clone()]);
    let old = f.store.archive_asset(b"superseded").unwrap();
    let first = f
        .store
        .sweep_assets(keep.clone(), AssetSweep::Preview, 1)
        .unwrap();
    assert_eq!(first.count, 1);
    let other = f.store.archive_asset(b"other").unwrap();
    assert!(
        f.store
            .sweep_assets(keep.clone(), AssetSweep::Confirm(&first.token), 2)
            .is_err()
    );
    assert!(obj(&f, &old).is_file());
    let next = f
        .store
        .sweep_assets(keep.clone(), AssetSweep::Preview, 3)
        .unwrap();
    let result = f
        .store
        .sweep_assets(keep.clone(), AssetSweep::Confirm(&next.token), 4)
        .unwrap();
    assert_eq!(next.count, 2);
    assert_eq!(next.bytes, result.reclaimed_bytes);
    assert_eq!(result.total_reclaimed_bytes, next.bytes);
    for h in [signed, pinned, active] {
        assert!(obj(&f, &h).is_file());
    }
    for h in [old, other] {
        assert!(!obj(&f, &h).exists());
    }
    assert_eq!(
        f.store.restore(&v).unwrap()["folio/content.bin"],
        b"submitted"
    );
    assert_eq!(
        f.store
            .sweep_assets(keep, AssetSweep::Preview, 5)
            .unwrap()
            .count,
        0
    );
}

#[test]
fn closing_only_expires_its_own_candidates_after_thirty_days() {
    let f = Fixture::new();
    let old = f.store.archive_asset(b"old").unwrap();
    let active = f.store.archive_asset(b"active").unwrap();
    let keep = BTreeSet::from([active.clone()]);
    f.store.schedule_closed_assets("closed", 100).unwrap();
    let later = f.store.archive_asset(b"new space").unwrap();
    f.store.schedule_closed_assets("closed", 200).unwrap();
    let due = 100 + 30 * 86400;
    assert!(!f.store.asset_cleanup_due(due - 1).unwrap());
    assert_eq!(
        f.store
            .sweep_assets(keep.clone(), AssetSweep::Expired, due - 1)
            .unwrap()
            .count,
        0
    );
    assert_eq!(
        f.store
            .sweep_assets(keep.clone(), AssetSweep::Expired, due)
            .unwrap()
            .count,
        1
    );
    assert!(!obj(&f, &old).exists());
    assert!(obj(&f, &active).is_file() && obj(&f, &later).is_file());
    assert_eq!(
        f.store
            .sweep_assets(keep, AssetSweep::Expired, due + 1)
            .unwrap()
            .count,
        0
    );
}

#[test]
fn interrupted_delete_counts_unlinked_file_once() {
    let f = Fixture::new();
    let bytes = b"raw backup";
    let h = Hash::of(bytes);
    let ledger = f.project.join(".folio/history/asset-removals.json");
    let pending = serde_json::json!({"pending":[{"hash":h,"copy":"Recovery","bytes":bytes.len(),"time":4}],"removed":[]});
    fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    fs::write(&ledger, serde_json::to_vec(&pending).unwrap()).unwrap();
    for _ in 0..2 {
        let p = f
            .store
            .sweep_assets(Default::default(), AssetSweep::Preview, 10)
            .unwrap();
        let r = f
            .store
            .sweep_assets(Default::default(), AssetSweep::Confirm(&p.token), 10)
            .unwrap();
        assert_eq!(
            (r.count, r.total_reclaimed_bytes, r.reclaimed_bytes),
            (0, bytes.len() as u64, 0)
        );
    }
}
