//! Stage on a disposable copy of the final grants. Checks and placement
//! calculation run through the same receivers as live participant edits.
use super::*;
use crate::{
    model::{
        catalog::Catalog,
        permission::Resources,
        receive::{ConflictKind, HostView, Ledger, Receipt},
        replica,
        space::Permission,
        thread::{self, KeptObject},
        working_copy,
    },
    store::blobs::{BlobStore, MemoryBlobs, verified as blob},
};
use folio_edit::{Editor, object_index::ObjectIndex};
use std::collections::BTreeSet;

pub(super) struct Proposal {
    pub candidate: Editor,
    pub original: Option<Editor>,
    pub kind: &'static str,
    pub base: String,
    pub host: Option<String>,
    pub incoming: String,
    pub both: Option<(Digest, String)>,
}

// Inspection should never publish proposed XML to the project's history.
struct Scratch<'a> {
    old: &'a dyn BlobStore,
    files: &'a [proof::Asset],
    staged: MemoryBlobs,
}
impl BlobStore for Scratch<'_> {
    fn get(&self, key: &Digest) -> io::Result<Vec<u8>> {
        self.staged.get(key).or_else(|_| self.old.get(key))
    }
    fn put(&mut self, bytes: &[u8]) -> io::Result<Digest> {
        self.staged.put(bytes)
    }
    fn contains_verified(&self, key: &Digest) -> bool {
        self.files.iter().any(|f| f.hash() == key)
            || self.staged.contains_verified(key)
            || self.old.contains_verified(key)
    }
}

