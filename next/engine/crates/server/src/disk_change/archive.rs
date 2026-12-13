use folio_history::{Hash, Store};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

const PART_BYTES: usize = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Parts {
    digest: Hash,
    pieces: Vec<Hash>,
}

// A plain digest is the original single-object representation used in pending choices
// and history notes. Larger packages use a pinned list of individually pinned pieces.
pub(super) fn save(store: &Store, bytes: &[u8]) -> io::Result<String> {
    if bytes.len() <= PART_BYTES {
        return store.archive_collaboration_blob(bytes).map(String::from);
    }
    let pieces = bytes
        .chunks(PART_BYTES)
        .map(|piece| store.archive_collaboration_blob(piece))
        .collect::<io::Result<_>>()?;
    let index = Parts {
        digest: Hash::of(bytes),
        pieces,
    };
    let id = store.archive_collaboration_blob(&serde_json::to_vec(&index)?)?;
    Ok(format!("parts:{id}"))
}

pub(super) struct Package {
    pub digest: Hash,
    pieces: Vec<Hash>,
}

impl Package {
    pub fn open(store: &Store, reference: &str) -> io::Result<Self> {
        let parse = |s: &str| Hash::try_from(s.to_owned()).map_err(io::Error::other);
        if let Some(index) = reference.strip_prefix("parts:") {
            let index: Parts = serde_json::from_slice(&store.read_blob(&parse(index)?)?)?;
            return Ok(Self {
                digest: index.digest,
                pieces: index.pieces,
            });
        }
        let digest = parse(reference)?;
        Ok(Self {
            pieces: vec![digest.clone()],
            digest,
        })
    }

    pub fn write_to(&self, store: &Store, out: &mut dyn Write) -> io::Result<()> {
        for id in &self.pieces {
            out.write_all(&store.read_blob(id)?)?;
        }
        Ok(())
    }

    pub fn verify(&self, path: &std::path::Path) -> io::Result<()> {
        if folio_project::hash::sha256_file(path)?.0 != self.digest.as_str() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "기록의 SHA-256 값이 일치하지 않습니다.",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_larger_than_one_history_object_round_trips() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(4)
            .unwrap()
            .join("artifacts/collab-c10-20261023/userdata")
            .join(folio_project::util::uuid_v4());
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root, &root.join("profile"))
            .unwrap()
            .with_object_limit(PART_BYTES);
        let mut bytes = vec![42; PART_BYTES + 17];
        bytes[PART_BYTES] = 1;
        let reference = save(&store, &bytes).unwrap();
        assert!(reference.starts_with("parts:"));
        let package = Package::open(&store, &reference).unwrap();
        let mut restored = vec![];
        package.write_to(&store, &mut restored).unwrap();
        assert_eq!(restored, bytes);
        let destination = root.join("export.folio");
        std::fs::write(&destination, &restored).unwrap();
        package.verify(&destination).unwrap();
        std::fs::write(&destination, b"changed").unwrap();
        assert!(package.verify(&destination).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
