use crate::{
    Credential, Hash, Kind, Part, Revision, Snapshot, Store, Tree, Version, cbor, invalid, sign,
    store::scope,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Result,
};
pub const VERSION_DOMAIN: &str = "folio.history.version.1";
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Stage {
    Blob(usize),
    Tree,
    Version,
    Refs,
}

pub(crate) fn decode_version(data: &[u8]) -> Result<Version> {
    let v: Version = cbor::decode(data)?;
    let r = &v.revision;
    crate::schema::format_one(r.format)?;
    scope(&r.meta.document)?;
    if r.sequence == 0 || r.parents.iter().collect::<BTreeSet<_>>().len() != r.parents.len() {
        return Err(invalid("부모 버전 또는 버전 순번이 잘못되었습니다."));
    }
    sign::verify(
        VERSION_DOMAIN,
        r,
        v.signature.as_ref(),
        r.meta.kind.needs_signature(),
    )?;
    Ok(v)
}
impl Store {
    pub(crate) fn version_raw(&self, id: &Hash) -> Result<Version> {
        decode_version(&self.object(id, Kind::Version)?.0)
    }
    pub(crate) fn tree_raw(&self, id: &Hash) -> Result<Tree> {
        let t: Tree = cbor::decode(&self.object(id, Kind::Tree)?.0)?;
        t.validate()?;
        Ok(t)
    }
    pub fn version(&self, id: &Hash) -> Result<Version> {
        let _lock = self.guard(false)?;
        self.version_raw(id)
    }
    pub fn tree(&self, id: &Hash) -> Result<Tree> {
        let _lock = self.guard(false)?;
        self.tree_raw(id)
    }
    pub fn save(&self, s: &Snapshot, key: Option<&Credential>) -> Result<Hash> {
        self.save_with_hook(s, key, |_| Ok(()))
    }
    pub fn save_with_hook(
        &self,
        s: &Snapshot,
        key: Option<&Credential>,
        hook: impl FnMut(Stage) -> Result<()>,
    ) -> Result<Hash> {
        self.save_finalized(s, key, hook, |_| {})
    }
    /// Attach document placement to computed changes before signing the immutable revision.
    pub fn save_with_pages(&self, s: &Snapshot, place: impl FnOnce(&mut [crate::Change])) -> Result<Hash> {
        self.save_finalized(s, None, |_| Ok(()), place)
    }
    fn save_finalized(&self, s: &Snapshot, key: Option<&Credential>, mut hook: impl FnMut(Stage) -> Result<()>,
        place: impl FnOnce(&mut [crate::Change])) -> Result<Hash> {
        let _lock = self.guard(true)?;
        let mut revision = self.prepare_tree(s, &mut hook)?;
        place(&mut revision.meta.changes);
        let signature = sign::seal(
            VERSION_DOMAIN,
            &revision,
            key,
            revision.meta.kind.needs_signature(),
        )?;
        let id = self.put(
            Kind::Version,
            &cbor::encode(&Version {
                revision,
                signature,
            })?,
            None,
        )?;
        hook(Stage::Version)?;
        self.append("refs", &s.meta.document, &id)?;
        hook(Stage::Refs)?;
        if s.meta.kind.milestone() {
            self.backup_published(&id);
        }
        Ok(id)
    }
    pub fn compare_snapshot(&self, before: &Hash, snapshot: &Snapshot, ctx: &crate::Attribution) -> Result<Vec<crate::Difference>> {
        let _lock = self.guard(true)?;
        let old = self.tree_raw(&self.version_raw(before)?.revision.tree)?;
        let working = self.snapshot_tree(snapshot, Some(&old), &mut |_| Ok(()))?;
        self.compare_trees(&old, &working, ctx)
    }
    fn snapshot_tree(&self, s: &Snapshot, base: Option<&Tree>, hook: &mut impl FnMut(Stage) -> Result<()>) -> Result<Tree> {
        let mut tree = Tree {
            format: 1,
            parts: BTreeMap::new(),
            assets: s.assets.clone(),
            fonts: s.fonts.clone(),
        };
        for (i, (name, part)) in s.parts.iter().enumerate() {
            let previous = base.and_then(|t| t.parts.get(name));
            let id = match part {
                Part::Bytes(bytes) => self.put(Kind::Blob, bytes, previous)?,
                Part::Stored(h) => {
                    if previous != Some(h) {
                        self.object(h, Kind::Blob)?;
                    }
                    h.clone()
                }
            };
            tree.parts.insert(name.clone(), id);
            if matches!(part, Part::Bytes(_)) {
                hook(Stage::Blob(i))?;
            }
        }
        tree.validate()?;
        for (name, hash) in &tree.assets {
            if base.and_then(|tree| tree.assets.get(name)) != Some(hash) {
                self.asset_raw(name, hash)?;
            }
        }
        Ok(tree)
    }
    fn prepare_tree(
        &self,
        s: &Snapshot,
        hook: &mut impl FnMut(Stage) -> Result<()>,
    ) -> Result<Revision> {
        scope(&s.meta.document)?;
        if s.parents.iter().collect::<BTreeSet<_>>().len() != s.parents.len() {
            return Err(invalid("부모 버전이 중복되었습니다."));
        }
        let mut seq = 0;
        let mut base = None;
        for p in &s.parents {
            let v = self.version_raw(p)?.revision;
            if v.meta.document != s.meta.document {
                return Err(invalid("부모 버전의 문서가 다릅니다."));
            }
            seq = seq.max(v.sequence);
            if base.is_none() {
                base = Some((self.tree_raw(&v.tree)?, v.tree));
            }
        }
        let tree = self.snapshot_tree(s, base.as_ref().map(|(t, _)| t), hook)?;
        let mut meta = s.meta.clone();
        if meta.changes.is_empty() && matches!(meta.kind, crate::VersionKind::Auto | crate::VersionKind::Save | crate::VersionKind::Named | crate::VersionKind::Restore | crate::VersionKind::Release | crate::VersionKind::Import) && let Some((old, _)) = &base {
            let ctx = crate::Attribution { host: meta.authors.first().cloned().unwrap_or_default(), ..Default::default() };
            meta.changes = self.compare_trees(old, &tree, &ctx)?.into_iter().map(|d|d.change).collect();
        }
        let tree = self.put(
            Kind::Tree,
            &cbor::encode(&tree)?,
            base.as_ref().map(|(_, h)| h),
        )?;
        hook(Stage::Tree)?;
        Ok(Revision {
            format: 1,
            tree,
            parents: s.parents.clone(),
            sequence: seq
                .checked_add(1)
                .ok_or_else(|| invalid("버전 순번 한도를 넘었습니다."))?,
            meta,
        })
    }
    /// Keep an immutable snapshot alive while the submitting device is disconnected.
    pub fn prepare_collaboration(&self, s: &Snapshot) -> Result<Revision> {
        let _lock = self.guard(true)?;
        let revision = self.prepare_tree(s, &mut |_| Ok(()))?;
        let pin = self.path(&format!("collaboration-pins/{}", revision.tree))?;
        if !pin.try_exists()? {
            crate::fs::write(&pin, &[])?;
        }
        Ok(revision)
    }
    pub fn signed_version_id(version: &Version) -> Result<Hash> {
        let data = cbor::encode(version)?;
        decode_version(&data)?;
        Ok(Hash::of(&data))
    }
    /// Replaying a committed collaboration checkpoint must append its reference only once.
    pub fn publish_collaboration(&self, version: &Version) -> Result<Hash> {
        let _lock = self.guard(true)?;
        let id = Self::signed_version_id(version)?;
        let r = &version.revision;
        self.tree_raw(&r.tree)?;
        let mut sequence = 0;
        for parent in &r.parents {
            let prev = self.version_raw(parent)?.revision;
            if prev.meta.document != r.meta.document {
                return Err(invalid("부모 버전의 문서가 다릅니다."));
            }
            sequence = sequence.max(prev.sequence);
        }
        if sequence.checked_add(1) != Some(r.sequence) {
            return Err(invalid("버전 순번을 확인할 수 없습니다."));
        }
        self.put(Kind::Version, &cbor::encode(version)?, None)?;
        if !self.rows::<Hash>("refs", &r.meta.document)?.contains(&id) {
            self.append("refs", &r.meta.document, &id)?;
        }
        if r.meta.kind.milestone() {
            self.backup_published(&id);
        }
        Ok(id)
    }
    /// Follow the published branch through cleanup receipts without offering expired versions.
    pub fn retained_ancestors(&self, document: &str, head: &Hash) -> Result<Vec<(Hash, Version)>> {
        let _lock = self.guard(false)?;
        let refs = self.rows::<Hash>("refs", document)?;
        let retired = self.receipts(document)?;
        let mut pending = vec![head.clone()];
        let mut visited = BTreeSet::new();
        let mut versions = Vec::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            if let Some(receipt) = retired.get(&id) {
                pending.extend(receipt.revision.parents.iter().cloned());
            } else if refs.contains(&id) {
                let version = self.version_raw(&id)?;
                if version.revision.meta.document != document {
                    return Err(invalid("버전이 다른 문서에 속합니다."));
                }
                pending.extend(version.revision.parents.iter().cloned());
                versions.push((id, version));
            }
        }
        Ok(versions)
    }
    pub fn referenced_versions(&self, document: &str) -> Result<Vec<(u64, Hash)>> {
        let _lock = self.guard(false)?;
        let mut heads = Vec::new();
        let retired = self.receipts(document)?;
        for id in self.rows::<Hash>("refs", document)? {
            if retired.contains_key(&id) {
                continue;
            }
            let version = self.version_raw(&id)?;
            heads.push((version.revision.sequence, id));
        }
        heads.sort();
        Ok(heads)
    }
    pub fn restore(&self, id: &Hash) -> Result<BTreeMap<String, Vec<u8>>> {
        let _lock = self.guard(false)?;
        let tree = self.tree_raw(&self.version_raw(id)?.revision.tree)?;
        tree.parts
            .into_iter()
            .map(|(name, h)| Ok((name, self.object(&h, Kind::Blob)?.0)))
            .collect()
    }
    pub fn asset(&self, path: &str, id: &Hash) -> Result<Vec<u8>> {
        let _lock = self.guard(false)?;
        self.asset_raw(path, id)
    }
    pub(crate) fn asset_raw(&self, path: &str, id: &Hash) -> Result<Vec<u8>> {
        if !path.starts_with("assets/") {
            return Err(invalid("자산 경로가 잘못되었습니다."));
        }
        let p = crate::fs::checked(&self.project, path)?;
        if let Ok(data) = std::fs::read(p)
            && Hash::of(&data) == *id
        {
            return Ok(data);
        }
        Ok(self.object(id, Kind::Blob)?.0)
    }
}
