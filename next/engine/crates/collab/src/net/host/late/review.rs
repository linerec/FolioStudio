use super::*;
use crate::{
    model::{catalog::Catalog, permission::Resources, working_copy},
    net::commands::Service,
};
use folio_edit::{Editor, object_index::ObjectIndex};
use folio_project::format::Reference;
use std::collections::BTreeSet;

impl Service {
    /// Called on the document queue so the comparison, recheck and publication
    /// all see the same live editor. No relay or live host is needed.
    pub fn review_archive(
        &self,
        root: &Path,
        settings: &Path,
        req: &Value,
        editor: &Editor,
        index: &ObjectIndex,
        catalog: &Catalog,
        resources: &Resources,
        references: &[Reference],
        read_only: bool,
        date: &str,
        render: impl Fn(&Editor, &str, &str, &[Reference]) -> io::Result<Value>,
        restore: impl Fn(&Editor, &Editor, &str, &BTreeSet<String>) -> io::Result<Editor>,
        measure: impl Fn(&Editor) -> io::Result<Catalog>,
        publish: impl FnOnce(&Editor, &[Reference]) -> io::Result<()>,
    ) -> io::Result<Value> {
        let list = req["cmd"] == "collab.archive.list";
        let apply = req["cmd"] == "collab.archive.apply";
        if apply && read_only {
            return Err(io::Error::other("읽기 전용 프로젝트입니다."));
        }
        let (record, journal) = state::closed_space(root, settings, field(req, "space")?)?;
        let keys = host_keys(&*self.secrets, root, &record)?;
        let space = &record.state.space;
        let mut rows = Vec::new();
        for edit in journal.late_entries()? {
            let (device, request) = document::inbox_identity(&edit);
            let key = Digest::of(&serde_json::to_vec(&(&space.id, device, request))?);
            if !list && req["change"] != key.as_str() {
                continue;
            }
            let (_, grant, id) = late_assets::target(&edit);
            let person = space
                .devices
                .get(device)
                .and_then(|d| space.people.get(&d.person))
                .ok_or_else(missing)?;
            let assignment = space.assignments.get(grant).ok_or_else(missing)?;
            let pages = match &edit {
                InboxEntry::Object(_) => space
                    .granted
                    .get(grant)
                    .and_then(|g| g.get(id))
                    .cloned()
                    .unwrap_or_default(),
                InboxEntry::Layout(m) => [m.layout.page.clone()].into(),
            };
            let mut item = json!({"change":key,"sender":person.name,"document":assignment.document,"pages":pages,
                "object":id,"type":assignment.permission,"canApply":false,"choices":[],"kind":"Unavailable"});
            let (n, last) = decision::previous(&journal, &key, editor)?;
            let mut files = Vec::new();
            let mut reason = "signature";
            let checked = (|| {
                let (entry, wire, time) = proof::read(&journal, &key)?;
                item["time"] = json!(time);
                let (signed, original) = verified(&keys, &record, &entry, &wire)?;
                if signed != key || serde_json::to_vec(&original)? != serde_json::to_vec(&edit)? {
                    return Err(missing());
                }
                reason = "document";
                if catalog.document != assignment.document {
                    return Err(missing());
                }
                let mut local = resources.clone();
                for reference in late_assets::references(&edit) {
                    // A previous undo can leave the new reference registered.
                    // Its saved id must still name the same signed content.
                    if local.assets.contains_key(&reference)
                        && !journal
                            .late_dir("proofs")?
                            .join(proof::key(device, grant, id, &reference)?.as_str())
                            .try_exists()?
                    {
                        continue;
                    }
                    reason = "waitingForAsset";
                    let asset = proof::Asset::check(&keys, &record, &journal, &edit, &reference)?;
                    if local
                        .assets
                        .insert(reference, asset.hash().clone())
                        .is_some_and(|old| old != *asset.hash())
                    {
                        reason = "validation";
                        return Err(missing());
                    }
                    files.push(asset);
                }
                reason = "validation";
                proposal::stage(
                    &record, &journal, &edit, editor, index, catalog, &local, &files, &measure,
                    &restore,
                )
            })();
            if let Some(last) = last {
                item["decision"] = json!(last.choice);
                item["kind"] = json!("Decided");
                if apply {
                    return Ok(json!({"decision":last.choice,"duplicate":true}));
                }
                if list {
                    rows.push(item);
                    continue;
                }
            }
            let mut p = match checked {
                Ok(p) => p,
                Err(_) if list => {
                    item["reason"] = json!(reason);
                    rows.push(item);
                    continue;
                }
                Err(_) => {
                    return Err(io::Error::other(match reason {
                        "waitingForAsset" => "자산을 기다리는 중입니다.",
                        "document" => "변경을 적용할 문서를 여십시오.",
                        "signature" => "변경의 서명을 확인할 수 없습니다.",
                        _ => "할당 범위 또는 변경 내용을 확인할 수 없습니다.",
                    }));
                }
            };
            let page = match req.get("page") {
                Some(v) => Some(
                    v.as_str()
                        .filter(|s| pages.contains(*s))
                        .ok_or_else(missing)?,
                ),
                None => pages.first().map(String::as_str),
            };
            let token = Digest::of(&serde_json::to_vec(&(
                &key,
                n,
                &p.host,
                p.kind,
                &catalog.document,
                editor.version(),
            ))?);
            let mut choices = vec!["KeepHost", "AcceptIncoming"];
            if p.both.is_some() && page.is_some() && p.kind != "Locked" {
                choices.push("KeepBoth")
            }
            if read_only {
                item["reason"] = json!("readOnly");
                choices.clear()
            }
            item["kind"] = json!(p.kind);
            item["choices"] = json!(choices);
            item["canApply"] = json!(!read_only);
            if list {
                rows.push(item);
                continue;
            }
            if !apply {
                item["token"] = json!(token);
                item["base"] = json!(p.base);
                item["host"] = json!(p.host);
                item["incoming"] = json!(p.incoming);
                if let Ok(compare) =
                    folio_history::compare_object(&p.base, p.host.as_deref(), &p.incoming)
                {
                    item["comparison"] = json!(compare);
                }
                if let Some(page) = page {
                    let refs = files
                        .iter()
                        .map(|file| file.preview(root))
                        .collect::<io::Result<Vec<_>>>()?;
                    let show = |ed: &Editor| render(ed, page, id, &refs).ok();
                    item["hostPage"] = json!(show(editor));
                    item["incomingPage"] = json!(show(&p.candidate));
                    item["basePage"] = json!(p.original.as_ref().and_then(show));
                }
                return Ok(item);
            }
            if req["token"] != token.as_str() {
                return Err(io::Error::other(
                    "문서가 변경되었습니다. 다시 비교하십시오.",
                ));
            }
            let choice = field(req, "choice")?;
            if !choices.contains(&choice) {
                return Err(missing());
            }
            if choice == "KeepBoth" {
                let (digest, text) = p.both.ok_or_else(missing)?;
                p.candidate = editor.clone();
                crate::model::alternative::hidden_copy(
                    &mut p.candidate,
                    id,
                    &digest,
                    &text,
                    page.ok_or_else(missing)?,
                    &format!("충돌 사본 — {} — {}", person.name, date),
                )
                .map_err(io::Error::other)?;
            }
            let mut added = Vec::new();
            if choice != "KeepHost" {
                let replaced = p.host.as_deref().and_then(working_copy::first_reference);
                for file in files {
                    added.push(file.publish(root, references, replaced.as_deref())?);
                }
            }
            let copy = decision::record(&journal, &key, n, choice, editor, &p.candidate)?;
            if let Some(copy) = &copy {
                publish(copy, &added)?;
            }
            return Ok(json!({"decision":choice,"changed":copy.is_some(),"duplicate":false}));
        }
        if !list {
            return Err(missing());
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row["time"].as_u64()));
        Ok(json!({"changes":rows}))
    }
}
