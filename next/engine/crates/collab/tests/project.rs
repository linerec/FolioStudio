use folio_collab::{
    model::{
        catalog::Catalog,
        chat::{Action, Entry, Reference, Room, Target},
        space::{Assignment, Permission, Person, Phase, Space},
        working_copy,
    },
    store::{
        blobs::{BlobStore, Digest, MemoryBlobs},
        journal::{Journal, Source},
    },
};
use folio_edit::Editor;
use folio_project::{format, manifest};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

fn artifacts() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../artifacts/collab-c3-20261023")
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = artifacts().join(folio_project::util::uuid_v4());
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn fixture(document: String) -> (Space, Catalog) {
    let mut s = Space::default();
    s.id = "room-a".into();
    s.host = "host".into();
    s.people.insert("p".into(), Person::default());
    let c = Catalog {
        areas: Default::default(),
        threads: Vec::new(),
        boundaries: Vec::new(),
        flows: Default::default(),
        document: document.clone(),
        pages: ["p1".into(), "p2".into()].into(),
        objects: [
            ("item17".into(), ["p1".into()].into()),
            ("story16".into(), ["p1".into()].into()),
            ("hidden".into(), ["p2".into()].into()),
        ]
        .into(),
    };
    s.assign(
        "a",
        Assignment {
            person: "p".into(),
            document,
            pages: ["p1".into()].into(),
            reference_pages: Default::default(),
            permission: Permission::Text,
            deadline: None,
            phase: Phase::Ready,
            edited_since_submission: false,
        },
        &c,
    )
    .unwrap();
    (s, c)
}

#[test]
#[ignore = "T9 reconnect timing"]
fn reconnect_compares_one_thousand_visible_objects() {
    use folio_collab::model::replica::{differences, visible_versions, Fingerprints};
    use std::time::Instant;

    let (space, mut catalog) = fixture("edition".into());
    let mut heads = Fingerprints::new();
    let mut known = Fingerprints::new();
    for index in 0..1100 {
        let id = format!("object-{index:04}");
        let page = if index < 1000 { "p1" } else { "p2" };
        catalog.objects.insert(id.clone(), [page.into()].into());
        let head = Digest::of(id.as_bytes());
        if index % 10 != 0 {
            known.insert(id.clone(), head.clone());
        }
        heads.insert(id, head);
    }
    let mut samples = Vec::new();
    for _ in 0..9 {
        let start = Instant::now();
        let visible = visible_versions(&space, "p", &catalog, &heads);
        let missing = differences(&visible, &known);
        samples.push(start.elapsed());
        assert_eq!(visible.len(), 1000);
        assert_eq!(missing.len(), 100);
        assert!(missing.keys().all(|id| id.as_str() < "object-1000"));
    }
    samples.sort();
    println!("reconnect visible=1000 hidden=100 changed=100 median={:?} max={:?}", samples[4], samples[8]);
}