pub(super) fn stage(
    record: &state::Record,
    journal: &Journal,
    edit: &InboxEntry,
    editor: &Editor,
    index: &ObjectIndex,
    catalog: &Catalog,
    resources: &Resources,
    files: &[proof::Asset],
    measure: &impl Fn(&Editor) -> io::Result<Catalog>,
    restore: &impl Fn(&Editor, &Editor, &str, &BTreeSet<String>) -> io::Result<Editor>,
) -> io::Result<Proposal> {
    let mut space = record.state.space.clone();
    let mut candidate = editor.clone();
    let old = journal.blobs()?;
    let mut blobs = Scratch {
        old: &old,
        files,
        staged: MemoryBlobs::default(),
    };
    let (device, assignment, id) = late_assets::target(edit);
    let grant = space.assignments.get(assignment).ok_or_else(missing)?;
    if grant.document != catalog.document {
        return Err(missing());
    }
    let pages = grant.pages.clone();
    let layout = grant.permission == Permission::Layout;
    match edit {
        InboxEntry::Object(m) => {
            let mut rows = index.entries().filter(|row| row.id == id);
            let row = rows.next();
            if rows.next().is_some() {
                return Err(missing());
            }
            let raw = row.and_then(|r| editor.part(&r.part)?.get(r.bytes.clone()));
            let kept = raw
                .map(|xml| KeptObject::find(&space, &catalog.document, assignment, id, xml))
                .transpose()
                .map_err(io::Error::other)?
                .flatten();
            let unstripped = match (&kept, raw) {
                (Some(k), Some(xml)) => Some(k.shown(xml).map_err(io::Error::other)?),
                _ => raw.map(str::to_owned),
            };
            let host = unstripped
                .as_deref()
                .map(working_copy::shown_object)
                .transpose()?;
            let current = host.as_ref().map(|s| blobs.put(s.as_bytes())).transpose()?;
            let mut ledger = Ledger::default();
            let mut prepared = None;
            let stage_object = |replacement: &str| -> io::Result<(Editor, String)> {
                let xml = unstripped.as_deref().ok_or_else(missing)?;
                let complete = working_copy::restore_stripped(xml, replacement);
                if matches!(kept, Some(KeptObject::Story { .. }))
                    && !thread::tracking::preserves(xml, &complete)
                {
                    return Err(missing());
                }
                let text = match &kept {
                    Some(k) => k.restore(&complete).map_err(io::Error::other)?.0,
                    None => complete,
                };
                let mut copy = editor.clone();
                replica::replace(
                    &mut copy,
                    row.ok_or_else(missing)?,
                    &Digest::of(raw.ok_or_else(missing)?.as_bytes()),
                    &text,
                )
                .map_err(io::Error::other)?;
                Ok((copy, text))
            };
            let receipt = ledger.receive(
                device,
                &m.request,
                &m.change,
                HostView {
                    space: &mut space,
                    issued: &[m.change.base.clone()].into(),
                    catalog,
                    resources,
                    current: current.clone(),
                    review_overlap: true,
                },
                &mut blobs,
                |xml| {
                    prepared = stage_object(xml).ok();
                    prepared.as_ref().is_some_and(|(copy, _)| {
                        !layout
                            || matches!(kept, Some(KeptObject::Story { .. }))
                            || measure(copy).is_ok_and(|c| c.writable(id, &pages))
                    })
                },
                |_| Err(missing()),
            )?;
            let mut both = None;
            let kind = match receipt {
                Receipt::Pending { conflict } => {
                    let c = &ledger.conflicts[&conflict];
                    match c.kind {
                        ConflictKind::DeletedPage | ConflictKind::DeletedObject => {
                            let missing_pages = space.granted[assignment][id]
                                .difference(&catalog.pages)
                                .cloned()
                                .collect();
                            let source = document::review::historical_source(
                                &journal.history,
                                c,
                                &missing_pages,
                            )?;
                            candidate = restore(editor, &source, id, &missing_pages)?;
                            let ix =
                                ObjectIndex::new(&candidate, folio_project::hash::sha256_bytes)
                                    .map_err(|e| io::Error::other(e.to_string()))?;
                            let r = ix.entries().find(|r| r.id == id).ok_or_else(missing)?;
                            replica::replace(&mut candidate, r, &c.base, &m.change.xml)
                                .map_err(io::Error::other)?;
                            if layout && !measure(&candidate)?.writable(id, &pages) {
                                return Err(missing());
                            }
                            if c.kind == ConflictKind::DeletedPage {
                                "DeletedPage"
                            } else {
                                "DeletedObject"
                            }
                        }
                        ConflictKind::Concurrent | ConflictKind::Locked => {
                            let (copy, text) = match prepared {
                                Some(p) => p,
                                None => stage_object(&m.change.xml)?,
                            };
                            candidate = copy;
                            if kept.is_none() {
                                both =
                                    Some((Digest::of(raw.ok_or_else(missing)?.as_bytes()), text));
                            }
                            if c.kind == ConflictKind::Locked {
                                "Locked"
                            } else if current.as_ref() == Some(&c.base) {
                                "Ready"
                            } else {
                                "Concurrent"
                            }
                        }
                        _ => return Err(missing()),
                    }
                }
                Receipt::Already(_) => "Already",
                _ => return Err(missing()),
            };
            let base =
                String::from_utf8(blob(&blobs, &m.change.base)?).map_err(io::Error::other)?;
            let original = stage_object(&base).ok().map(|p| p.0);
            Ok(Proposal {
                candidate,
                original,
                kind,
                base,
                host,
                incoming: m.change.xml.clone(),
                both,
            })
        }
        InboxEntry::Layout(m) => {
            let mut book = record.for_update()?.state.layout;
            let mut req = m.layout.clone();
            let mut kind = "Ready";
            let receipt = book.receive(
                &mut space,
                device,
                &m.request,
                &req,
                &mut candidate,
                catalog,
                resources,
                &mut blobs,
                measure,
            )?;
            if let Receipt::Pending { conflict } = receipt {
                let c = &book.ledger.conflicts[&conflict];
                match c.kind {
                    ConflictKind::DeletedPage | ConflictKind::DeletedObject => {
                        let (source, _) = document::review::layout_source(
                            &journal.history,
                            &catalog.document,
                            &req.page,
                            &req.base,
                            &blobs,
                        )?;
                        let lost = if c.kind == ConflictKind::DeletedPage {
                            kind = "DeletedPage";
                            [req.page.clone()].into()
                        } else {
                            kind = "DeletedObject";
                            BTreeSet::new()
                        };
                        candidate = restore(editor, &source, id, &lost)?;
                    }
                    ConflictKind::Concurrent => kind = "Concurrent",
                    _ => return Err(missing()),
                }
                let measured = measure(&candidate)?;
                req.base = book.issue(
                    &space, device, assignment, &req.page, &candidate, &measured, &mut blobs,
                )?;
                book.ledger = Ledger::default();
                if !matches!(
                    book.receive(
                        &mut space,
                        device,
                        &m.request,
                        &req,
                        &mut candidate,
                        &measured,
                        resources,
                        &mut blobs,
                        measure
                    )?,
                    Receipt::Accepted(_)
                ) {
                    return Err(missing());
                }
            } else if !matches!(receipt, Receipt::Accepted(_)) {
                return Err(missing());
            }
            let contents = |ed: &Editor| -> Option<String> {
                let ix = ObjectIndex::new(ed, folio_project::hash::sha256_bytes).ok()?;
                let row = ix.entries().find(|r| r.id == id)?;
                Some(ed.part(&row.part)?.get(row.bytes.clone())?.to_owned())
            };
            let host = contents(editor);
            let incoming = contents(&candidate).unwrap_or_default();
            let original = document::review::layout_source(
                &journal.history,
                &catalog.document,
                &req.page,
                &m.layout.base,
                &blobs,
            )
            .ok()
            .map(|v| v.0);
            let base = original.as_ref().and_then(contents).unwrap_or_default();
            Ok(Proposal {
                candidate,
                original,
                kind,
                base,
                host,
                incoming,
                both: None,
            })
        }
    }
}
