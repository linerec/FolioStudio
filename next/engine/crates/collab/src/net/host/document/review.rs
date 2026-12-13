use super::{Job, SavedPart, field, missing, now};
use crate::{
    model::{
        catalog::Catalog,
        replica,
        thread::{self, KeptObject},
        versions::{Choice, Submission},
    },
    store::blobs::{BlobStore, Digest, verified},
};
use folio_edit::{
    Editor,
    object_index::{Fingerprint, ObjectIndex},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

fn entry<'a>(index: &'a ObjectIndex, object: &str) -> io::Result<&'a Fingerprint> {
    index.entries().find(|r| r.id == object).ok_or_else(missing)
}
fn contents<'a>(editor: &'a Editor, row: &Fingerprint) -> io::Result<&'a str> {
    editor
        .part(&row.part)
        .and_then(|s| s.get(row.bytes.clone()))
        .ok_or_else(missing)
}
fn stored(blobs: &dyn BlobStore, digest: &Digest) -> io::Result<String> {
    String::from_utf8(verified(blobs, digest)?).map_err(io::Error::other)
}

impl Job {
    pub fn is_review(&self) -> bool {
        matches!(
            self.request["cmd"].as_str(),
            Some(
                "collab.conflict.preview" | "collab.conflict.resolve" | "collab.submission.restore"
            )
        )
    }
    pub fn review(
        &self,
        editor: &mut Editor,
        index: &ObjectIndex,
        catalog: &Catalog,
        file: &Path,
        date: &str,
        render: impl Fn(&Editor, &str, &str) -> io::Result<Value>,
        restore: impl FnOnce(&Editor, &Editor, &str, &BTreeSet<String>) -> io::Result<Editor>,
        resources: &crate::model::permission::Resources,
        measure: impl Fn(&Editor) -> io::Result<Catalog>,
        publish: impl FnOnce(&Editor) -> io::Result<()>,
    ) -> io::Result<Value> {
        let mut restore = Some(restore);
        let mut store = self.shared.storage()?;
        store.usable()?;
        if self.device != store.record.state.space.host {
            return Err(missing());
        }
        let blobs = store.journal.blobs()?;
        let mut next = store.record.for_update()?;
        let req = &self.request;
        let before = editor.clone();
        let result = if req["cmd"] == "collab.submission.restore" {
            let key: Digest = serde_json::from_value(req["version"].clone())?;
            let submitted = next
                .state
                .submissions
                .entries
                .get(&key)
                .ok_or_else(missing)?;
            let submission: Submission =
                serde_json::from_slice(&verified(&blobs, &submitted.version)?)?;
            let a = next
                .state
                .space
                .assignments
                .get(&submitted.assignment)
                .filter(|a| a.document == catalog.document)
                .ok_or_else(missing)?;
            let owners = next
                .state
                .space
                .owners
                .get(&a.document)
                .ok_or_else(missing)?;
            if !next
                .state
                .space
                .devices
                .get(&submission.device)
                .is_some_and(|d| d.person == a.person)
                || submission.assignment != submitted.assignment
                || submission.versions.keys().any(|id| {
                    owners.get(id) != Some(&submission.assignment) || !(catalog.visible(id, &a.pages) || catalog.writable(id, &a.pages))
                })
                || owners.iter().any(|(id, owner)| {
                    *owner == submission.assignment && !submission.versions.contains_key(id)
                })
            {
                return Err(io::Error::other(
                    "할당 개체가 변경되어 이 제출 버전을 복원할 수 없습니다.",
                ));
            }
            for (id, target) in &submission.versions {
                let ix = ObjectIndex::new(editor, folio_project::hash::sha256_bytes)
                    .map_err(|e| io::Error::other(e.to_string()))?;
                let row = entry(&ix, id)?;
                let before = Digest::of(contents(editor, row)?.as_bytes());
                if &before != target {
                    replica::replace(editor, row, &before, &stored(&blobs, target)?)
                        .map_err(io::Error::other)?;

                }
            }
            if before.version() != editor.version() {
                next.state
                    .space
                    .assignments
                    .get_mut(&submitted.assignment)
                    .unwrap()
                    .edited_since_submission =
                    next.state.submissions.entries.values().any(|v| {
                        v.assignment == submitted.assignment && v.number > submitted.number
                    });
                next.log(&self.device, "submissionRestored", key.as_str());
            } else {
                return Ok(json!({"version":key,"restored":true}));
            }
            json!({"version":key,"restored":true})
        } else {
            let key: Digest = serde_json::from_value(req["conflict"].clone())?;
            let layout_ledger = !next.state.ledger.conflicts.contains_key(&key);
            let conflict = next
                .state
                .ledger
                .conflicts
                .get(&key)
                .or_else(|| next.state.layout.ledger.conflicts.get(&key))
                .filter(|c| c.document == catalog.document)
                .cloned()
                .ok_or_else(missing)?;
            let row = index.entries().find(|row| row.id == conflict.object);
            let raw = row.map(|r| contents(editor, r)).transpose()?.map(str::to_owned);
            let raw_digest = raw.as_ref().map(|s| Digest::of(s.as_bytes()));
            // 16-23: a kept story's conflict compares the range texts; the host keeps the
            // paragraphs outside the range whatever is chosen.
            let kept = match &raw {
                Some(xml) => KeptObject::find(&next.state.space, &catalog.document, &conflict.assignment, &conflict.object, xml).map_err(io::Error::other)?,
                None => None,
            };
            let shown = match (&kept, &raw) {
                (Some(k), Some(xml)) => Some(k.shown(xml).map_err(io::Error::other)?),
                _ => None,
            };
            let current = shown.as_deref().or(raw.as_deref());
            let to_host = |xml: &str| -> io::Result<String> {
                Ok(match &kept { Some(k) => k.restore(xml).map_err(io::Error::other)?.0, None => xml.to_owned() })
            };
            let digest = current.map(|s| Digest::of(s.as_bytes()));
            if req["cmd"] == "collab.conflict.preview" {
                let incoming = stored(&blobs, &conflict.incoming)?;
                let base = stored(&blobs, &conflict.base)?;
                let mut result = json!({"kind":conflict.kind,"object":conflict.object,"base":base,"host":current,"incoming":incoming});
                if let Ok(comparison) = folio_history::compare_object(&base, current, &incoming) {
                    result["comparison"] = serde_json::to_value(comparison)?;
                }
                if let (Some(r), Some(hash), Some(pages)) =
                    (row, &raw_digest, catalog.objects.get(&conflict.object))
                {
                    let page = if let Some(id) = req.get("page") {
                        let id = id
                            .as_str()
                            .filter(|p| pages.contains(*p))
                            .ok_or_else(missing)?;
                        Some(id)
                    } else {
                        pages.first().map(String::as_str)
                    };
                    if let Some(page) = page {
                        let mut copy = editor.clone();
                        replica::replace(&mut copy, r, hash, &to_host(&incoming)?)
                            .map_err(io::Error::other)?;
                        result["hostPage"] = render(editor, page, &conflict.object)?;
                        result["incomingPage"] = render(&copy, page, &conflict.object)?;
                        if !base.is_empty() {
                            let mut original = editor.clone();
                            if to_host(&base).is_ok_and(|base| replica::replace(&mut original, r, hash, &base).is_ok())
                                && let Ok(page) = render(&original, page, &conflict.object)
                            {
                                result["basePage"] = page;
                            }
                        }
                    }
                }
                return Ok(result);
            }
            let choice: Choice = serde_json::from_value(req["choice"].clone())?;
            if let Some(old) = next.state.decisions.entries.get(&key) {
                return if old.choice == choice {
                    Ok(json!({"decision":old}))
                } else {
                    Err(io::Error::other("이미 다른 버전으로 해결한 충돌입니다."))
                };
            }
            // 16-4: layout commands on a deleted page. The page and the ownership come back from
            // the history version that matches the command's page base; the commands then go
            // through the ordinary layout checks. Everything happens on copies, so a failure
            // changes nothing.
            let mut page_restore = None;
            let mut accepted_range = None;
            let digest = if conflict.layout == Some(true)
                && conflict.kind == crate::model::receive::ConflictKind::DeletedPage
                && matches!(choice, Choice::RestoreAndAccept | Choice::RestoreBase)
            {
                let request: crate::model::layout::Request =
                    serde_json::from_slice(&verified(&blobs, &conflict.incoming)?)?;
                if catalog.pages.contains(&request.page) {
                    return Err(io::Error::other(
                        "페이지가 이미 문서에 있습니다. 호스트 상태를 유지하십시오.",
                    ));
                }
                let space = &next.state.space;
                let intact = space.assignments.get(&conflict.assignment).is_some_and(|a| {
                    a.active()
                        && a.document == catalog.document
                        && a.pages.contains(&request.page)
                        && a.permission == crate::model::space::Permission::Layout
                        && space.devices.get(&conflict.device).is_some_and(|d| {
                            d.allowed && d.person == a.person && space.people.contains_key(&d.person)
                        })
                });
                if choice == Choice::RestoreAndAccept && !intact {
                    return Err(io::Error::other(
                        "할당이 해제되었거나 다른 사람에게 넘어갔거나 참여자가 나가서 제출을 자동으로 적용하지 않습니다. 기준 페이지만 복원하거나 호스트 상태를 유지하십시오.",
                    ));
                }
                let (historic, rows) = layout_source(
                    &store.journal.history,
                    &catalog.document,
                    &request.page,
                    &request.base,
                    &blobs,
                )?;
                let pages: BTreeSet<String> = [request.page.clone()].into();
                let restore = restore.take().ok_or_else(missing)?;
                let mut restored = restore(editor, &historic, request.operation.id(), &pages)?;
                let mut space = next.state.space.clone();
                if intact {
                    let owners = space.owners.entry(catalog.document.clone()).or_default();
                    for id in &rows {
                        owners.insert(id.clone(), conflict.assignment.clone());
                    }
                    let grant = space.granted.entry(conflict.assignment.clone()).or_default();
                    for id in &rows {
                        grant.entry(id.clone()).or_insert_with(|| pages.clone());
                    }
                }
                let mut book: crate::model::layout::LayoutBook =
                    serde_json::from_value(serde_json::to_value(&next.state.layout)?)?;
                if choice == Choice::RestoreAndAccept {
                    let current = measure(&restored)?;
                    let mut writable = store.journal.blobs()?;
                    let receipt = book.receive(
                        &mut space,
                        &conflict.device,
                        &format!("restore-{}", key.as_str()),
                        &request,
                        &mut restored,
                        &current,
                        resources,
                        &mut writable,
                        |staged| measure(staged),
                    )?;
                    if !matches!(receipt, crate::model::receive::Receipt::Accepted(_)) {
                        let operation = match &request.operation {
                            crate::model::layout::Operation::Create { .. } => "Create",
                            crate::model::layout::Operation::Delete { .. } => "Delete",
                            crate::model::layout::Operation::Arrange { .. } => "Arrange",
                        };
                        let object = request.operation.id();
                        let reason = match receipt {
                            crate::model::receive::Receipt::Rejected(reason) => format!("{reason:?}"),
                            _ => "Concurrent".into(),
                        };
                        return Err(io::Error::other(format!(
                            "복원한 페이지에 배치 명령을 적용할 수 없습니다({operation} {object}: {reason}). 아무것도 바꾸지 않았습니다."
                        )));
                    }
                }
                // One undo step for the page and the commands together.
                let names: BTreeSet<_> =
                    editor.parts().keys().chain(restored.parts().keys()).cloned().collect();
                let changes = names
                    .into_iter()
                    .filter_map(|part| {
                        let before = editor.part(&part).map(str::to_owned);
                        let after = restored.part(&part).map(str::to_owned);
                        (before != after)
                            .then_some(folio_edit::ExternalChange::Part { part, before, after })
                    })
                    .collect();
                let mut single = editor.clone();
                single
                    .apply_restore("지워진 페이지 복원", changes, false)
                    .map_err(|e| io::Error::other(e.to_string()))?;
                page_restore = Some((single, space, book));
                conflict.host.clone()
            } else {
                digest
            };
            let decision = next.state.decisions.resolve(
                &next.state.space,
                &self.device,
                if layout_ledger { &next.state.layout.ledger } else { &next.state.ledger },
                &key,
                choice,
                digest.clone(),
                now(),
                &blobs,
                |c, choice, bytes| {
                    if let Some((restored, _, _)) = &page_restore {
                        *editor = restored.clone();
                        return Ok(());
                    }
                    let incoming = std::str::from_utf8(bytes).map_err(io::Error::other)?;
                    match choice {
                        Choice::KeepBoth if kept.is_some() => return Err(missing()),
                        Choice::KeepBoth => {
                            let page = catalog.objects.get(&c.object).and_then(|p| p.first()).ok_or_else(missing)?;
                            let author = next.state.space.devices.get(&c.device).and_then(|d| next.state.space.people.get(&d.person)).ok_or_else(missing)?;
                            crate::model::alternative::hidden_copy(editor, &c.object, digest.as_ref().ok_or_else(missing)?, incoming,
                                page, &format!("충돌 사본 — {} — {}", author.name, date)).map_err(io::Error::other)?;
                        }
                        Choice::RestoreAndAccept if c.layout != Some(true) => {
                            let pages = next.state.space.granted.get(&c.assignment).and_then(|g| g.get(&c.object)).ok_or_else(missing)?;
                            let missing_pages: BTreeSet<_> = pages.difference(&catalog.pages).cloned().collect();
                            let page_conflict = c.kind == crate::model::receive::ConflictKind::DeletedPage;
                            if pages.is_empty() || page_conflict == missing_pages.is_empty() { return Err(missing()); }
                            let historic = historical_source(&store.journal.history, c, &missing_pages)?;
                            let restore = restore.take().ok_or_else(missing)?;
                            let mut restored = restore(editor, &historic, &c.object, &missing_pages)?;
                            let ix = ObjectIndex::new(&restored, folio_project::hash::sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
                            let found = entry(&ix, &c.object)?;
                            replica::replace(&mut restored, found, &c.base, incoming).map_err(io::Error::other)?;
                            *editor = restored;
                        }
                        Choice::AcceptIncoming => {
                            if matches!(kept, Some(KeptObject::Story { .. })) && current.is_some_and(|s| !thread::tracking::preserves(s, incoming)) {
                                return Err(io::Error::other("기존 변경 기록을 유지할 수 없습니다."));
                            }
                            let (host, taken) = match &kept {
                                Some(k) => k.restore(incoming).map_err(io::Error::other)?,
                                None => (incoming.to_owned(), None),
                            };
                            accepted_range = taken;
                            let row = row.ok_or_else(missing)?;
                            let digest = raw_digest.as_ref().ok_or_else(missing)?;
                            if accepted_range.is_some() {
                                replica::replace_as_step(editor, row, digest, &host, super::KEPT_STEP)
                            } else {
                                replica::replace(editor, row, digest, &host)
                            }.map_err(io::Error::other)?;

                        }
                        _ => return Err(missing()),
                    }
                    Ok(())
                },
            )?;
            let result = json!({"decision":decision});
            if let Some(range) = accepted_range {
                let now = thread::story_part(editor, &conflict.object).and_then(|x| thread::Story::parse(x).ok()).map(|s| s.fingerprints()).ok_or_else(missing)?;
                if let Some(t) = next.state.space.kept.get_mut(&catalog.document).and_then(|m| m.get_mut(&conflict.object)) {
                    t.advance(now);
                    if let Some(r) = t.ranges.get_mut(&conflict.assignment) {
                        r.set_sections(range);
                    }
                }
            }
            let page_restored = page_restore.is_some();
            if let Some((_, space, book)) = page_restore {
                next.state.space = space;
                next.state.layout = book;
            }
            if before.version() != editor.version() {
                if let Some(assignment) = next.state.space.assignments.get_mut(&conflict.assignment)
                {
                    assignment.edited_since_submission = true;
                }
            }
            let id = conflict.assignment.clone();
            next.assignment_post(&id, "conflictResolved", req["page"].as_str(), None)?;
            next.log(&self.device, "conflictResolved", key.as_str());
            if page_restored {
                next.log(&self.device, "deletedPageRestored", key.as_str());
            }
            result
        };
        let (kind, name) = if req["cmd"] == "collab.submission.restore" {
            (folio_history::VersionKind::Restore, field(req, "version")?)
        } else {
            (folio_history::VersionKind::Resolve, field(req, "conflict")?)
        };
        super::super::milestone::event(&mut next, &store.journal.history, self.root(), file,
            editor, &catalog.document, kind, name, None)?;
        next.advance(0)?;
        next.stage_history(&store.vault().device(None)?, None)?;
        if before.version() != editor.version() {
            let names: std::collections::BTreeSet<_> = before.parts().keys().chain(editor.parts().keys()).collect();
            let after: Vec<_> = names.into_iter().filter(|name| before.part(name) != editor.part(name))
                .map(|name| (name.clone(), editor.part(name).map(|s| Digest::of(s.as_bytes())))).collect();
            let digest = Digest::of(&serde_json::to_vec(&after)?);
            next.saved_part = Some(SavedPart {
                file: folio_project::paths::relative_to_root(self.root(), file)
                    .map_err(io::Error::other)?
                    .as_str()
                    .into(),
                document: catalog.document.clone(),
                part: String::new(),
                related: after.into_iter().map(|(name, _)| name).collect(),
            });
            // Network entries start at one. A host edit acknowledges no pending entries.
            store.healthy = false;
            store.journal.commit_document(
                &self.device,
                next.revision,
                0,
                &digest,
                &next,
                || publish(editor),
            )?;
        } else {
            store.healthy = false;
            store.journal.save(&self.device, next.revision, &next)?;
        }
        store.install(next)?;
        Ok(result)
    }
}

/// 16-4: the newest history version that still has the page with exactly the objects of the
/// layout command's page base. Returns the version and the objects of that base.
pub(in crate::net::host) fn layout_source(
    store: &folio_history::Store,
    document: &str,
    page: &str,
    base: &Digest,
    blobs: &dyn BlobStore,
) -> io::Result<(Editor, Vec<String>)> {
    let rows: Vec<(String, Digest)> = serde_json::from_slice(&verified(blobs, base)?)?;
    for (_, version) in store.referenced_versions(document)?.into_iter().rev() {
        let parts = store
            .restore(&version)?
            .into_iter()
            .filter(|(name, _)| name.ends_with(".xml"))
            .map(|(name, bytes)| Ok((name, String::from_utf8(bytes).map_err(io::Error::other)?)))
            .collect::<io::Result<_>>()?;
        let old = Editor::new(parts);
        let has_page = old.parts().iter().filter(|(n, _)| n.starts_with("Spreads/")).any(|(_, spread)| {
            folio_edit::xml::Index::scan(spread).is_ok_and(|tree| {
                (0..tree.nodes.len()).any(|i| {
                    tree.local(spread, i) == "Page" && tree.value(spread, i, "Self").as_deref() == Some(page)
                })
            })
        });
        if !has_page {
            continue;
        }
        let ix = ObjectIndex::new(&old, folio_project::hash::sha256_bytes)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let found: BTreeMap<&str, &str> =
            ix.entries().map(|r| (r.id.as_str(), r.sha256.as_str())).collect();
        if rows.iter().all(|(id, hash)| found.get(id.as_str()) == Some(&hash.as_str())) {
            return Ok((old, rows.into_iter().map(|(id, _)| id).collect()));
        }
    }
    Err(io::Error::other(
        "제출의 기준이 된 페이지 버전을 기록에서 찾을 수 없습니다. 호스트 상태를 유지하십시오.",
    ))
}

pub(in crate::net::host) fn historical_source(store: &folio_history::Store, conflict: &crate::model::receive::Conflict, pages: &BTreeSet<String>) -> io::Result<Editor> {
    for (_, version) in store.referenced_versions(&conflict.document)?.into_iter().rev() {
        let parts = store.restore(&version)?.into_iter().filter(|(name, _)| name.ends_with(".xml"))
            .map(|(name, bytes)| Ok((name, String::from_utf8(bytes).map_err(io::Error::other)?))).collect::<io::Result<_>>()?;
        let old = Editor::new(parts);
        let ix = ObjectIndex::new(&old, folio_project::hash::sha256_bytes).map_err(|e| io::Error::other(e.to_string()))?;
        if !ix.entries().any(|r| r.id == conflict.object && r.sha256 == conflict.base.as_str()) { continue; }
        if !pages.is_empty() {
            let mut found = BTreeSet::new();
            for (_, spread) in old.parts().iter().filter(|(n, _)| n.starts_with("Spreads/")) {
                let tree = folio_edit::xml::Index::scan(spread).map_err(io::Error::other)?;
                for i in 0..tree.nodes.len() {
                    if tree.local(spread, i) == "Page"
                        && let Some(id) = tree.value(spread, i, "Self")
                    { found.insert(id); }
                }
            }
            if !pages.is_subset(&found) { continue; }
        }
        return Ok(old);
    }
    Err(io::Error::other("이 개체의 원래 위치를 확인할 수 있는 문서 버전이 없습니다."))
}