#[test]
fn regular_folio_preserves_blank_pages_and_omits_private_stories() {
    let source = artifacts().join("../../samples/riverbend-letters/november.folio");
    let (m, names) = format::read_manifest(&source).unwrap();
    let mut parts = BTreeMap::new();
    for n in names.iter().filter(|n| n.ends_with(".xml")) {
        parts.insert(
            n.to_owned(),
            String::from_utf8(format::read_part(&source, n).unwrap().unwrap()).unwrap(),
        );
    }
    let mut editor = Editor::new(parts.clone());
    let ix = folio_edit::object_index::ObjectIndex::new(&editor, folio_project::hash::sha256_bytes)
        .unwrap();
    let row = ix.entries().find(|r| r.id == "story16").unwrap();
    let before = &parts[&row.part][row.bytes.clone()];
    let incoming = before.replacen("<Content>", "<Content>incoming alternative ", 1);
    assert_ne!(before, incoming);
    folio_collab::model::alternative::hidden_copy(
        &mut editor,
        "story16",
        &Digest::of(before.as_bytes()),
        &incoming,
        "p1",
        "Alternative",
    )
    .unwrap();
    assert_eq!(editor.part(&row.part), Some(before));
    assert!(
        editor
            .parts()
            .values()
            .any(|s| s.contains("incoming alternative "))
    );
    let design = editor.part("designmap.xml").unwrap();
    let index = folio_edit::xml::Index::scan(design).unwrap();
    let layer = (0..index.nodes.len())
        .find(|&i| index.attr(design, i, "Name") == Some("Alternative"))
        .unwrap();
    assert_eq!(index.attr(design, layer, "Visible"), Some("false"));
    assert_eq!(index.attr(design, layer, "Printable"), Some("false"));
    editor.undo().unwrap();
    assert_eq!(editor.parts(), &parts);
    let (s, c) = fixture(m.id);
    let tmp = Temp::new();
    let dest = tmp.0.join("publication");
    let hashes = working_copy::create(
        &source,
        &dest,
        &Editor::new(parts),
        &s,
        "p",
        &c,
        &MemoryBlobs::default(),
    )
    .unwrap();
    let (copy, _) = format::read_manifest(&dest.join("document.folio")).unwrap();
    let transferred: std::collections::BTreeSet<_> = copy.references.iter().filter_map(|r| {
        let path = r.path.as_ref()?;
        assert_eq!(r.kind, format::RefKind::Font);
        let file = path.to_native(&dest);
        assert!(folio_project::import::shareable_font(&file));
        Some(Digest::try_from(folio_project::hash::sha256_file(&file).unwrap().0).unwrap())
    }).collect();
    assert_eq!(hashes, transferred);
    let mut storage = folio_collab::store::participant::ParticipantStore::open(&dest).unwrap();
    let mut participant = storage.load().unwrap();
    assert_eq!(participant.replica.base.len(), 2);
    let key = participant.replica.base["story16"].clone();
    let base = folio_collab::store::blobs::verified(&storage, &key).unwrap();
    assert!(String::from_utf8(base).unwrap().contains("story16"));
    let projection = working_copy::projection(&editor, &s, "p", &c).unwrap();
    let mut peer_editor = Editor::new(projection.parts.clone());
    let mut next = working_copy::projection(&editor, &s, "p", &c).unwrap();
    let story_part = row.part.clone();
    let change_text =
        |xml: &str, label: &str| xml.replacen("<Content>", &format!("<Content>{label} "), 1);
    let next_xml = change_text(&next.parts[&story_part], "host");
    next.parts.insert(story_part.clone(), next_xml.clone());
    let mut local = projection.parts.clone();
    local.insert(
        story_part.clone(),
        change_text(&local[&story_part], "local"),
    );
    let mut competing = Editor::new(local.clone());
    let mut sync = storage.load().unwrap().replica;
    assert_eq!(
        next.apply(&mut competing, &mut sync).unwrap(),
        [story_part.clone()].into()
    );
    assert_eq!(competing.parts(), &local);
    assert!(next.apply(&mut peer_editor, &mut sync).unwrap().is_empty());
    assert_eq!(peer_editor.part(&story_part), Some(next_xml.as_str()));
    assert_ne!(sync.base["story16"], key);
    assert!(next.apply(&mut peer_editor, &mut sync).unwrap().is_empty());
    let xml = "<Story Self=\"story16\"/>".to_string();
    let sent = Digest::of(xml.as_bytes());
    participant
        .queue(
            "one",
            folio_collab::model::receive::Change {
                document: "doc".into(),
                assignment: "a".into(),
                object: "story16".into(),
                base: key,
                xml,
            },
        )
        .unwrap();
    storage.save(&participant).unwrap();
    let mut reopened = storage.load().unwrap();
    assert_eq!(reopened.pending().count(), 1);
    let ack = folio_collab::model::receive::Receipt::Accepted(sent.clone());
    assert!(!reopened.confirm("one", &Digest::of(b"wrong"), &ack));
    assert!(reopened.confirm("one", &sent, &ack));
    assert_eq!(reopened.pending().count(), 0);
    assert!(
        manifest::load(&dest)
            .unwrap()
            .file
            .extra
            .contains_key("collab")
    );
    let path = dest.join("document.folio");
    let (m, parts) = format::read_manifest(&path).unwrap();
    assert!(m.references.iter().all(|r| r.kind == format::RefKind::Font));
    assert!(m.source.is_none());
    assert_eq!(
        parts.iter().filter(|s| s.starts_with("Stories/")).count(),
        1
    );
    let mut pages = 0;
    for name in parts.iter().filter(|n| n.starts_with("Spreads/")) {
        let xml = String::from_utf8(format::read_part(&path, name).unwrap().unwrap()).unwrap();
        pages += xml.matches("<Page ").count();
        if name.ends_with("spread0.xml") {
            assert!(xml.contains("item17"));
            assert!(!xml.contains("item20"));
        } else {
            assert!(!xml.contains("<TextFrame"));
            assert!(!xml.contains("<Rectangle"));
            assert!(xml.contains("AppliedMaster=\"n\""));
        }
    }
    assert_eq!(pages, 20);
    if let Some(export) = std::env::var_os("FOLIO_CHECK_COPY") {
        let export = PathBuf::from(export);
        fs::create_dir_all(&export).unwrap();
        for name in ["document.folio", "folio.project"] {
            fs::copy(dest.join(name), export.join(name)).unwrap();
        }
    }
}

