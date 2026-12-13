//! A receipt is an exact, signed-or-unsigned copy of the pruned version metadata.
//! It preserves the parent DAG without retaining expired package bytes. Its filename
//! authenticates the receipt exactly like the original version object.
use crate::{Hash, Store, Version, cbor, fs, invalid, store::scope};
use std::{collections::BTreeMap, io::Result};
impl Store {
    pub(crate) fn receipts(&self, doc: &str) -> Result<BTreeMap<Hash, Version>> {
        scope(doc)?;
        let mut out = BTreeMap::new();
        for n in fs::names(&self.path(&format!("retired/{doc}"))?)? {
            let Some(s) = n.strip_suffix(".mark") else {
                continue;
            };
            let h = Hash::try_from(s.to_owned()).map_err(invalid)?;
            let b = std::fs::read(self.path(&format!("retired/{doc}/{n}"))?)?;
            if Hash::of(&b) != h {
                return Err(invalid("정리한 버전 기록의 해시가 일치하지 않습니다."));
            }
            let v = crate::version::decode_version(&b)?;
            if v.revision.meta.document != doc
                || v.revision.meta.kind.milestone()
                || !v.revision.meta.name.is_empty()
            {
                return Err(invalid("정리할 수 없는 버전입니다."));
            }
            out.insert(h, v);
        }
        Ok(out)
    }
    pub(crate) fn retire(&self, id: &Hash, v: &Version) -> Result<()> {
        let path = self.path(&format!("retired/{}/{id}.mark", v.revision.meta.document))?;
        fs::write(&path, &cbor::encode(v)?)
    }
}
