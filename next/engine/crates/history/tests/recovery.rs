mod common;
use common::*;
use folio_history::*;
use std::{fs, io::Error};
#[test]
fn h2_crash_each_stage_then_rebuild_refs() {
    for cut in [
        Stage::Blob(0),
        Stage::Blob(1),
        Stage::Tree,
        Stage::Version,
        Stage::Refs,
    ] {
        let f = Fixture::new();
        let store = &f.store;
        let mut s = snapshot(b"first");
        let first = store.save(&s, None).unwrap();
        s.parents = vec![first.clone()];
        s.parts.insert("a".into(), Part::Bytes(b"next"[..].into()));
        assert!(
            store
                .save_with_hook(&s, None, |stage| if stage == cut {
                    Err(Error::other("stop"))
                } else {
                    Ok(())
                })
                .is_err()
        );
        assert!(store.restore(&first).is_ok());
        let n = store.rebuild_refs().unwrap();
        assert_eq!(n, usize::from(cut == Stage::Version));
        assert!(store.verify().unwrap().issues.is_empty());
        let second = store.save(&s, None).unwrap();
        assert!(store.restore(&second).is_ok());
    }
}
#[test]
fn h3_damage_detection_unavailable_source_and_exact_repair() {
    let f = Fixture::new();
    let store = &f.store;
    let data = b"original data";
    let h = Hash::of(data);
    let v = store.save(&snapshot(data), None).unwrap();
    let p = obj(&f, &h);
    let mut seed = 0x16c6_f38a_u64;
    for mode in 0..4 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let mut b = fs::read(&p).unwrap();
        match mode {
            0 => {
                let j = b.len() - 1 - (seed % 3) as usize;
                b[j] ^= 32;
                fs::write(&p, b).unwrap();
            }
            1 => {
                b.truncate(1 + (seed % 13) as usize);
                fs::write(&p, b).unwrap();
            }
            2 => fs::remove_file(&p).unwrap(),
            _ => {
                b[0] = 0;
                fs::write(&p, b).unwrap();
            }
        }
        let r = store.repair(|_, _| Ok(Some(vec![9]))).unwrap();
        if mode == 2 {
            assert!(r.incomplete_versions.contains(&v));
        } else {
            assert!(r.damaged_versions.contains(&v));
        }
        assert!(store.restore(&v).is_err());
        assert!(
            store
                .repair(|bad, _| Ok((bad == &h).then(|| data.to_vec())))
                .unwrap()
                .issues
                .is_empty()
        );
        assert_eq!(store.restore(&v).unwrap()["folio/content.bin"], data);
    }
}
#[test]
fn torn_ref_retains_valid_lines_and_pending_downloads() {
    let f = Fixture::new();
    let v = f.store.save(&snapshot(b"present"), None).unwrap();
    let dir = f.project.join(".folio/history/refs/document");
    let path = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let late = Hash::of(b"pending");
    fs::write(&path, format!("\"{late}\"\n{{torn")).unwrap();
    assert!(
        f.store
            .verify()
            .unwrap()
            .issues
            .iter()
            .any(|i| i.location == "refs")
    );
    assert_eq!(f.store.rebuild_refs().unwrap(), 1);
    let report = f.store.verify().unwrap();
    assert_eq!(report.incomplete_versions, [late].into());
    assert!(report.heads["document"].contains(&v));
    assert_eq!(f.store.rebuild_refs().unwrap(), 0);
}
#[test]
fn h4_concurrent_writers_conflict_copies_late_objects_and_forks() {
    let f = Fixture::new();
    let root = f.store.save(&snapshot(b"base"), None).unwrap();
    let second = Store::open(&f.project, &f.dir.join("installation2")).unwrap();
    std::thread::scope(|scope| {
        for (k, store) in [("a", &f.store), ("b", &second)] {
            let mut s = snapshot(k.as_bytes());
            s.parents = vec![root.clone()];
            scope.spawn(move || store.save(&s, None).unwrap());
        }
    });
    let dir = f.project.join(".folio/history/refs/document");
    let paths: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 2);
    fs::copy(&paths[0], dir.join("conflict copy.log")).unwrap();
    let report = f.store.verify().unwrap();
    assert!(report.issues.is_empty());
    assert_eq!(report.heads["document"].len(), 2);
    let h = Hash::of(b"a");
    let p = obj(&f, &h);
    let saved = fs::read(&p).unwrap();
    fs::remove_file(&p).unwrap();
    let r = f.store.verify().unwrap();
    assert_eq!(r.incomplete_versions.len(), 1);
    assert!(r.damaged_versions.is_empty());
    fs::write(&p, saved).unwrap();
    assert!(f.store.verify().unwrap().issues.is_empty());
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(f.store.rebuild_refs().unwrap(), 3);
    assert_eq!(f.store.rebuild_refs().unwrap(), 0);
}