#[test]
fn checkpoint_failure_preserves_inbox_and_fallback_verifies_checksums() {
    let t = Temp::new();
    let project = t.0.join("project");
    fs::create_dir(&project).unwrap();
    manifest::create(&project, "journal").unwrap();
    let mut j = Journal::open(&project, &t.0.join("profile"), "s").unwrap();
    j.enqueue(1, &"first").unwrap();
    j.enqueue(1, &"first").unwrap();
    assert!(j.enqueue(1, &"other").is_err());
    assert!(
        j.checkpoint("h", 1, &1, || Err(io::Error::other("save failed")))
            .is_err()
    );
    let mut rows = vec![];
    j.replay(|seq, v: String| {
        rows.push((seq, v));
        Ok(())
    })
    .unwrap();
    assert_eq!(rows, vec![(1, "first".into())]);
    j.checkpoint("h", 1, &1, || Ok(())).unwrap();
    j.replay::<String>(|_, _| panic!()).unwrap();
    j.checkpoint("h", 2, &2, || Ok(())).unwrap();
    let root = project.join(".folio/collab/s");
    fs::write(root.join("state.json"), b"corrupt").unwrap();
    assert_eq!(j.load::<usize>().unwrap(), (1, Source::Previous));
    fs::write(root.join("state.json.prev"), b"corrupt").unwrap();
    assert_eq!(j.load::<usize>().unwrap(), (2, Source::Backup));
}
#[test]
fn chat_checks_current_visibility_and_replays_durable_events() {
    let (mut s, c) = fixture("doc".into());
    let mut blobs = MemoryBlobs::default();

    let t = Temp::new();
    let project = t.0.join("project");
    fs::create_dir(&project).unwrap();
    manifest::create(&project, "chat").unwrap();
    let mut j = Journal::open(&project, &t.0.join("profile"), "s").unwrap();
    let members = ["p".into()].into();
    let mut room = Room::create("host", &s, members).unwrap();
    let mut replay = Room::create("host", &s, room.members.clone()).unwrap();
    let mut capture = |page: &str| {
        room.capture(
            "doc".into(),
            page.into(),
            Target::Area,
            [0., 0., 1., 1.],
            Digest::of(b"part"),
            folio_render::Raster {
                width: 2,
                height: 2,
                rgba: vec![120; 16],
                stats: Default::default(),
            },
            &mut blobs,
        )
        .unwrap()
    };
    let public = capture("p1");
    let private = capture("p2");
    let post = |reference: &Reference| Action::Post {
        text: "review".into(),
        references: vec![reference.clone()],
        system: false,
    };
    let mut send = |r: &mut Room, who: &str, action| {
        r.submit(who, 10, action, &s, &c, &blobs, |event| {
            j.append_chat("r", event.seq, event)
        })
    };
    assert!(send(&mut room, "host", post(&private)).is_err());
    let mut altered = public.clone();
    altered.bounds[3] = 32.;
    assert!(send(&mut room, "p", post(&altered)).is_err());
    let id = send(&mut room, "host", post(&public)).unwrap();
    assert_eq!(room.unread("p", &s, &c), 1);
    assert!(
        send(
            &mut room,
            "p",
            Action::Edit {
                post: id,
                text: "bad".into()
            }
        )
        .is_err()
    );
    for a in [
        Action::Pin {
            post: id,
            value: true,
        },
        Action::Resolve {
            post: id,
            value: true,
        },
        Action::Read(id),
    ] {
        send(&mut room, "p", a).unwrap();
    }
    send(
        &mut room,
        "host",
        Action::Edit {
            post: id,
            text: "proof".into(),
        },
    )
    .unwrap();
    assert!(
        room.share_image("p", &s, 11, "proof".into(), &private, true, &blobs, |_| Ok(
            ()
        ))
        .is_err()
    );
    assert!(
        room.share_image(
            "host",
            &s,
            11,
            "proof".into(),
            &private,
            false,
            &blobs,
            |_| Ok(())
        )
        .is_err()
    );
    let shared = room
        .share_image("host", &s, 11, "crop".into(), &private, true, &blobs, |e| {
            j.append_chat("r", e.seq, e)
        })
        .unwrap();
    for event in j.read_chat::<Entry>("r").unwrap() {
        replay.fold(event).unwrap();
    }
    assert_eq!(replay.unread("p", &s, &c), 1);
    let p = replay.posts("p", &s, &c).next().unwrap().1;
    assert!(p.pinned && p.resolved && p.edited);
    s.transition("a", folio_collab::model::space::Event::Revoke)
        .unwrap();
    let visible: Vec<_> = room.posts("p", &s, &c).collect();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].0, &shared);
    assert!(visible[0].1.references.is_empty());
    assert_eq!(visible[0].1.image.as_ref(), Some(&private.thumbnail));
}

