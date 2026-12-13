use super::{
    field, hex_bytes, missing, now,
    state::{Storage, random},
};
use crate::model::{
    catalog::Catalog,
    space::{Assignment, Event, Lock, Person, Phase},
    thread::Kept,
};
use folio_collab_proto::login::enrollment_key;
use serde_json::{Value, json};
use std::{collections::BTreeSet, io, net::SocketAddr};

fn label(v: &Value, k: &str, max: usize, default: &str) -> io::Result<String> {
    let s = match v.get(k) {
        Some(v) => v.as_str().ok_or_else(missing)?,
        None => default,
    };
    if s.len() > max || s.chars().any(char::is_control) {
        return Err(io::Error::other("입력한 정보를 확인하십시오."));
    }
    Ok(s.to_owned())
}
fn pages(v: &Value, k: &str) -> io::Result<BTreeSet<String>> {
    Ok(serde_json::from_value(v[k].clone())?)
}
/// 16-23: the paragraph ranges a kept-thread assignment of `selected` takes: for each story
/// threaded across them and other pages, the paragraphs whose first characters the host's
/// composition sets in the selected pages' frames (`ThreadFlow::range`).
fn kept_rows(c: &Catalog, selected: &BTreeSet<String>) -> Result<Vec<(String, Kept, Vec<String>)>, &'static str> {
    let mut rows = Vec::new();
    for (story, flow) in &c.flows {
        let at: Vec<usize> = (0..flow.frames.len()).filter(|&i| flow.frames[i].page.as_ref().is_some_and(|p| selected.contains(p))).collect();
        if at.is_empty() || at.len() == flow.frames.len() {
            continue;
        }
        if flow.unsupported {
            return Err("unsupportedStory");
        }
        let sections = flow.sections(&at);
        let overflow = flow.section_overflow(&sections, &at);
        rows.push((story.clone(), Kept {
            start: sections[0].start,
            end: sections[0].end,
            following: sections[1..].to_vec(),
            frames: at.iter().map(|&i| flow.frames[i].frame.clone()).collect(),
            overflow,
            before: at[0] > 0,
            after: at[at.len() - 1] + 1 < flow.frames.len(),
        }, flow.fingerprints.clone()));
    }
    Ok(rows)
}
/// The host's message for a kept-thread assignment that cannot be made.
fn kept_error(e: &str) -> &'static str {
    match e {
        // engine_messages.tsv: collab.keptUnsupported, collab.keptSplit, collab.keptOverlap
        "unsupportedStory" => "이 텍스트에는 문단 단위로 나눌 수 없는 내용이 있어 연결을 유지한 채 할당할 수 없습니다.",
        "keptThreadSplit" => "할당하지 않은 페이지를 사이에 두고 이어지는 텍스트는 연결을 유지한 채 할당할 수 없습니다.",
        "keptThreadOverlap" => "이 텍스트의 같은 문단이 이미 다른 할당에 있습니다.",
        _ => "문서의 할당 범위와 텍스트 연결을 다시 확인하십시오.",
    }
}

fn revise_member(v: &Value, p: &Person) -> io::Result<Person> {
    let name = label(v, "name", 192, &p.name)?;
    if name.trim().is_empty() {
        return Err(io::Error::other("참여자 이름을 입력하십시오."));
    }
    Ok(Person {
        name,
        color: label(v, "color", 32, &p.color)?,
        note: label(v, "note", 2048, &p.note)?,
    })
}

