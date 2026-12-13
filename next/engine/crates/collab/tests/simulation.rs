use folio_collab::{
    model::{
        catalog::Catalog,
        permission::Resources,
        receive::{Change, HostView, Ledger, Receipt},
        recovery::{CopySource, Observation, Revision, observe, recover},
        replica::{Update, visible_versions},
        space::{Assignment, Event, Lock, Permission, Person, Phase, Space},
        versions::{Choice, Decisions},
    },
    store::blobs::{BlobStore, Digest, MemoryBlobs, verified},
};
use folio_edit::{Editor, object_index::ObjectIndex};
use std::collections::{BTreeMap, BTreeSet};
fn story(id: &str, text: u64) -> String {
    format!(
        r#"<Story Self="{id}"><ParagraphStyleRange><CharacterStyleRange><Content>{text:016x}</Content></CharacterStyleRange></ParagraphStyleRange></Story>"#
    )
}
fn name(i: usize) -> String {
    format!("s{i}")
}
struct Random(u64);

#[test]
fn host_undo_and_incoming_edit_in_both_queue_orders() {
    let object = "s0";
    let part = "Stories/Story_s0.xml";
    for undo_first in [false, true] {
        let mut h = Host::new(1);
        let original = story(object, 0);
        let host_edit = story(object, 1);
        let peer_edit = story(object, 2);
        let mut editor = Editor::new([(part.into(), original.clone())].into());
        editor.apply_restore("host edit", vec![folio_edit::ExternalChange::Part {
            part: part.into(), before: Some(original.clone()), after: Some(host_edit.clone())
        }], false).unwrap();
        let base = h.blobs.put(host_edit.as_bytes()).unwrap();
        h.issued.get_mut(object).unwrap().insert(base.clone());
        if undo_first {
            assert!(editor.undo().is_some());
        } else {
            h.heads.insert(object.into(), base.clone());
        }
        let request = Change {
            document: "doc".into(), assignment: object.into(), object: object.into(),
            base: base.clone(), xml: peer_edit.clone(),
        };
        let result = h.deliver("0-0", "change", &request, |xml| {
            let index = ObjectIndex::new(&editor, folio_project::hash::sha256_bytes).unwrap();
            let row = index.entries().find(|r| r.id == object).unwrap();
            folio_collab::model::replica::replace(&mut editor, row, &base, xml).unwrap();
        });
        if undo_first {
            let Receipt::Pending { conflict } = result else { panic!("missing conflict") };
            let row = &h.ledger.conflicts[&conflict];
            assert_eq!(verified(&h.blobs, &row.incoming).unwrap(), peer_edit.as_bytes());
            assert_eq!(editor.part(part), Some(original.as_str()));
        } else {
            assert!(matches!(result, Receipt::Accepted(_)));
            assert_eq!(editor.history_boundary().undo, 1);
            assert!(editor.undo().is_none());
            assert_eq!(editor.part(part), Some(peer_edit.as_str()));
        }
    }
}
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 ^ (self.0 >> 33)
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() >> 16) as usize % n
    }
}
struct Host {
    space: Space,
    catalog: Catalog,
    resources: Resources,
    ledger: Ledger,
    blobs: MemoryBlobs,
    heads: BTreeMap<String, Digest>,
    issued: BTreeMap<String, BTreeSet<Digest>>,
}
impl Host {
    fn new(n: usize) -> Self {
        let mut space = Space::default();
        space.id = "space".into();
        space.host = "host".into();
        let mut catalog = Catalog {
            document: "doc".into(),
            ..Default::default()
        };
        let mut blobs = MemoryBlobs::default();
        let mut heads = BTreeMap::new();
        let mut issued = BTreeMap::new();
        for i in 0..n {
            let id = name(i);
            let h = blobs.put(story(&id, 0).as_bytes()).unwrap();
            catalog.pages.insert(id.clone());
            catalog.objects.insert(id.clone(), [id.clone()].into());
            heads.insert(id.clone(), h.clone());
            issued.insert(id, [h].into());
        }
        for i in 0..n {
            let id = name(i);
            space.people.insert(id.clone(), Person::default());
            for k in 0..2 {
                space
                    .register_device(
                        &format!("{i}-{k}"),
                        &id,
                        "device".into(),
                        "test".into(),
                        0,
                        true,
                    )
                    .unwrap();
            }
            space
                .assign(
                    &id,
                    Assignment {
                        person: id.clone(),
                        document: "doc".into(),
                        pages: [id.clone()].into(),
                        reference_pages: Default::default(),
                        permission: Permission::Text,
                        deadline: None,
                        phase: Phase::Ready,
                        edited_since_submission: false,
                    },
                    &catalog,
                )
                .unwrap();
        }
        Self {
            space,
            catalog,
            resources: Default::default(),
            ledger: Default::default(),
            blobs,
            heads,
            issued,
        }
    }
    fn deliver(
        &mut self,
        device: &str,
        ticket: &str,
        c: &Change,
        mut apply: impl FnMut(&str),
    ) -> Receipt {
        let before = self.heads[&c.object].clone();
        let r = self
            .ledger
            .receive(
                device,
                ticket,
                c,
                HostView {
                    review_overlap: false,
                    space: &mut self.space,
                    catalog: &self.catalog,
                    resources: &self.resources,
                    issued: &self.issued[&c.object],
                    current: Some(before.clone()),
                },
                &mut self.blobs,
                |_| true,
                |s| {
                    apply(s);
                    Ok(())
                },
            )
            .unwrap();
        if let Receipt::Accepted(h) = &r {
            self.heads.insert(c.object.clone(), h.clone());
            self.issued.get_mut(&c.object).unwrap().insert(h.clone());
        }
        r
    }
}
fn simulate(seed: u64) {
    let mut rand = Random(seed);
    let mut h = Host::new(3);
    let mut peers: Vec<_> = (0..6)
        .map(|idx| {
            let id = name(idx / 2);
            let editor = Editor::new([(format!("Stories/{id}.xml"), story(&id, 0))].into());
            let mut p = folio_collab::store::participant::Participant::default();
            p.replica.base.insert(id.clone(), h.heads[&id].clone());
            (editor, p)
        })
        .collect();
    let mut pending = vec![];
    let mut wire = vec![];
    let mut receipts = BTreeMap::new();
    let mut outcomes = 0usize;
    let asset = h.blobs.put(b"asset").unwrap();
    let mut participant = MemoryBlobs::default();
    participant.put(b"asset").unwrap();
    let mut mailbox = MemoryBlobs::default();
    mailbox.put(b"asset").unwrap();
    let mut asset_on_host = Some(b"asset".to_vec());
    let mut offline = [false; 6];
    for step in 0..32 {
        let idx = rand.pick(6);
        let own = idx / 2;
        let id = name(own);
        match rand.pick(11) {
            0 => {
                offline[idx] = !offline[idx];
            }
            1 => {
                let lock = Lock::Page {
                    document: "doc".into(),
                    page: id,
                };
                if !h.space.locks.remove(&lock) {
                    h.space.locks.insert(lock);
                }
            }
            2 => {
                let change = story(&id, rand.next());
                let digest = h.blobs.put(change.as_bytes()).unwrap();
                h.heads.insert(id.clone(), digest.clone());
                h.issued.get_mut(&id).unwrap().insert(digest);
            }
            3 if step > 16 && h.space.assignments[&id].active() => {
                h.space.transition(&id, Event::Revoke).unwrap();
            }
            4 => {
                wire.clear();
                mailbox = MemoryBlobs::default();
            }
            5 => {
                asset_on_host = if rand.pick(2) == 0 {
                    None
                } else {
                    Some(b"changed".to_vec())
                };
            }
            _ => {
                let target = if rand.pick(6) == 0 {
                    name((own + 1) % 3)
                } else {
                    id.clone()
                };
                let (ed, peer) = &mut peers[idx];
                let c = Change {
                    document: "doc".into(),
                    assignment: id,
                    object: target.clone(),
                    base: peer
                        .replica
                        .base
                        .get(&target)
                        .cloned()
                        .unwrap_or_else(|| Digest::of(b"unissued")),
                    xml: story(&target, rand.next()),
                };
                let n = pending.len();
                if target == c.assignment {
                    let index = ObjectIndex::new(ed, folio_project::hash::sha256_bytes).unwrap();
                    let row = index.entries().next().unwrap();
                    let current = Digest::try_from(row.sha256.clone()).unwrap();
                    folio_collab::model::replica::replace(ed, row, &current, &c.xml).unwrap();
                }
                peer.queue(&n.to_string(), c.clone()).unwrap();
                pending.push((format!("{own}-{}", idx % 2), c));
                wire.push(n);
                if rand.pick(2) == 0 {
                    wire.push(n);
                }
            }
        }
        if !wire.is_empty() && rand.pick(3) != 0 {
            let i = rand.pick(wire.len());
            let n = wire.swap_remove(i);
            let (device, c) = &pending[n];
            let (person, slot) = device.split_once('-').unwrap();
            if !offline[person.parse::<usize>().unwrap() * 2 + slot.parse::<usize>().unwrap()] {
                let owner = h.space.owners["doc"].get(&c.object) == Some(&c.assignment);
                let permitted = owner
                    && !h.space.locked(
                        &c.assignment,
                        "doc",
                        &c.object,
                        &h.catalog.objects[&c.object],
                    );
                let result = h.deliver(device, &n.to_string(), c, |_| {
                    assert!(permitted, "seed {seed}");
                    outcomes += 1;
                });
                if let Some(prior) = receipts.insert(n, result.clone()) {
                    assert_eq!(prior, result);
                }
            }
        }
    }
    // Each device retains its sends across mailbox loss until the host has acknowledged them.
    let mut cases = vec![];
    for (n, (dev, c)) in pending.iter().enumerate() {
        let allowed = h.space.owners["doc"].get(&c.object) == Some(&c.assignment)
            && !h.space.locked(
                &c.assignment,
                "doc",
                &c.object,
                &h.catalog.objects[&c.object],
            );
        let r = h.deliver(dev, &n.to_string(), c, |_| {
            assert!(allowed);
            outcomes += 1;
        });
        if let Some(old) = receipts.get(&n) {
            assert_eq!(&r, old);
        }
        let snapshot = h.heads.clone();
        assert_eq!(
            h.deliver(dev, &n.to_string(), c, |_| panic!("duplicated edit")),
            r
        );
        assert_eq!(h.heads, snapshot);
        if let Receipt::Pending { conflict } = &r {
            assert_eq!(
                verified(&h.blobs, &h.ledger.conflicts[conflict].incoming).unwrap(),
                c.xml.as_bytes()
            );
            cases.push(conflict.clone());
        }
        let (person, device) = dev.split_once('-').unwrap();
        let peer =
            &mut peers[person.parse::<usize>().unwrap() * 2 + device.parse::<usize>().unwrap()].1;
        let ack = peer.confirm(&n.to_string(), &Digest::of(c.xml.as_bytes()), &r);
        assert_eq!(ack, !matches!(r, Receipt::Rejected(_)));
        receipts.insert(n, r);
    }
    assert_eq!(pending.len(), h.ledger.receipts.len());
    assert_eq!(
        outcomes,
        receipts
            .values()
            .filter(|r| matches!(r, Receipt::Accepted(_)))
            .count()
    );
    let mut decisions = Decisions::default();
    for id in cases {
        let obj = &h.ledger.conflicts[&id].object;
        decisions
            .resolve(
                &h.space,
                "host",
                &h.ledger,
                &id,
                Choice::KeepHost,
                Some(h.heads[obj].clone()),
                42,
                &h.blobs,
                |_, _, _| panic!(),
            )
            .unwrap();
    }
    assert_eq!(decisions.entries.len(), h.ledger.conflicts.len());
    // Reconnect both devices with the host-authorized scope and apply the actual R1 path.
    for (i, (ed, peer)) in peers.iter_mut().enumerate() {
        let id = name(i / 2);
        let visible = visible_versions(&h.space, &id, &h.catalog, &h.heads);
        assert!(
            peer.pending().all(|(n, _)| matches!(
                receipts[&n.parse::<usize>().unwrap()],
                Receipt::Rejected(_)
            ))
        );
        let replica = &mut peer.replica;
        for (k, new) in &visible {
            assert_eq!(k, &id);
            let old = replica.base[k].clone();
            let ix = ObjectIndex::new(ed, folio_project::hash::sha256_bytes).unwrap();
            let row = ix.entries().find(|r| &r.id == k).unwrap();
            let xml = String::from_utf8(verified(&h.blobs, new).unwrap()).unwrap();
            let local = Digest::try_from(row.sha256.clone()).unwrap();
            let reviewed = h.ledger.conflicts.iter().any(|(cid, c)| {
                c.incoming == local && c.object == *k && decisions.entries.contains_key(cid)
            });
            if reviewed && replica.waiting.contains(k) {
                assert_eq!(
                    replica.decided(ed, row, &local, &xml).unwrap(),
                    Update::Applied
                );
            } else {
                assert!(matches!(
                    replica.incoming(ed, row, &old, &xml).unwrap(),
                    Update::Applied | Update::Unchanged
                ));
            }
            assert_eq!(ed.part(&row.part), Some(xml.as_str()));
        }
        assert!(visible.iter().all(|(k, v)| replica.base.get(k) == Some(v)));
    }
    if observe(&asset, asset_on_host.as_deref()) != Observation::Intact {
        let (_, bytes) = recover(
            &asset,
            &[
                (CopySource::Participant, &participant),
                (CopySource::Mailbox, &mailbox),
                (CopySource::History, &h.blobs),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(bytes, b"asset");
    }
    let seen = Revision {
        sequence: 32,
        version: asset,
    };
    let restored = Revision {
        sequence: rand.pick(32) as u64,
        version: Digest::of(b"old"),
    };
    assert!(restored.regressed_from(&seen));
}
#[test]
fn deterministic_transport() {
    for seed in 0..2048 {
        simulate(seed);
    }
}
#[test]
#[ignore = "extended deterministic run"]
fn extended_transport() {
    for seed in 2048..100_000 {
        simulate(seed);
    }
}

#[test]
#[ignore = "release latency measurement"]
fn metrics() {
    use folio_collab::model::replica::{differences, replace};
    use std::time::Instant;
    // Ten small edited stories and 990 larger, untouched stories share the
    // same live editor. Include incremental R3 refresh after each R1 edit.
    let mut h = Host::new(10);
    let mut parts = BTreeMap::new();
    for i in 0..1000 {
        let id = name(i);
        let mut xml = story(&id, 0);
        if i >= 10 {
            xml = xml.replace("</Content>", &("x".repeat(67_500) + "</Content>"));
        }
        parts.insert(format!("Stories/{id}.xml"), xml);
    }
    let bytes: usize = parts.values().map(String::len).sum();
    let mut ed = Editor::new(parts);
    let mut ix = ObjectIndex::new(&ed, folio_project::hash::sha256_bytes).unwrap();
    let mut compare = vec![];
    let mut receive = vec![];
    let all: BTreeMap<_, _> = ix
        .entries()
        .map(|r| (r.id.clone(), Digest::try_from(r.sha256.clone()).unwrap()))
        .collect();
    let mut remote = all.clone();
    for (i, h) in remote.values_mut().enumerate() {
        if i % 4 == 0 {
            *h = Digest::of(b"previous");
        }
    }
    for n in 1..=31 {
        let begin = Instant::now();
        let diff = differences(&all, &remote);
        assert_eq!(std::hint::black_box(diff).len(), 250);
        compare.push(begin.elapsed().as_secs_f64() * 1000.);
        let begin = Instant::now();
        for i in 0..10 {
            let id = name(i);
            let c = Change {
                document: "doc".into(),
                object: id.clone(),
                assignment: id.clone(),
                base: h.heads[&id].clone(),
                xml: story(&id, n),
            };
            let receipt = h.deliver(&format!("{i}-0"), &n.to_string(), &c, |xml| {
                let row = ix.entries().find(|r| r.id == id).unwrap();
                let outcome = replace(&mut ed, row, &c.base, xml).unwrap();
                ix.refresh(&ed, &outcome).unwrap();
            });
            assert!(matches!(receipt, Receipt::Accepted(_)));
        }
        receive.push(begin.elapsed().as_secs_f64() * 1000.);
    }
    receive.sort_by(f64::total_cmp);
    compare.sort_by(f64::total_cmp);
    println!(
        "bytes={bytes}, n=31; receive 10 median={:.3}ms p95={:.3}ms; compare 1000 median={:.3}ms p95={:.3}ms",
        receive[15], receive[29], compare[15], compare[29]
    );
}
