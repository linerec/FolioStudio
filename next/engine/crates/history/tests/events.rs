mod common;
use common::*;
use folio_history::*;
#[test]
fn signed_activity_and_object_journal_survive_conflict_copies() {
    let f = Fixture::new();
    let s = &f.store;
    let key = Credential::Key(SigningKey::from_bytes(&[2; 32]).into());
    let mut e = Event {
        format: 1,
        scope: "space".into(),
        sequence: 1,
        previous: None,
        utc_seconds: 0,
        author: "a".into(),
        device: "d".into(),
        payload: Payload::Activity {
            action: Action::Open,
            description: String::new(),
        },
    };
    let h = s.record(e.clone(), None).unwrap();
    e.sequence = 2;
    e.previous = Some(h);
    e.payload = Payload::Activity {
        action: Action::Approve,
        description: "승인".into(),
    };
    assert!(s.record(e.clone(), None).is_err());
    s.record(e, Some(&key)).unwrap();
    let dir = f.project.join(".folio/history/activity/space");
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::copy(&file, dir.join("동기화 충돌.log")).unwrap();
    assert_eq!(s.events(Stream::Activity, "space").unwrap().len(), 2);
    let after = s.archive_blob(b"item").unwrap();
    let journal = Event {
        format: 1,
        scope: "document".into(),
        sequence: 1,
        previous: None,
        utc_seconds: 0,
        author: "b".into(),
        device: "d".into(),
        payload: Payload::Journal {
            command: "move".into(),
            changes: vec![Detail {
                change: Change {
                    id: "item".into(),
                    kind: "TextFrame".into(),
                    pages: vec!["p".into()],
                    authors: vec!["b".into()],
                    category: Category::Geometry,
                },
                before: None,
                after: Some(after),
            }],
        },
    };
    assert_eq!(
        s.record(journal.clone(), None).unwrap(),
        s.record(journal, None).unwrap()
    );
    assert_eq!(s.events(Stream::Journal, "document").unwrap().len(), 1);
}
