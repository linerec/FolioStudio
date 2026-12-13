use crate::{Hash, Store, Stream, cbor, fs, invalid, store::scope};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Result};
#[derive(Serialize, Deserialize)]
struct Boundary {
    format: u8,
    document: String,
    entries: BTreeMap<Hash, u64>,
}
impl Store {
    pub(crate) fn journal_boundary(
        &self,
        stream: Stream,
        doc: &str,
    ) -> Result<BTreeMap<Hash, u64>> {
        let mut out = BTreeMap::new();
        if stream != Stream::Journal {
            return Ok(out);
        }
        scope(doc)?;
        let dir = format!("retired-journal/{doc}");
        for name in fs::names(&self.path(&dir)?)? {
            let Some(id) = name.strip_suffix(".mark") else {
                continue;
            };
            let bytes = std::fs::read(self.path(&format!("{dir}/{name}"))?)?;
            if Hash::of(&bytes).as_str() != id {
                return Err(invalid("세부 변경 정리 기록이 손상되었습니다."));
            }
            let b: Boundary = cbor::decode(&bytes)?;
            if b.format != 1 || b.document != doc || b.entries.values().any(|v| *v == 0) {
                return Err(invalid("세부 변경 정리 기록이 잘못되었습니다."));
            }
            out.extend(b.entries);
        }
        Ok(out)
    }
    pub(crate) fn boundary_bytes(doc: &str, entries: &BTreeMap<Hash, u64>) -> Result<Vec<u8>> {
        cbor::encode(&Boundary {
            format: 1,
            document: doc.into(),
            entries: entries.clone(),
        })
    }
    pub(crate) fn retire_journal(&self, doc: &str, entries: &BTreeMap<Hash, u64>) -> Result<()> {
        let bytes = Self::boundary_bytes(doc, entries)?;
        let h = Hash::of(&bytes);
        fs::write(
            &self.path(&format!("retired-journal/{doc}/{h}.mark"))?,
            &bytes,
        )
    }
}
