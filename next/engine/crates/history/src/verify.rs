use crate::{
    EventRecord, Hash, Kind, Payload, Store, Stream, Tree, Version, cbor, event, fs, invalid,
    version,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Error, ErrorKind, Result},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finding {
    Missing,
    Corrupt,
    NewerFormat,
    Unlisted,
    Index,
}
#[derive(Clone, Debug)]
pub struct Issue {
    pub finding: Finding,
    pub location: String,
    pub object: Option<Hash>,
    pub kind: Option<Kind>,
    pub version: Option<Hash>,
    pub message: String,
}
#[derive(Default, Debug)]
pub struct Verification {
    pub objects: usize,
    pub versions: usize,
    pub issues: Vec<Issue>,
    pub damaged_versions: BTreeSet<Hash>,
    pub incomplete_versions: BTreeSet<Hash>,
    pub heads: BTreeMap<String, BTreeSet<Hash>>,
}
#[derive(Default)]
pub(crate) struct Inventory {
    pub report: Verification,
    pub versions: BTreeMap<Hash, Version>,
    pub trees: BTreeMap<Hash, Tree>,
    pub retired: BTreeMap<Hash, Version>,
    pub kinds: BTreeMap<Hash, Kind>,
    pub bases: BTreeMap<Hash, Hash>,
    pub journals: BTreeMap<String, BTreeMap<Hash, EventRecord>>,
}
fn finding(e: &Error) -> Finding {
    match e.kind() {
        ErrorKind::NotFound => Finding::Missing,
        ErrorKind::Unsupported => Finding::NewerFormat,
        _ => Finding::Corrupt,
    }
}
impl Verification {
    fn note(
        &mut self,
        location: &str,
        id: Option<&Hash>,
        kind: Option<Kind>,
        version: Option<&Hash>,
        e: Error,
    ) {
        let f = finding(&e);
        if let Some(v) = version {
            if f == Finding::Missing {
                self.incomplete_versions.insert(v.clone());
            } else {
                self.damaged_versions.insert(v.clone());
            }
        }
        self.issues.push(Issue {
            finding: f,
            location: location.into(),
            object: id.cloned(),
            kind,
            version: version.cloned(),
            message: e.to_string(),
        });
    }
}
impl Store {
    fn scan_objects(&self, inv: &mut Inventory) -> Result<()> {
        for h in self.object_ids()? {
            inv.report.objects += 1;
            let header = match self.header(&h) {
                Ok(v) => v,
                Err(e) => {
                    inv.report.note("objects", Some(&h), None, None, e);
                    continue;
                }
            };
            let kind = header.kind;
            if let Some(base) = header.base {
                inv.bases.insert(h.clone(), base.clone());
                if let Err(e) = self.header(&base) {
                    inv.report.note("delta", Some(&base), Some(kind), None, e);
                }
            }
            let result = self.object(&h, kind).and_then(|(data, _)| {
                match kind {
                    Kind::Version => {
                        inv.versions
                            .insert(h.clone(), version::decode_version(&data)?);
                    }
                    Kind::Tree => {
                        let t: Tree = cbor::decode(&data)?;
                        t.validate()?;
                        inv.trees.insert(h.clone(), t);
                    }
                    Kind::Blob => {}
                }
                Ok(())
            });
            match result {
                Ok(()) => {
                    inv.kinds.insert(h, kind);
                }
                Err(e) => inv.report.note("objects", Some(&h), Some(kind), None, e),
            }
        }
        Ok(())
    }
    pub(crate) fn inspect(&self) -> Result<Inventory> {
        let mut inv = Inventory::default();
        self.scan_objects(&mut inv)?;
        for doc in fs::names(&self.path("retired")?)? {
            match self.receipts(&doc) {
                Ok(receipts) => inv.retired.extend(receipts),
                Err(e) => inv.report.note("retired", None, None, None, e),
            }
        }
        let mut docs: BTreeSet<_> = fs::names(&self.path("refs")?)?.into_iter().collect();
        docs.extend(
            inv.versions
                .values()
                .map(|v| v.revision.meta.document.clone()),
        );
        for doc in docs {
            let refs = match self.rows::<Hash>("refs", &doc) {
                Ok(rows) => rows,
                Err(e) => {
                    inv.report.note("refs", None, None, None, e);
                    continue;
                }
            };
            for h in &refs {
                if let Some(v) = inv.versions.get(h).or_else(|| inv.retired.get(h)) {
                    if v.revision.meta.document != doc {
                        inv.report.note(
                            "refs",
                            Some(h),
                            Some(Kind::Version),
                            Some(h),
                            invalid("다른 문서의 버전입니다."),
                        );
                    }
                } else {
                    reference(
                        &inv.kinds,
                        &mut inv.report,
                        h,
                        Kind::Version,
                        Some(h),
                        "refs",
                    );
                }
            }
            for (h, v) in &inv.versions {
                if v.revision.meta.document == doc
                    && !refs.contains(h)
                    && !inv.retired.contains_key(h)
                {
                    inv.report.issues.push(Issue {
                        finding: Finding::Unlisted,
                        location: doc.clone(),
                        object: Some(h.clone()),
                        kind: Some(Kind::Version),
                        version: Some(h.clone()),
                        message: "버전 목록에 없는 기록입니다.".into(),
                    });
                }
            }
        }
        let mut parents = BTreeSet::new();
        let mut tree_issues: BTreeMap<Hash, Vec<(Hash, Kind, Finding)>> = BTreeMap::new();
        for (tree_id, tree) in &inv.trees {
            let mut problems = vec![];
            for h in tree.parts.values().collect::<BTreeSet<_>>() {
                if let Some(f) = ref_finding(&inv.kinds, &inv.report, h, Kind::Blob) {
                    problems.push((h.clone(), Kind::Blob, f));
                }
            }
            for (path, h) in &tree.assets {
                if inv.kinds.get(h) != Some(&Kind::Blob)
                    && let Err(e) = self.asset_raw(path, h)
                {
                    problems.push((h.clone(), Kind::Blob, finding(&e)));
                }
            }
            tree_issues.insert(tree_id.clone(), problems);
        }
        for (h, v) in inv.retired.iter().chain(&inv.versions) {
            let r = &v.revision;
            parents.extend(r.parents.iter().cloned());
            let mut max = Some(0u64);
            for p in &r.parents {
                if let Some(parent) = inv.versions.get(p).or_else(|| inv.retired.get(p)) {
                    if parent.revision.meta.document != r.meta.document
                        || parent.revision.sequence >= r.sequence
                    {
                        inv.report.note(
                            "parents",
                            Some(p),
                            Some(Kind::Version),
                            Some(h),
                            invalid("버전 사슬의 순번 또는 문서가 잘못되었습니다."),
                        );
                    }
                    max = max.map(|n| n.max(parent.revision.sequence));
                } else {
                    reference(
                        &inv.kinds,
                        &mut inv.report,
                        p,
                        Kind::Version,
                        Some(h),
                        "parents",
                    );
                    max = None;
                }
            }
            if let Some(max) = max
                && max.checked_add(1) != Some(r.sequence)
            {
                inv.report.note(
                    "parents",
                    Some(h),
                    None,
                    Some(h),
                    invalid("버전 순번이 부모와 맞지 않습니다."),
                );
            }
            if inv.retired.contains_key(h) {
                continue;
            }
            inv.report.versions += 1;
            reference(
                &inv.kinds,
                &mut inv.report,
                &r.tree,
                Kind::Tree,
                Some(h),
                "tree",
            );
            if let Some(problems) = tree_issues.get(&r.tree) {
                for (bad, kind, f) in problems {
                    missing_or_bad(&mut inv.report, bad, *kind, Some(h), "tree", *f);
                }
            }
        }
        for (h, v) in &inv.versions {
            if !parents.contains(h) && !inv.retired.contains_key(h) {
                inv.report
                    .heads
                    .entry(v.revision.meta.document.clone())
                    .or_default()
                    .insert(h.clone());
            }
        }
        for stream in [Stream::Journal, Stream::Activity] {
            let mut scopes: BTreeSet<_> =
                fs::names(&self.path(stream.dir())?)?.into_iter().collect();
            let markers = match stream {
                Stream::Activity => "activity-heads",
                Stream::Journal => "retired-journal",
            };
            scopes.extend(fs::names(&self.path(markers)?)?);
            for doc in scopes {
                match self.event_map(stream, &doc) {
                    Ok(rows) => {
                        if let Err(e) = self
                            .journal_boundary(stream, &doc)
                            .and_then(|boundary| event::check_chain(&rows, &boundary))
                        {
                            inv.report.note(
                                &format!("{}/{doc}", stream.dir()),
                                None,
                                None,
                                None,
                                e,
                            );
                        }
                        if stream == Stream::Activity {
                            match self.missing_activity(&doc, &rows) {
                                Ok(gaps) => {
                                    for id in gaps {
                                        inv.report.note(
                                            &format!("activity/{doc}"),
                                            Some(&id),
                                            None,
                                            None,
                                            Error::new(
                                                ErrorKind::NotFound,
                                                "이 구간의 활동 기록이 없습니다.",
                                            ),
                                        );
                                    }
                                }
                                Err(e) => {
                                    inv.report
                                        .note(&format!("activity/{doc}"), None, None, None, e)
                                }
                            }
                        }
                        for row in rows.values() {
                            if let Payload::Journal { changes, .. } = &row.event.payload {
                                for h in
                                    changes.iter().flat_map(|c| c.before.iter().chain(&c.after))
                                {
                                    reference(
                                        &inv.kinds,
                                        &mut inv.report,
                                        h,
                                        Kind::Blob,
                                        None,
                                        "journal",
                                    );
                                }
                            }
                        }
                        if stream == Stream::Journal {
                            inv.journals.insert(doc, rows);
                        }
                    }
                    Err(e) => {
                        inv.report
                            .note(&format!("{}/{doc}", stream.dir()), None, None, None, e)
                    }
                }
            }
        }
        Ok(inv)
    }
    /// Runs a full scan on a low-priority worker. Joining is optional for the caller.
    pub fn verify_background(&self) -> Result<std::thread::JoinHandle<Result<Verification>>> {
        let store = self.clone();
        std::thread::Builder::new()
            .name("history-verify".into())
            .spawn(move || {
                folio_package::fsops::lower_thread_priority();
                store.verify()
            })
    }
    pub fn verify(&self) -> Result<Verification> {
        let _lock = self.guard(false)?;
        let mut inv = self.inspect()?;
        self.verify_indexes(&mut inv.report)?;
        Ok(inv.report)
    }
    /// The source returns uncompressed bytes, or None to try other damage. It must not
    /// re-enter this store. Reject mismatched data and never write it to the project.
    pub fn repair(
        &self,
        mut source: impl FnMut(&Hash, Kind) -> Result<Option<Vec<u8>>>,
    ) -> Result<Verification> {
        let _lock = self.guard(true)?;
        let mut attempted = BTreeSet::new();
        let mut repaired = BTreeSet::new();
        loop {
            let mut inv = self.inspect()?;
            let mut changed = false;
            for issue in &inv.report.issues {
                if !matches!(issue.finding, Finding::Corrupt | Finding::Missing) {
                    continue;
                }
                let (Some(h), Some(kind)) = (&issue.object, issue.kind) else {
                    continue;
                };
                if (repaired.contains(h) && self.object(h, kind).is_ok())
                    || !attempted.insert((h.clone(), kind as u8))
                {
                    continue;
                }
                if let Some(b) = source(h, kind)?
                    && Hash::of(&b) == *h
                {
                    match kind {
                        Kind::Version => {
                            version::decode_version(&b)?;
                        }
                        Kind::Tree => {
                            cbor::decode::<Tree>(&b)?.validate()?;
                        }
                        Kind::Blob => {}
                    }
                    self.write_object(h, kind, &b, None)?;
                    repaired.insert(h.clone());
                    changed = true;
                }
            }
            if !changed {
                self.verify_indexes(&mut inv.report)?;
                return Ok(inv.report);
            }
        }
    }
    pub fn rebuild_refs(&self) -> Result<usize> {
        let _lock = self.guard(true)?;
        self.salvage_refs()?;
        let inv = self.inspect()?;
        let mut count = 0;
        for issue in inv
            .report
            .issues
            .iter()
            .filter(|i| i.finding == Finding::Unlisted)
        {
            let h = issue.object.as_ref().unwrap();
            self.append("refs", &issue.location, h)?;
            count += 1;
        }
        Ok(count)
    }
}
fn ref_finding(
    kinds: &BTreeMap<Hash, Kind>,
    report: &Verification,
    h: &Hash,
    kind: Kind,
) -> Option<Finding> {
    match kinds.get(h) {
        Some(k) if *k == kind || kind == Kind::Blob => None,
        Some(_) => Some(Finding::Corrupt),
        None => Some(
            report
                .issues
                .iter()
                .find(|i| i.object.as_ref() == Some(h) && i.location == "objects")
                .map_or(Finding::Missing, |i| i.finding),
        ),
    }
}
fn reference(
    kinds: &BTreeMap<Hash, Kind>,
    report: &mut Verification,
    h: &Hash,
    kind: Kind,
    v: Option<&Hash>,
    location: &str,
) {
    if let Some(f) = ref_finding(kinds, report, h, kind) {
        missing_or_bad(report, h, kind, v, location, f);
    }
}
fn missing_or_bad(
    report: &mut Verification,
    h: &Hash,
    kind: Kind,
    v: Option<&Hash>,
    location: &str,
    f: Finding,
) {
    let e = match f {
        Finding::Missing => Error::new(ErrorKind::NotFound, "기록이 아직 내려받아지지 않았습니다."),
        Finding::NewerFormat => Error::new(ErrorKind::Unsupported, "더 새로운 Folio가 필요합니다."),
        _ => invalid("연결된 기록이 손상되었습니다."),
    };
    report.note(location, Some(h), Some(kind), v, e);
}
