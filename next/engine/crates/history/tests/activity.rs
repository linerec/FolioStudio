mod common;
use common::*;
use folio_history::*;
#[test]
fn rotated_shards_are_immutable_and_a_lost_tail_has_a_visible_gap() {
    let f = Fixture::new();
    let mut event = Event {
        format: 1,
        scope: "space".into(),
        sequence: 1,
        previous: None,
        utc_seconds: 0,
        author: "author".into(),
        device: "device".into(),
        payload: Payload::Activity {
            action: Action::Open,
            description: "a".repeat(560_000),
        },
    };
    let first = f.store.record(event.clone(), None).unwrap();
    let dir = f.project.join(".folio/history/activity/space");
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = std::fs::read(&file).unwrap();
    event.previous = Some(first);
    event.sequence = 2;
    let last = f.store.record(event, None).unwrap();
    let next = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p != &file)
        .unwrap();
    assert_eq!(original, std::fs::read(file).unwrap());
    let late = std::fs::read(&next).unwrap();
    std::fs::remove_file(&next).unwrap();
    let log = f.store.activity_history("space").unwrap();
    assert_eq!(log.records.len(), 1);
    assert!(log.missing.contains(&last));
    assert!(
        f.store
            .verify()
            .unwrap()
            .issues
            .iter()
            .any(|i| i.finding == Finding::Missing)
    );
    std::fs::write(&next, late).unwrap();
    assert!(f.store.verify().unwrap().issues.is_empty());
    std::fs::rename(dir, f.dir.join("offline-shards")).unwrap();
    assert!(
        f.store
            .activity_history("space")
            .unwrap()
            .missing
            .contains(&last)
    );
    assert!(
        f.store
            .verify()
            .unwrap()
            .issues
            .iter()
            .any(|i| i.object.as_ref() == Some(&last))
    );
}