pub(super) fn run(
    s: &mut Storage,
    addr: SocketAddr,
    cmd: &str,
    v: &Value,
    catalog: Option<&Catalog>,
    root:&std::path::Path, source:Option<(&std::path::Path,&folio_edit::Editor)>,
    close_release: Option<&super::CloseRelease>,
) -> io::Result<Value> {
    let actor = s.record.state.space.host.clone();
    let stage = |record: &mut super::state::Record, journal: &crate::store::journal::Journal, kind, name: &str| {
        if let Some((file, editor)) = source {
            let doc = &catalog.ok_or_else(missing)?.document;
            super::milestone::event(record, &journal.history, root, file, editor, doc, kind, name, close_release)?;
        }
        Ok::<(), io::Error>(())
    };
    use folio_history::VersionKind;
    if cmd == "collab.space.create" && source.is_some() {
        s.update_journal(|r,j| {
            if v["reopen"] == true {
                let id = r.state.space.id.clone();
                r.log(&actor, "spaceReopened", &id);
            }
            stage(r,j,VersionKind::Start,"")
        })?;
    }
    let state = &s.record.state;
    match cmd {
        "collab.host.exportKey" => super::transfer::export(s, root, v),
        "collab.status" | "collab.space.create" | "collab.space.open" | "collab.host.importKey" => Ok(
            json!({"space":state.space.id,"region":s.record.region,"hostFingerprint":actor,"address":addr,"revision":s.record.revision,"members":state.space.people,"devices":state.space.devices,"ownership":state.space.owners,"locks":state.space.locks}),
        ),
        "collab.assignmentPreview" => {
            let catalog = catalog.ok_or_else(missing)?;
            let selected = pages(v, "pages")?;
            if !selected.is_subset(&catalog.pages) { return Err(missing()); }
            let selected_pages = selected.clone();
            let boundaries: Vec<_> = catalog.boundaries.iter().filter(|b|
                b.pages.iter().any(|p| selected.contains(p)) && b.pages.iter().any(|p| !selected.contains(p))).collect();
            let links: Vec<_> = catalog.threads.iter().filter(|t| t.crosses(&selected)).collect();
            let mut connected = selected;
            let mut can_include = true;
            loop {
                let count = connected.len();
                for link in &catalog.threads {
                    let ends = [&link.from, &link.to];
                    if ends.iter().any(|p| p.as_ref().is_some_and(|id| connected.contains(id))) {
                        for page in ends {
                            if let Some(id) = page { connected.insert(id.clone()); } else { can_include = false; }
                        }
                    }
                }
                if count == connected.len() { break; }
            }
            let (kept, keep_reason) = match kept_rows(catalog, &selected_pages).and_then(|rows| state.space.fit_kept(&catalog.document, rows)) {
                Ok(rows) => (rows.into_iter().map(|(story, k, _)| json!({"story":story,"start":k.start,"end":k.end,"sections":k.sections(),"frames":k.frames})).collect(), Value::Null),
                // A code: the screen words it (`keepReasonText`); `collab.assign` errors carry the sentence.
                Err(e) => (Vec::new(), json!(e)),
            };
            Ok(json!({"document": catalog.document, "boundaries": boundaries,
                "links":links, "connectedPages":connected, "canInclude":can_include,
                "canKeep": !links.is_empty() && keep_reason.is_null(), "kept": kept, "keepReason": keep_reason}))
        }
        "collab.assignments" => {
            let mut out = json!(state.space.assignments);
            for (story, thread) in state.space.kept.values().flatten() {
                for (key, k) in &thread.ranges {
                    if let Some(row) = out.get_mut(key) {
                        let list = row.as_object_mut().ok_or_else(missing)?.entry("keptThreads").or_insert_with(|| json!([]));
                        list.as_array_mut().ok_or_else(missing)?.push(json!({"story":story,"start":k.start,"end":k.end,"sections":k.sections(),"frames":k.frames,"overflow":k.overflow}));
                    }
                }
            }
            Ok(out)
        }
        "collab.activity" => Ok(json!(state.activity)),
        "collab.submissions" => Ok(json!(state.submissions.entries)),
        "collab.conflict.list" => {
            use crate::model::versions::Choice;
            let mut conflicts = serde_json::Map::new();
            // Layout commands keep their conflicts in the layout book.
            for (id, conflict) in state.ledger.conflicts.iter().chain(&state.layout.ledger.conflicts) {
                if state.decisions.entries.contains_key(id) { continue; }
                let mut row = serde_json::to_value(conflict)?;
                // Older checkpoints predate the layout flag. Their request blobs begin with JSON.
                let xml = match conflict.layout {
                    Some(layout) => !layout,
                    None => crate::store::blobs::verified(&s.journal.blobs()?, &conflict.incoming)
                        .is_ok_and(|b| b.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<')),
                };
                // 16-4: a layout command on a deleted page can bring the page back. It applies the
                // command only while the assignment, its page and its participant are unchanged.
                let page_layout = !xml && conflict.kind == crate::model::receive::ConflictKind::DeletedPage;
                let intact = state.space.assignments.get(&conflict.assignment).is_some_and(|a| {
                    a.active()
                        && a.permission == crate::model::space::Permission::Layout
                        && state.space.devices.get(&conflict.device).is_some_and(|d| {
                            d.allowed && d.person == a.person && state.space.people.contains_key(&d.person)
                        })
                });
                // 16-23: a kept story's range is kept or taken; no copies of a range.
                let kept = state.space.kept.get(&conflict.document).and_then(|m| m.get(&conflict.object))
                    .is_some_and(|t| t.ranges.contains_key(&conflict.assignment));
                if kept { row["keptThread"] = json!(true); }
                row["choices"] = json!([Choice::KeepHost, Choice::AcceptIncoming, Choice::KeepBoth, Choice::RestoreAndAccept, Choice::RestoreBase].into_iter()
                    .filter(|choice| choice.permitted(&conflict.kind) && match choice {
                        Choice::KeepHost => true,
                        Choice::KeepBoth if kept => false,
                        Choice::RestoreAndAccept if page_layout => intact,
                        Choice::RestoreBase => page_layout,
                        _ => xml,
                    })
                    .collect::<Vec<_>>());
                if page_layout && !intact {
                    row["held"] = json!("assignmentChanged");
                }
                conflicts.insert(id.as_str().to_owned(), row);
            }
            Ok(Value::Object(conflicts))
        }
        "collab.space.close" => {
            let result = s.update_journal(|r,j| {
            if r.closed { return Ok(json!({"closed":true})); }
            stage(r,j,VersionKind::Close,"")?;
            r.closed = true;
            r.log(&actor, "spaceClosed", "");
            Ok(json!({"closed":true}))
            })?;
            super::cleanup::schedule(&s.record,&s.journal)?;
            Ok(result)
        },
        "collab.member.add" => {
            let id = random::<16>()?;
            let person = folio_project::util::hex(&id);
            let member = revise_member(v, &Person::default())?;
            let key = enrollment_key(field(v, "password")?.as_bytes(), &s.record.space, &id)?;
            let ticket = random()?;
            s.vault().save_invitation(&id, &key, &ticket)?;
            let digest = hex_bytes(&folio_project::hash::sha256_bytes(&ticket))?;
            s.update(|r| {
                r.state.space.people.insert(person.clone(), member);
                r.tickets.insert(person.clone(), Some(digest));
                r.state.rooms.insert(
                    person.clone(),
                    crate::model::chat::Room::create(
                        &actor,
                        &r.state.space,
                        [person.clone()].into(),
                    )?,
                );
                r.log(&actor, "memberAdded", &person);
                Ok(json!({"person":person}))
            })
        }
        "collab.member.update"
        | "collab.member.remove"
        | "collab.member.resetPassword"
        | "collab.invite.create" => {
            let person = field(v, "person")?;
            let id = hex_bytes(person)?;
            let member = state.space.people.get(person).ok_or_else(missing)?;
            match cmd {
                "collab.member.update" => {
                    let changed = revise_member(v, member)?;
                    s.update(|r| {
                        r.state.space.people.insert(person.into(), changed);
                        r.log(&actor, "memberUpdated", person);
                        Ok(json!({}))
                    })
                }
                "collab.member.remove" => {
                    let result = s.update(|r| {
                        r.state.space.people.remove(person);
                        r.tickets.insert(person.into(), None);
                        for d in r
                            .state
                            .space
                            .devices
                            .values_mut()
                            .filter(|d| d.person == person)
                        {
                            d.allowed = false
                        }
                        let keys: Vec<_> = r
                            .state
                            .space
                            .assignments
                            .iter()
                            .filter(|(_, a)| a.person == person && a.active())
                            .map(|(k, _)| k.clone())
                            .collect();
                        for k in keys {
                            r.state
                                .space
                                .transition(&k, Event::Revoke)
                                .map_err(io::Error::other)?;
                        }
                        r.log(&actor, "memberRemoved", person);
                        Ok(json!({}))
                    })?;
                    s.vault().revoke_invitation(&id)?;
                    Ok(result)
                }
                "collab.member.resetPassword" => {
                    let key =
                        enrollment_key(field(v, "password")?.as_bytes(), &s.record.space, &id)?;
                    let ticket = random()?;
                    s.vault().save_invitation(&id, &key, &ticket)?;
                    let digest = hex_bytes(&folio_project::hash::sha256_bytes(&ticket))?;
                    s.update(|r| {
                        r.tickets.insert(person.into(), Some(digest));
                        for d in r
                            .state
                            .space
                            .devices
                            .values_mut()
                            .filter(|d| d.person == person)
                        {
                            d.allowed = false
                        }
                        r.log(&actor, "passwordReset", person);
                        Ok(json!({}))
                    })
                }
                _ => {
                    let (_, ticket) = s.vault().load_invitation(&id)?;
                    let package: Value = serde_json::from_str(include_str!("../../../../../../app/package.json"))?;
                    Ok(
                        json!({"url":format!("folio://{addr}/s/{}",state.space.id),"space":state.space.id,"appVersion":package["version"],"spaceBytes":folio_project::util::hex(&s.record.space),"person":person,"region":s.record.region,"direct":addr,"ticket":folio_project::util::hex(&ticket),"hostFingerprint":actor,"hostExchange":folio_project::util::hex(&s.vault().device(None)?.pin().exchange()),"hostSigning":folio_project::util::hex(&s.vault().device(None)?.pin().signing())}),
                    )
                }
            }
        }
        "collab.device.remove" => {
            let id = field(v, "device")?;
            s.update(|r| {
                r.state
                    .space
                    .devices
                    .get_mut(id)
                    .ok_or_else(missing)?
                    .allowed = false;
                r.log(&actor, "deviceRemoved", id);
                Ok(json!({}))
            })
        }
        "collab.assign" => {
            let c = catalog.ok_or_else(missing)?;
            let selected = pages(v, "pages")?;
            let keep = v["keepThreads"] == true;
            if (v["completeThreads"] == true || keep) && v["expectedDocument"] != c.document
                || v["completeThreads"] == true && !keep && c.threads.iter().any(|t| t.crosses(&selected)) {
                return Err(io::Error::other("문서의 할당 범위와 텍스트 연결을 다시 확인하십시오."));
            }
            let kept = if keep { kept_rows(c, &selected).map_err(io::Error::other)? } else { Vec::new() };
            let assignment = Assignment {
                person: field(v, "person")?.into(),
                document: c.document.clone(),
                pages: selected,
                reference_pages: if v.get("referencePages").is_some() {
                    pages(v, "referencePages")?
                } else {
                    BTreeSet::new()
                },
                permission: serde_json::from_value(v["permission"].clone())?,
                deadline: serde_json::from_value(v["deadline"].clone())?,
                phase: Phase::Ready,
                edited_since_submission: false,
            };
            let id = folio_project::util::hex(&random::<16>()?);
            s.update_journal(|r,j| {
                stage(r,j,VersionKind::Assignment,&id)?;
                r.state
                    .space
                    .assign(&id, assignment, c)
                    .map_err(io::Error::other)?;
                r.state.space.keep_threads(&id, kept.clone()).map_err(|e| io::Error::other(kept_error(e)))?;
                r.assignment_post(&id,"assigned",None,None)?;
                r.log(&actor, "assigned", &id);
                Ok(json!({"assignment":id}))
            })
        }
        "collab.reassign" => {
            let c = catalog.ok_or_else(missing)?;
            let id = field(v, "assignment")?;
            let person = field(v, "person")?;
            let next = folio_project::util::hex(&random::<16>()?);
            s.update_journal(|r,j| {
                stage(r,j,VersionKind::Assignment,&next)?;
                let mut a = r
                    .state
                    .space
                    .assignments
                    .get(id)
                    .ok_or_else(missing)?
                    .clone();
                if !a.active() || a.person == person {
                    return Err(missing());
                }
                r.state
                    .space
                    .transition(id, Event::Revoke)
                    .map_err(io::Error::other)?;
                a.person = person.into();
                a.phase = Phase::Ready;
                a.edited_since_submission = false;
                r.state
                    .space
                    .assign(&next, a, c)
                    .map_err(io::Error::other)?;
                r.state.space.move_kept(id, &next);
                r.assignment_post(id,"collab.withdraw",None,None)?;
                r.assignment_post(&next,"assigned",None,None)?;
                r.log(&actor, "reassigned", id);
                Ok(json!({"assignment":next}))
            })
        }
        "collab.withdraw" | "collab.review.requestChanges" | "collab.review.finish" => {
            let id = field(v, "assignment")?;
            s.update(|r| {
                r.state
                    .space
                    .transition(
                        id,
                        if cmd == "collab.withdraw" {
                            Event::Revoke
                        } else if cmd == "collab.review.finish" {
                            Event::Finish
                        } else {
                            Event::RequestChanges
                        },
                    )
                    .map_err(io::Error::other)?;
                r.assignment_post(id, cmd, v["page"].as_str(), v["note"].as_str())?;
                r.log(&actor, cmd, id);
                Ok(json!({}))
            })
        }
        "collab.lock" | "collab.unlock" => {
            let enable = cmd == "collab.lock";
            let locks = match field(v, "scope")? {
                "assignment" => {
                    let id = field(v, "assignment")?;
                    if !state.space.assignments.contains_key(id) {
                        return Err(missing());
                    }
                    vec![Lock::Assignment(id.into())]
                }
                scope @ ("pages" | "objects") => {
                    let c = catalog.ok_or_else(missing)?;
                    let ids = pages(v, scope)?;
                    if ids.is_empty() {
                        return Err(missing());
                    }
                    ids.into_iter()
                        .map(|id| {
                            if scope == "pages" && c.pages.contains(&id) {
                                Ok(Lock::Page {
                                    document: c.document.clone(),
                                    page: id,
                                })
                            } else if scope == "objects" && c.objects.contains_key(&id) {
                                Ok(Lock::Object {
                                    document: c.document.clone(),
                                    id,
                                })
                            } else {
                                Err(missing())
                            }
                        })
                        .collect::<io::Result<Vec<_>>>()?
                }
                _ => return Err(missing()),
            };
            let keys = s.vault().device(None)?;
            s.update_journal(|r, journal| {
                use crate::store::blobs::BlobStore;
                let revision = r.revision.checked_add(1).ok_or_else(missing)?;
                let mut notices = std::collections::BTreeMap::new();
                let mut subjects = Vec::new();
                let mut approved=None;
                let mut document=None;
                for lock in locks {
                    if enable == r.state.space.locks.contains(&lock) { continue; }
                    let mut submission = None;
                    if let Lock::Assignment(id) = &lock {
                        let phase = r.state.space.assignments.get(id).ok_or_else(missing)?.phase;
                        if phase == Phase::Submitted && enable {
                            r.state.space.transition(id, Event::Approve).map_err(io::Error::other)?;
                            r.log(&actor, "approved", id);
                            submission = r.state.submissions.entries.values().filter(|s| s.assignment == *id)
                                .max_by_key(|s| s.number).map(|s| &s.version).cloned();
                            if submission.is_none() { return Err(missing()); }
                        } else if phase == Phase::Locked && !enable {
                            r.state.space.transition(id, Event::Unlock).map_err(io::Error::other)?;
                        }
                    }
                    let doc=match &lock {
                        Lock::Assignment(key)=>&r.state.space.assignments.get(key).ok_or_else(missing)?.document,
                        Lock::Page{document,..}|Lock::Object{document,..}=>document,
                    };
                    document=Some(doc.clone());
                    if submission.is_some() && let Lock::Assignment(id)=&lock {
                        approved=r.state.submissions.entries.iter().filter(|(_,s)|s.assignment==*id)
                            .max_by_key(|(_,s)|s.number).map(|(k,_)|k.clone());
                    }
                    let event = if submission.is_some() {"approved"} else if enable {"locked"} else {"unlocked"};
                    for (id, a) in &r.state.space.assignments {
                        let page = match &lock {
                            Lock::Assignment(key) if key == id => a.pages.first(),
                            Lock::Page{document,page} if a.active() && &a.document==document && a.pages.contains(page) => Some(page),
                            Lock::Object{document,id} if a.active() && &a.document==document => catalog.and_then(|c|c.objects.get(id)).and_then(|pages|pages.intersection(&a.pages).next()),
                            _ => None
                        };
                        if let Some(page)=page { notices.entry(id.clone()).or_insert((event,page.clone())); }
                    }
                    subjects.push((lock.clone(), submission));
                    r.state.lock(&actor, now(), lock, enable)?;
                }
                for (id,(event,page)) in notices { r.assignment_post(&id,event,Some(&page),None)?; }
                if subjects.is_empty() { return Ok(json!({"changed":false})); }
                let message = serde_json::to_vec(&("FolioStudio/lock/v1",&r.state.space.id,&actor,revision,enable,&subjects))?;
                let signature = keys.sign(&message);
                let mut blobs = journal.blobs()?;
                let key = blobs.put(&serde_json::to_vec(&(message, signature.as_slice()))?)?;
                use folio_history::VersionKind;
                let kind=if approved.is_some(){VersionKind::Approve}else if enable{VersionKind::Lock}else{VersionKind::Unlock};
                super::milestone::lock(r,&journal.history,&keys,root,source,&document.ok_or_else(missing)?,kind,key.as_str(),approved.as_ref().map(|v|v.as_str()))?;
                r.lock_versions.insert(revision, key.clone());
                Ok(json!({"changed":true,"version":key}))
            })
        }
        _ => Err(missing()),
    }
}
