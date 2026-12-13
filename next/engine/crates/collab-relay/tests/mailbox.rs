use folio_collab_relay::mailbox::*;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../artifacts/collab-c2-20261023/userdata")
            });
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "mailbox-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> Mailbox {
        Mailbox::open(&self.0, Limits::default()).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn key(n: u8) -> Delivery {
    Delivery {
        space: [1; 16],
        sender: [2; 16],
        recipient: [3; 16],
        message: [n; 16],
    }
}

#[test]
fn resume_after_crash_and_duplicate_retries() {
    let dir = Temp::new();
    let mut store = dir.open();
    let k = key(4);
    assert_eq!(store.begin(k, 6, 100).unwrap(), 0);
    assert_eq!(store.append(k, 0, b"abc", 101).unwrap(), 3);
    assert!(
        store
            .pending(k.space, k.recipient, 0, 101)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store.append(k, 4, b"d", 101),
        Err(Error::Conflict)
    ));
    drop(store);
    // Simulate an interruption after writing but before the index commit.
    let path = fs::read_dir(dir.0.join("envelopes"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(b"uncommitted").unwrap();
    drop(file);
    let mut store = dir.open();
    assert_eq!(store.begin(k, 6, 102).unwrap(), 3);
    assert_eq!(store.expiry(k).unwrap(), 100 + RETENTION_SECS);
    let other = Delivery { sender: [9; 16], ..k };
    assert!(matches!(store.expiry(other), Err(Error::Missing)));
    assert!(matches!(store.begin(k, 7, 102), Err(Error::Conflict)));
    assert!(matches!(
        store.append(k, 0, b"xxx", 102),
        Err(Error::Conflict)
    ));
    assert_eq!(store.append(k, 0, b"abc", 102).unwrap(), 3);
    assert_eq!(store.append(k, 3, b"def", 103).unwrap(), 6);
    assert_eq!(fs::read(&path).unwrap(), b"abcdef");
    let item = &store.pending(k.space, k.recipient, 0, 104).unwrap()[0];
    assert_eq!(
        store
            .read(k.space, k.recipient, item.cursor, 1, 104)
            .unwrap(),
        b"bcdef"
    );
    for (space, person) in [(k.space, [9; 16]), ([9; 16], k.recipient)] {
        assert!(store.pending(space, person, 0, 104).unwrap().is_empty());
        assert!(matches!(
            store.read(space, person, item.cursor, 0, 104),
            Err(Error::Missing)
        ));
        store.acknowledge(space, person, item.cursor).unwrap();
    }
    assert!(path.is_file());
    store
        .acknowledge(k.space, k.recipient, item.cursor)
        .unwrap();
    store
        .acknowledge(k.space, k.recipient, item.cursor)
        .unwrap();
    assert!(!path.exists());
}

#[test]
fn expiry_and_reservations_include_incomplete_uploads() {
    let dir = Temp::new();
    let mut store = Mailbox::open(
        &dir.0,
        Limits {
            bytes: 10,
            entries: 2,
        },
    )
    .unwrap();
    store.begin(key(1), 6, 1).unwrap();
    store.append(key(1), 0, b"ab", 1).unwrap();
    assert!(matches!(store.begin(key(2), 5, 2), Err(Error::Limit)));
    store.begin(key(2), 4, 2).unwrap();
    store.append(key(2), 0, b"test", 3).unwrap();
    assert_eq!(store.prune(RETENTION_SECS).unwrap(), 0);
    assert_eq!(store.prune(RETENTION_SECS + 1).unwrap(), 1);
    assert!(
        store
            .pending([1; 16], [3; 16], 0, RETENTION_SECS + 2)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store.begin(key(2), 4, RETENTION_SECS + 2),
        Err(Error::Missing)
    ));
    assert_eq!(store.prune(RETENTION_SECS + 2).unwrap(), 1);
    assert_eq!(store.prune(RETENTION_SECS + 2).unwrap(), 0);
    store.begin(key(3), 10, RETENTION_SECS + 2).unwrap();
}

#[test]
fn incomplete_asset_leaves_room_to_deliver_a_small_edit_first() {
    let chunk = folio_collab_proto::frame::CHUNK_BYTES as u64;
    let dir = Temp::new();
    let mut store = Mailbox::open(&dir.0, Limits { bytes: 2*chunk+32, entries: 8 }).unwrap();
    store.begin(key(1), chunk+32, 10).unwrap();
    assert!(matches!(store.begin(key(2), chunk+1, 11), Err(Error::Limit)));
    store.begin(key(3), 4, 12).unwrap();
    store.append(key(3), 0, b"edit", 13).unwrap();
    let items = store.pending([1;16], [3;16], 0, 14).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(store.read([1;16], [3;16], items[0].cursor, 0, 14).unwrap(), b"edit");
}

#[test]
fn two_connections_cannot_reserve_the_same_last_bytes() {
    let dir = Temp::new();
    let (a, b) = (dir.open(), dir.open());
    let barrier = Arc::new(Barrier::new(2));
    let tasks: Vec<_> = [a, b]
        .into_iter()
        .enumerate()
        .map(|(i, mut store)| {
            let sync = barrier.clone();
            std::thread::spawn(move || {
                sync.wait();
                store.begin(key(i as u8), 3_000_000_000, 1)
            })
        })
        .collect();
    let results: Vec<_> = tasks.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|v| matches!(v, Err(Error::Limit)))
            .count(),
        1
    );
}

#[test]
fn one_mebibyte_chunks_and_three_offline_recipients() {
    use folio_collab_proto::frame::CHUNK_BYTES;
    let dir = Temp::new();
    let mut store = dir.open();
    let ciphertext = vec![0xa5; CHUNK_BYTES];
    for n in 1..=3 {
        let k = Delivery {
            recipient: [n; 16],
            ..key(n)
        };
        store.begin(k, CHUNK_BYTES as u64 + 1, 0).unwrap();
        assert!(matches!(
            store.append(k, 0, &vec![0; CHUNK_BYTES + 1], 1),
            Err(Error::Invalid)
        ));
        store.append(k, 0, &ciphertext, 1).unwrap();
        store.append(k, CHUNK_BYTES as u64, &[n], 1).unwrap();
    }
    drop(store);
    let mut store = dir.open();
    for n in 1..=3 {
        let k = Delivery {
            recipient: [n; 16],
            ..key(n)
        };
        let items = store.pending(k.space, k.recipient, 0, 2).unwrap();
        assert_eq!(items.len(), 1);
        let c = items[0].cursor;
        assert_eq!(
            store.read(k.space, k.recipient, c, 0, 2).unwrap(),
            ciphertext
        );
        assert_eq!(
            store
                .read(k.space, k.recipient, c, CHUNK_BYTES as u64, 2)
                .unwrap(),
            [n]
        );
    }
}
