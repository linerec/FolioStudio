#![allow(dead_code)]
use folio_history::*;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
static SERIAL: AtomicUsize = AtomicUsize::new(0);
pub struct Fixture {
    pub dir: PathBuf,
    pub project: PathBuf,
    pub store: Store,
}
impl Fixture {
    pub fn new() -> Self {
        let profile = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../artifacts/history-c1-20261023/userdata")
            });
        let dir = profile.join(format!(
            "history-test-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let project = dir.join("잡지");
        std::fs::create_dir_all(&project).unwrap();
        let store = Store::open(&project, &dir.join("installation")).unwrap();
        Self {
            dir,
            project,
            store,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
pub fn snapshot(bytes: &[u8]) -> Snapshot {
    Snapshot {
        parts: BTreeMap::from([("folio/content.bin".into(), Part::Bytes(bytes.into()))]),
        assets: BTreeMap::new(),
        fonts: vec![],
        parents: vec![],
        meta: Metadata {
            release: None,
            document: "document".into(),
            utc_seconds: 0,
            offset_minutes: 0,
            authors: vec!["편집자".into()],
            kind: VersionKind::Save,
            name: String::new(),
            note: String::new(),
            changes: vec![],
        },
    }
}
pub fn obj(f: &Fixture, h: &Hash) -> PathBuf {
    f.project
        .join(".folio/history/objects")
        .join(&h.as_str()[..2])
        .join(h.as_str())
}