#[test]
fn native_layout_operations_update_story_registration_atomically() {
    use folio_collab::model::{
        layout::{LayoutBook, Operation, Request},
        receive::Receipt,
    };
    let source = artifacts().join("../../next/oracle/fixtures/basic-create.idml");
    let names = [
        "designmap.xml",
        "Resources/Preferences.xml",
        "Resources/Styles.xml",
        "Resources/Graphic.xml",
        "Spreads/Spread_uf4.xml",
        "Spreads/Spread_u10d.xml",
        "Stories/Story_u12f.xml",
        "Stories/Story_u119.xml",
    ];
    let mut ed = Editor::new(
        names
            .into_iter()
            .map(|n| {
                (
                    n.to_owned(),
                    String::from_utf8(format::read_part(&source, n).unwrap().unwrap()).unwrap(),
                )
            })
            .collect(),
    );
    let (mut s, mut c) = fixture("doc".into());
    let mut a = s.assignments.remove("a").unwrap();
    c.pages = ["ufd".into(), "u116".into(), "u117".into()].into();
    c.objects.clear();
    a.pages = ["ufd".into()].into();
    a.permission = Permission::Layout;
    s.assign("a", a, &c).unwrap();
    let n = *s
        .register_device("d", "p", "d".into(), "os".into(), 0, true)
        .unwrap()
        .ids()
        .start();
    let id = format!("u{n:x}");
    let story = format!("u{:x}", n + 1);
    let mut book = LayoutBook::default();
    let mut blobs = MemoryBlobs::default();
    let layers = folio_collab::model::permission::Resources {
        layers: ["ub8".into()].into(),
        ..Default::default()
    };
    let original = ed.part("designmap.xml").unwrap().to_owned();
    let create = Operation::Create {
        id: id.clone(),
        xml: format!(
            r#"<TextFrame Self="{id}" ParentStory="{story}" ItemLayer="ub8" ItemTransform="1 0 0 1 48 48"/>"#
        ),
        story: Some((
            story.clone(),
            format!(
                r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="{story}"><ParagraphStyleRange><CharacterStyleRange><Content>participant bytes</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
            ),
        )),
    };
    for (i, op) in [
        create,
        Operation::Arrange {
            id: id.clone(),
            order: vec![id.clone()],
        },
        Operation::Delete { id: id.clone() },
    ]
    .into_iter()
    .enumerate()
    {
        let base = book
            .issue(&s, "d", "a", "ufd", &ed, &c, &mut blobs)
            .unwrap();
        let req = Request {
            assignment: "a".into(),
            page: "ufd".into(),
            base,
            operation: op,
        };
        let measured = |staged: &Editor| {
            let mut m = Catalog {
                areas: Default::default(),
                threads: Vec::new(),
                boundaries: Vec::new(),
                flows: Default::default(),
                pages: c.pages.clone(),
                document: c.document.clone(),
                objects: c.objects.clone(),
            };
            if staged.part(&format!("Stories/Story_{story}.xml")).is_some() {
                for obj in [&id, &story] {
                    m.objects.insert(obj.clone(), ["ufd".into()].into());
                }
            } else {
                m.objects.remove(&id);
                m.objects.remove(&story);
            }
            Ok(m)
        };
        let key = i.to_string();
        if i == 0 {
            let denied = book
                .receive(
                    &mut s,
                    "d",
                    "refused",
                    &req,
                    &mut ed,
                    &c,
                    &Default::default(),
                    &mut blobs,
                    measured,
                )
                .unwrap();
            assert!(matches!(denied, Receipt::Rejected(_)));
            let retry = book
                .receive(
                    &mut s,
                    "d",
                    "refused",
                    &req,
                    &mut ed,
                    &c,
                    &layers,
                    &mut blobs,
                    |_| panic!("processed refused request twice"),
                )
                .unwrap();
            assert_eq!(denied, retry);
        }
        let mut peer = folio_collab::store::participant::Participant::default();
        let sent = peer.queue_layout(&key, req.clone()).unwrap();
        assert_eq!(sent, peer.queue_layout(&key, req.clone()).unwrap());
        let mut peer: folio_collab::store::participant::Participant =
            serde_json::from_slice(&serde_json::to_vec(&peer).unwrap()).unwrap();
        assert_eq!(peer.pending_layout().count(), 1);
        let result = book
            .receive(
                &mut s, "d", &key, &req, &mut ed, &c, &layers, &mut blobs, measured,
            )
            .unwrap();
        let Receipt::Accepted(head) = &result else {
            panic!("{i} {result:?}")
        };
        assert!(
            !peer
                .confirm_layout(&key, &Digest::of(b"other"), &result)
                .unwrap()
        );
        assert!(peer.confirm_layout(&key, &sent, &result).unwrap());
        assert_eq!(peer.layout_heads["a"]["ufd"], *head);
        assert_eq!(peer.pending_layout().count(), 0);
        let copy = book
            .receive(
                &mut s,
                "d",
                &key,
                &req,
                &mut ed,
                &c,
                &layers,
                &mut blobs,
                |_| panic!("duplicate"),
            )
            .unwrap();
        assert_eq!(result, copy);
        c = measured(&ed).unwrap();
        if i < 2 {
            assert!(
                ed.part("designmap.xml")
                    .unwrap()
                    .contains(&format!("Stories/Story_{story}.xml"))
            );
            assert_eq!(s.owners[&c.document][&story], "a");
        } else {
            assert_eq!(
                ed.part("designmap.xml").unwrap().contains(&story),
                original.contains(&story)
            );
            assert!(ed.part(&format!("Stories/Story_{story}.xml")).is_none());
            assert!(!s.owners[&c.document].contains_key(&id));
        }
    }
    let group = format!("u{:x}", n + 2);
    let shape = format!("u{:x}", n + 3);
    let image = format!("u{:x}", n + 4);
    let base = book
        .issue(&s, "d", "a", "ufd", &ed, &c, &mut blobs)
        .unwrap();
    let make = |child: &str| Request {
        assignment: "a".into(),
        page: "ufd".into(),
        base: base.clone(),
        operation: Operation::Create {
            id: group.clone(),
            story: None,
            xml: format!(
                r#"<Group Self="{group}" ItemLayer="ub8"><Rectangle Self="{shape}"><Image Self="{child}"/></Rectangle></Group>"#
            ),
        },
    };
    for (key, child) in [
        ("retired", id.as_str()),
        ("duplicate", shape.as_str()),
        ("foreign", "u7"),
    ] {
        assert!(matches!(
            book.receive(
                &mut s,
                "d",
                key,
                &make(child),
                &mut ed,
                &c,
                &layers,
                &mut blobs,
                |_| panic!("staged an invalid identity")
            )
            .unwrap(),
            Receipt::Rejected(_)
        ));
    }
    let result = book
        .receive(
            &mut s,
            "d",
            "group",
            &make(&image),
            &mut ed,
            &c,
            &layers,
            &mut blobs,
            |_| {
                let mut objects = c.objects.clone();
                objects.insert(group.clone(), ["ufd".into()].into());
                Ok(Catalog {
                    areas: Default::default(),
                    threads: Vec::new(),
                    boundaries: Vec::new(),
                    flows: Default::default(),
                    document: c.document.clone(),
                    pages: c.pages.clone(),
                    objects,
                })
            },
        )
        .unwrap();
    assert!(matches!(result, Receipt::Accepted(_)), "{result:?}");
    for child in [&group, &shape, &image] {
        assert!(s.granted["a"][child].contains("ufd"));
    }
    assert_eq!(s.owners[&c.document][&group], "a");
}
#[test]
fn interrupted_checkpoint_uses_the_document_that_reopened() {
    use folio_collab::store::{blobs::Digest, state::HostState};
    let t = Temp::new();
    let project = t.0.join("project");
    fs::create_dir(&project).unwrap();
    manifest::create(&project, "recovery").unwrap();
    let mut j = Journal::open(&project, &t.0.join("profile"), "s").unwrap();
    let mut h = HostState::default();
    h.space.host = "host".into();
    let old = Digest::of(b"old");
    let new = Digest::of(b"new");
    let first = h.checkpoint(&mut j, 0, &old, || Ok(())).unwrap();
    j.enqueue(1, &"change").unwrap();
    assert!(
        h.checkpoint(&mut j, 1, &new, || Err(io::Error::other("interrupted")))
            .is_err()
    );
    let (mut recovered, _) = j.recover_document::<HostState>(&old).unwrap();
    assert_eq!(
        recovered.last_checkpoint.as_ref().unwrap().sequence,
        first.sequence
    );
    let mut count = 0;
    j.replay::<String>(|_, _| {
        count += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 1);
    assert!(
        recovered
            .checkpoint(&mut j, 1, &new, || Err(io::Error::other(
                "interrupted after document rename"
            )))
            .is_err()
    );
    let (recovered, _) = j.recover_document::<HostState>(&new).unwrap();
    assert_eq!(
        recovered.last_checkpoint.unwrap().sequence,
        first.sequence + 1
    );
    j.replay::<String>(|_, _| panic!("already committed"))
        .unwrap();
}

#[test]
fn submission_signature_covers_document_memo_and_owned_versions() {
    use folio_collab::model::{
        space::Event,
        versions::{Submission, Submissions},
    };
    let (mut space, _) = fixture("doc".into());
    space
        .register_device("d", "p", "device".into(), "test".into(), 0, true)
        .unwrap();
    space.transition("a", Event::Edit).unwrap();
    let mut blobs = MemoryBlobs::default();
    let versions: BTreeMap<_, _> = ["item17", "story16"]
        .into_iter()
        .map(|id| (id.to_owned(), blobs.put(id.as_bytes()).unwrap()))
        .collect();
    // Fixed Ed25519 vector over the public canonical submission representation.
    let key = [
        3, 161, 7, 191, 243, 206, 16, 190, 29, 112, 221, 24, 231, 75, 192, 153, 103, 228, 214, 48,
        155, 165, 13, 95, 29, 220, 134, 100, 18, 85, 49, 184,
    ];
    let mut sub = Submission {
        assignment: "a".into(),
        device: "d".into(),
        versions: versions.clone(),
        memo: "proof".into(),
        signature: vec![
            138, 215, 18, 233, 66, 87, 249, 24, 107, 120, 218, 199, 153, 56, 89, 16, 249, 79, 194,
            180, 87, 252, 45, 23, 79, 113, 24, 25, 248, 175, 107, 159, 217, 42, 88, 236, 153, 211,
            15, 44, 171, 132, 211, 235, 32, 252, 30, 64, 126, 189, 146, 237, 252, 252, 171, 66, 94,
            72, 102, 58, 21, 209, 0, 12,
        ],
    };
    let mut log = Submissions::default();
    let mut record = |s: &mut Space, sub: &Submission| {
        log.record(
            s,
            sub,
            &versions,
            &key,
            1,
            BTreeMap::new(),
            vec![],
            &mut blobs,
        )
    };
    let assignment_lock = folio_collab::model::space::Lock::Assignment("a".into());
    space.locks.insert(assignment_lock.clone());
    assert_eq!(record(&mut space, &sub).unwrap_err().to_string(), "assignmentLocked");
    space.locks.remove(&assignment_lock);
    let id = record(&mut space, &sub).unwrap();
    space.locks.insert(assignment_lock);
    assert_eq!(record(&mut space, &sub).unwrap(), id);
    sub.memo.push('x');
    assert!(record(&mut space, &sub).is_err());
    sub.memo.pop();
    space.devices.get_mut("d").unwrap().allowed = false;
    assert!(record(&mut space, &sub).is_err());
    assert_eq!(log.entries.len(), 1);
}

#[test]
fn working_assets_follow_visible_frames_and_require_verified_content() {
    let tmp = Temp::new();
    let sample = artifacts().join("../../samples/riverbend-letters/november.folio");
    let (mut m, names) = format::read_manifest(&sample).unwrap();
    let editor = Editor::new(
        names
            .iter()
            .filter(|n| n.ends_with(".xml"))
            .map(|n| {
                (
                    n.to_owned(),
                    String::from_utf8(format::read_part(&sample, n).unwrap().unwrap()).unwrap(),
                )
            })
            .collect(),
    );
    let (s, c) = fixture(m.id.clone());
    let mut blobs = MemoryBlobs::default();
    let visible = blobs.put(b"visible asset").unwrap();
    let private = blobs.put(b"private asset").unwrap();
    for (frame, id, key) in [
        ("item17", "rVisible", &visible),
        ("unseen-frame", "rHidden", &private),
    ] {
        m.graphics.push(serde_json::from_value(serde_json::json!({"self":format!("image-{id}"),"folioId":format!("g-{id}"),"frame":frame,"link":id})).unwrap());
        m.references.push(serde_json::from_value(serde_json::json!({"id":id,"kind":"link","sha256":key,"hint":"private-name","originalName":"private-name"})).unwrap());
    }
    let source = tmp.0.join("source.folio");
    format::write_folio_with_parts(
        &source,
        &sample,
        &mut |_, _| Ok(format::PartAction::Keep),
        &m,
        None,
        None,
        &[],
    )
    .unwrap();
    let dest = tmp.0.join("work");
    assert!(
        working_copy::create(
            &source,
            &dest,
            &editor,
            &s,
            "p",
            &c,
            &MemoryBlobs::default()
        )
        .is_err()
    );
    assert!(!dest.exists());
    let keys = working_copy::create(&source, &dest, &editor, &s, "p", &c, &blobs).unwrap();
    assert_eq!(keys, [visible.clone()].into());
    let (published, _) = format::read_manifest(&dest.join("document.folio")).unwrap();
    let links: Vec<_> = published.references.iter().filter(|r| r.kind != format::RefKind::Font).collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id, "rVisible");
    assert!(published.references.iter().all(|r| r.hint.is_none() && r.original_name.is_none()));
    assert_eq!(
        fs::read(dest.join("assets").join(visible.as_str())).unwrap(),
        b"visible asset"
    );
    assert!(!dest.join("assets").join(private.as_str()).exists());
}

