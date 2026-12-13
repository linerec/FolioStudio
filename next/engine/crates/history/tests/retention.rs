mod common;
use common::*;
use folio_history::*;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
#[test]
fn h1_seeded_edit_restore_name_sweep_and_recover() {
    let f = Fixture::new();
    let store = &f.store;
    let day = 86400;
    let epoch = now();
    let mut seed = 0x9157a82d_u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut expected = Vec::new();
    let mut parent = None;
    let mut named = vec![];
    let asset = store.archive_blob(b"old asset").unwrap();
    for i in 0..44 {
        let mut bytes = rand().to_be_bytes().to_vec();
        if !expected.is_empty() && rand() % 5 == 0 {
            let j = rand() as usize % expected.len();
            let (_, previous): &(Hash, Vec<u8>) = &expected[j];
            bytes = previous.clone();
        }
        let mut s = snapshot(&bytes);
        s.parents = parent.into_iter().collect();
        s.meta.utc_seconds = epoch - 210 * day + i / 4 * day + i;
        if i % 11 == 0 {
            s.meta.kind = VersionKind::Named;
            s.meta.name = format!("v{i}");
            s.assets.insert("assets/logo".into(), asset.clone());
        } else if i % 5 == 0 {
            s.meta.kind = VersionKind::Restore;
        } else {
            s.meta.kind = VersionKind::Auto;
        }
        let h = store.save(&s, None).unwrap();
        if s.meta.kind.milestone() {
            named.push(h.clone());
        }
        expected.push((h.clone(), bytes));
        parent = Some(h);
        if i % 7 == 3 {
            assert!(
                store
                    .preview_cleanup(&Retention::default(), epoch)
                    .unwrap()
                    .removed_objects
                    .is_empty()
            );
        }
    }
    for (h, b) in &expected {
        assert_eq!(&store.restore(h).unwrap()["folio/content.bin"], b);
    }
    let p = Retention::default();
    let preview = store.preview_cleanup(&p, epoch + 8 * day).unwrap();
    assert!(!preview.retired_versions.is_empty());
    fn total(path: &std::path::Path) -> i128 {
        if path.is_file() {
            return i128::from(path.metadata().unwrap().len());
        }
        std::fs::read_dir(path)
            .unwrap()
            .map(|e| total(&e.unwrap().path()))
            .sum()
    }
    let dir = f.project.join(".folio/history");
    let before = total(&dir);
    assert_eq!(store.cleanup(&p, epoch + 8 * day).unwrap(), preview);
    assert_eq!(before - total(&dir), preview.net_reclaimed_bytes());
    let listed: std::collections::BTreeSet<_> = store
        .retained_ancestors("document", parent.as_ref().unwrap())
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(listed.len(), expected.len() - preview.retired_versions.len());
    assert!(named.iter().all(|id| listed.contains(id)));
    assert!(store.verify().unwrap().issues.is_empty());
    for (h, b) in &expected {
        if preview.retired_versions.contains(h) {
            assert!(!named.contains(h));
            assert!(store.restore(h).is_err());
        } else {
            assert_eq!(&store.restore(h).unwrap()["folio/content.bin"], b);
        }
    }
    assert_eq!(store.asset("assets/logo", &asset).unwrap(), b"old asset");
    assert!(
        store
            .preview_cleanup(&p, epoch + 8 * day)
            .unwrap()
            .removed_objects
            .is_empty()
    );
    std::fs::remove_dir_all(f.project.join(".folio/history/refs")).unwrap();
    assert_eq!(
        store.rebuild_refs().unwrap(),
        expected.len() - preview.retired_versions.len()
    );
}
#[test]
fn close_plus_180_days_preserves_activity_and_expired_chain_boundary() {
    let f = Fixture::new();
    let t = now();
    let old = f.store.archive_blob(b"older").unwrap();
    let mut e = Event {
        format: 1,
        scope: "d".into(),
        sequence: 1,
        previous: None,
        utc_seconds: t,
        author: "a".into(),
        device: "x".into(),
        payload: Payload::Journal {
            command: "move".into(),
            changes: vec![Detail {
                change: Change {
                    id: "i".into(),
                    kind: "Rectangle".into(),
                    pages: vec![],
                    authors: vec!["a".into()],
                    category: Category::Geometry,
                },
                before: Some(old.clone()),
                after: None,
            }],
        },
    };
    let h = f.store.record(e.clone(), None).unwrap();
    let mut a = e.clone();
    a.payload = Payload::Activity {
        action: Action::Close,
        description: String::new(),
    };
    f.store.record(a, None).unwrap();
    let p = Retention {
        closed_documents: BTreeMap::from([("d".into(), t)]),
        ..Retention::default()
    };
    assert!(
        f.store
            .preview_cleanup(&p, t + 180 * 86400)
            .unwrap()
            .expired_events
            .is_empty()
    );
    let plan = f.store.cleanup(&p, t + 181 * 86400).unwrap();
    assert!(plan.removed_objects.contains(&old));
    assert_eq!(f.store.events(Stream::Activity, "d").unwrap().len(), 1);
    assert!(f.store.events(Stream::Journal, "d").unwrap().is_empty());
    e.sequence = 2;
    e.previous = Some(h);
    e.utc_seconds += 182 * 86400;
    e.payload = Payload::Journal {
        command: "rename".into(),
        changes: vec![],
    };
    f.store.record(e, None).unwrap();
    assert!(f.store.verify().unwrap().issues.is_empty());
    assert_eq!(f.store.events(Stream::Journal, "d").unwrap().len(), 1);
    let marker = std::fs::read_dir(f.project.join(".folio/history/retired-journal/d"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(marker, b"broken").unwrap();
    let damaged = f.store.verify().unwrap();
    assert!(
        damaged
            .issues
            .iter()
            .any(|i| i.location == "journal/d" && i.finding == Finding::Corrupt)
    );
    assert!(
        f.store
            .preview_cleanup(&Retention::default(), t + 200 * 86400)
            .is_err()
    );
}
