use crate::store::blobs::{BlobStore, Digest, verified};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub sequence: u64,
    pub version: Digest,
}
impl Revision {
    /// A peer remembers the last host checkpoint across offline sessions.
    pub fn regressed_from(&self, seen: &Revision) -> bool {
        self.sequence < seen.sequence
            || self.sequence == seen.sequence && self.version != seen.version
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Intact,
    Missing,
    Changed(Digest),
}
pub fn observe(expected: &Digest, bytes: Option<&[u8]>) -> Observation {
    match bytes.map(Digest::of) {
        None => Observation::Missing,
        Some(d) if &d == expected => Observation::Intact,
        Some(d) => Observation::Changed(d),
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum CopySource {
    Host,
    Participant,
    Mailbox,
    History,
}
pub fn recover(
    expected: &Digest,
    sources: &[(CopySource, &dyn BlobStore)],
) -> io::Result<Option<(CopySource, Vec<u8>)>> {
    let mut candidates = sources.to_vec();
    candidates.sort_by_key(|s| s.0);
    let mut error = None;
    for (source, store) in candidates {
        match verified(store, expected) {
            Ok(bytes) => return Ok(Some((source, bytes))),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                ()
            }
            Err(e) => error = Some(e),
        }
    }
    match error {
        Some(e) => Err(e),
        None => Ok(None),
    }
}
#[derive(Default, Serialize, Deserialize)]
pub struct AssetHistory {
    versions: BTreeSet<Digest>,
    #[serde(default)]
    current: BTreeMap<String, Digest>,
}
impl AssetHistory {
    pub fn expected(&self, id: &str) -> Option<&Digest> {
        self.current.get(id)
    }
    /// Called only for an explicit host decision. Missing bytes on disk never
    /// call this path. Retain the verified previous bytes before changing the link.
    pub fn confirm(
        &mut self,
        actor: &str,
        host: &str,
        id: &str,
        previous: Option<(&Digest, &[u8])>,
        replacement: Option<&[u8]>,
        store: &mut dyn BlobStore,
    ) -> io::Result<()> {
        if actor != host || self.current.get(id) != previous.map(|(h, _)| h) {
            return Err(io::Error::other("assetDecisionChanged"));
        }
        if let Some((expected, bytes)) = previous {
            self.retain(store, expected, bytes)?;
        }
        if let Some(bytes) = replacement {
            let hash = Digest::of(bytes);
            self.retain(store, &hash, bytes)?;
            self.current.insert(id.to_owned(), hash);
        } else {
            self.current.remove(id);
        }
        Ok(())
    }
    /// Called before the host confirms replacement or unlinking. Failing to retain
    /// the expected previous bytes leaves the asset registration intact.
    pub fn retain(
        &mut self,
        store: &mut dyn BlobStore,
        expected: &Digest,
        bytes: &[u8],
    ) -> io::Result<()> {
        if &Digest::of(bytes) != expected || &store.put(bytes)? != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "assetHashMismatch",
            ));
        }
        self.versions.insert(expected.clone());
        Ok(())
    }
    /// These are released references; the shared backend reclaims bytes only after
    /// checking all history, submission, conflict and chat roots.
    pub fn release(
        &mut self,
        now: u64,
        closed_at: Option<u64>,
        host_confirmed: bool,
        pinned: &BTreeSet<Digest>,
    ) -> Vec<Digest> {
        if !host_confirmed && !closed_at.is_some_and(|t| now.saturating_sub(t) >= 30 * 86_400) {
            return Vec::new();
        }
        let unused: Vec<_> = self
            .versions
            .difference(pinned)
            .filter(|hash| !self.current.values().any(|current| current == *hash))
            .cloned()
            .collect();
        for digest in &unused {
            self.versions.remove(digest);
        }
        unused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::blobs::MemoryBlobs;
    #[test]
    fn missing_is_recoverable_and_pins_survive_collection() {
        let mut history = MemoryBlobs::default();
        let empty = MemoryBlobs::default();
        let hash = Digest::of(b"original");
        let mut assets = AssetHistory::default();
        assets.retain(&mut history, &hash, b"original").unwrap();
        assert_eq!(observe(&hash, None), Observation::Missing);
        assert!(matches!(
            observe(&hash, Some(b"new")),
            Observation::Changed(_)
        ));
        assert_eq!(
            recover(
                &hash,
                &[
                    (CopySource::History, &history),
                    (CopySource::Mailbox, &empty)
                ]
            )
            .unwrap()
            .unwrap()
            .0,
            CopySource::History
        );
        assert!(
            assets
                .release(1, None, false, &Default::default())
                .is_empty()
        );
        assert!(
            assets
                .release(30 * 86400, Some(0), false, &[hash.clone()].into())
                .is_empty()
        );
        assets
            .confirm("host", "host", "current", None, Some(b"used"), &mut history)
            .unwrap();
        assert!(
            assets
                .release(30 * 86400 - 1, Some(0), false, &Default::default())
                .is_empty()
        );
        assert_eq!(
            assets.release(30 * 86400, Some(0), false, &Default::default()),
            vec![hash]
        );
    }
}