#[test]
#[ignore = "uses the isolated application engine to render a real publication"]
fn conflict_preview_renders_real_page_on_disposable_editor() {
    use folio_collab::model::replica::conflict_preview;
    let engine = std::env::var_os("FOLIO_CHECK_ENGINE")
        .expect("set FOLIO_CHECK_ENGINE to isolated test build");
    let tmp = Temp::new();
    let sample = artifacts().join("../../samples/riverbend-letters/november.folio");
    let (mut m, names) = format::read_manifest(&sample).unwrap();
    m.project = folio_project::manifest::create(&tmp.0, "Preview")
        .unwrap()
        .id()
        .into();
    let ed = Editor::new(
        names
            .iter()
            .filter(|n| n.ends_with(".xml"))
            .map(|n| {
                (
                    n.to_owned(),
                    String::from_utf8(format::read_part(&sample, n).unwrap().unwrap()).unwrap(),
                )
            })
            .collect(),
    );
    let ix =
        folio_edit::object_index::ObjectIndex::new(&ed, folio_project::hash::sha256_bytes).unwrap();
    let row = ix.entries().find(|r| r.id == "story16").unwrap();
    let original = &ed.part(&row.part).unwrap()[row.bytes.clone()];
    let hash = Digest::of(original.as_bytes());
    let render = |copy: &Editor, page: usize| -> Result<folio_render::Raster, String> {
        let path = tmp.0.join("page.folio");
        format::write_folio_with_parts(
            &path,
            &sample,
            &mut |name, _| {
                Ok(copy.part(name).map_or(format::PartAction::Keep, |t| {
                    format::PartAction::Replace(t.into())
                }))
            },
            &m,
            None,
            None,
            &[],
        )
        .map_err(|e| e.to_string())?;
        let raster = tmp.0.join("page.rgba");
        let status = std::process::Command::new("python")
            .arg("-I")
            .arg(artifacts().join("open-working-copy.py"))
            .arg(&engine)
            .arg(path)
            .arg(page.to_string())
            .arg(&raster)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("application render failed".into());
        }
        let bytes = fs::read(raster).map_err(|e| e.to_string())?;
        Ok(folio_render::Raster {
            width: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            height: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            rgba: bytes[8..].to_owned(),
            stats: Default::default(),
        })
    };

    let present = folio_render::bounded_png(render(&ed, 0).unwrap(), 1024 * 1024).unwrap();
    let incoming = original.replacen("<Content>", "<Content>WWWWWWWW WWWWWWWW ", 1);
    let preview =
        conflict_preview(&ed, "story16", &hash, &incoming, 0, 1024 * 1024, render).unwrap();
    assert_eq!((present.1, present.2), (preview.1, preview.2));
    assert_ne!(present.0, preview.0);
    assert_eq!(&ed.part(&row.part).unwrap()[row.bytes.clone()], original);
    println!(
        "page preview {} x {}, {} PNG bytes",
        preview.1,
        preview.2,
        preview.0.len()
    );
}
