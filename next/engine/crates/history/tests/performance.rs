mod common;
use common::*;
use folio_history::*;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn millis(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
fn bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            if p.is_dir() {
                bytes(&p)
            } else {
                fs::metadata(p).unwrap().len()
            }
        })
        .sum()
}
fn stats(label: &str, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    println!(
        "{label} median_ms={:.3} max_ms={:.3} n={}",
        times[times.len() / 2],
        times.last().unwrap(),
        times.len()
    );
}
#[test]
#[ignore = "10,000 persisted versions; run in release mode"]
fn list_10000() {
    let f = Fixture::new();
    let mut snap = snapshot(b"");
    snap.parts.clear();
    for i in 0..10000 {
        snap.meta.note = i.to_string();
        f.store.save(&snap, None).unwrap();
        if (i + 1) % 2000 == 0 {
            println!("index fixture {}", i + 1);
        }
    }
    let start = Instant::now();
    assert_eq!(
        f.store.rebuild_index("document").unwrap().versions.len(),
        10000
    );
    println!("index_rebuild_ms={:.3}", millis(start.elapsed()));
    let mut ms = vec![];
    for _ in 0..7 {
        let start = Instant::now();
        let index = f.store.index("document").unwrap();
        ms.push(millis(start.elapsed()));
        assert_eq!(index.versions.len(), 10000);
    }
    stats("index", ms);
}
fn magazine() -> BTreeMap<String, Vec<u8>> {
    let file = std::env::var_os("FOLIO_HISTORY_MAGAZINE").map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../artifacts/history-c1-20261023/userdata/magazine-67mb.folio"));
    assert_eq!(
        fs::metadata(&file).expect("run fixture.py first").len(),
        67_214_658
    );
    let mut archive = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut content = vec![];
        entry.read_to_end(&mut content).unwrap();
        entries.insert(entry.name().unwrap().into_owned(), content);
    }
    entries
}
fn measure(f: &Fixture, mut entries: BTreeMap<String, Vec<u8>>, count: usize, monthly: bool) {
    let mut snap = snapshot(b"");
    snap.parts = entries
        .iter()
        .map(|(k, v)| (k.clone(), Part::Bytes(Arc::from(v.as_slice()))))
        .collect();
    let mut parent = f.store.save(&snap, None).unwrap();
    let mut parts = f
        .store
        .tree(&f.store.version(&parent).unwrap().revision.tree)
        .unwrap()
        .parts;
    let keys: Vec<_> = entries
        .iter()
        .filter(|(k, v)| k.starts_with("Stories/") && v.windows(10).any(|a| a == b"</Content>"))
        .take(3)
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(keys.len(), 3);
    let queue = WriteQueue::start(f.store.clone(), 128 * 1024 * 1024).unwrap();
    let mut front = vec![];
    let mut back = vec![];
    let mut compare = vec![];
    let mut open = vec![];
    let mut prev_event = None;
    let mut prev_activity = None;
    for i in 1..=count {
        for name in &keys {
            let b = entries.get_mut(name).unwrap();
            let pos = b.windows(10).position(|s| s == b"</Content>").unwrap();
            b.splice(pos..pos, format!(" edit{i}").bytes());
        }
        let start = Instant::now();
        let mut job = snapshot(b"");
        job.parts = parts
            .iter()
            .map(|(k, v)| (k.clone(), Part::Stored(v.clone())))
            .collect();
        for name in &keys {
            job.parts.insert(
                name.clone(),
                Part::Bytes(Arc::from(entries[name].as_slice())),
            );
        }
        let day = (i - 1) / 3;
        job.meta.utc_seconds = (day * 86400 + i) as i64;
        job.parents = vec![parent.clone()];
        job.meta.authors = vec![format!("editor-{}", i % 3)];
        let change = Change {
            id: format!("page-item-{}", i % 48),
            kind: "TextFrame".into(),
            pages: vec![format!("page-{}", i % 48)],
            category: Category::Text,
            authors: job.meta.authors.clone(),
        };
        job.meta.changes.push(change.clone());
        let rx = queue.submit(job, None, true).unwrap();
        let enqueued = Instant::now();
        front.push(millis(enqueued - start));
        let WriteStatus::Saved(h) = rx.recv().unwrap() else {
            panic!("save failed")
        };
        back.push(millis(enqueued.elapsed()));
        if !monthly {
            let t = Instant::now();
            let changes = f
                .store
                .compare(&parent, &h, &Attribution::default())
                .unwrap();
            compare.push(millis(t.elapsed()));
            assert!(changes.iter().any(|d| d.change.category == Category::Text));
            let t = Instant::now();
            let data = f.store.restore(&h).unwrap();
            open.push(millis(t.elapsed()));
            assert_eq!(data, entries);
        } else {
            let event = Event {
                format: 1,
                scope: "document".into(),
                sequence: i as u64,
                previous: prev_event,
                utc_seconds: (day * 86400 + i) as i64,
                author: format!("editor-{}", i % 3),
                device: "device".into(),
                payload: Payload::Journal {
                    command: "replace-text".into(),
                    changes: vec![Detail {
                        change,
                        before: Some(parts[&keys[0]].clone()),
                        after: Some(Hash::of(&entries[&keys[0]])),
                    }],
                },
            };
            let mut activity = event.clone();
            activity.scope = "space".into();
            activity.previous = prev_activity;
            activity.payload = Payload::Activity {
                action: Action::Assignment,
                description: format!("페이지 {} 할당", i % 48),
            };
            prev_activity = Some(f.store.record(activity, None).unwrap());
            prev_event = Some(f.store.record(event, None).unwrap());
        }
        for name in &keys {
            parts.insert(name.clone(), Hash::of(&entries[name]));
        }
        parent = h;
    }
    if monthly {
        let saved_bytes = bytes(&f.project.join(".folio/history"));
        let mut probe = snapshot(b"while verifying");
        probe.meta.document = "concurrent-edit".into();
        let start = Instant::now();
        let verifier = f.store.verify_background().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!verifier.is_finished());
        let t = Instant::now();
        let accepted = queue.submit(probe, None, true).unwrap();
        println!("month_concurrent_submit_ms={:.3}", millis(t.elapsed()));
        let report = verifier.join().unwrap().unwrap();
        let elapsed = start.elapsed();
        assert!(matches!(accepted.recv().unwrap(), WriteStatus::Saved(_)));
        println!(
            "month_verify_ms={:.3} month_bytes={} versions={} objects={}",
            millis(elapsed),
            saved_bytes,
            report.versions,
            report.objects
        );
        assert!(report.issues.is_empty(), "{:?}", report.issues);
    } else {
        stats("front", front);
        stats("back", back);
        stats("restore", open);
        stats("compare", compare);
    }
}
#[test]
#[ignore = "requires fixture.py and release mode"]
fn magazine_and_month() {
    let mut entries = magazine();
    measure(&Fixture::new(), entries.clone(), 7, false);
    // The published fixture has 20 pages. Add a synthetic spread for the storage workload.
    let mut pages = String::from("<Spread Self='history-month'>");
    for i in 21..=48 {
        pages.push_str(&format!("<Page Self='month-p{i}'/>"));
    }
    pages.push_str("</Spread>");
    entries.insert(
        "Spreads/Spread_history-month.xml".into(),
        pages.into_bytes(),
    );
    measure(&Fixture::new(), entries, 90, true);
}
