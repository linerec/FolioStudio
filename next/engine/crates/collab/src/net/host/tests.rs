use super::*;
use crate::net::{connection::direct, vault::tests::Memory};
use folio_collab_proto::{
    device::DeviceKeys,
    handshake::{Invitation, ParticipantAuth},
    login::enrollment_key,
};
mod order;
mod asset_commit;
#[test]
fn private_project_lifecycle_uses_persisted_identity_and_revokes_live_devices() {
    let base = PathBuf::from(
        std::env::var_os("FOLIO_USER_DATA")
            .unwrap_or_else(|| std::env::temp_dir().into_os_string()),
    )
    .join(folio_project::util::hex(&state::random::<16>().unwrap()));
    let root = base.join("project");
    std::fs::create_dir_all(&root).unwrap();
    folio_project::manifest::create(&root, "June").unwrap();
    let data = base.join("settings");
    let secrets = Arc::new(Memory::default());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let addr = "127.0.0.1:0".parse().unwrap();
    let run = Running::start(
        rt.handle(),
        &root,
        &data,
        secrets.clone(),
        Some("us-east-nyc"),
        addr,
    )
    .unwrap();
    assert!(Running::start(rt.handle(), &root, &data, secrets.clone(), None, addr).is_err());
    let member = run
        .command(
            "collab.member.add",
            &json!({"name":"편집자","password":"test-secret"}),
            None,
        )
        .unwrap();
    let inv = run.command("collab.invite.create", &member, None).unwrap();
    let person = hex_bytes(inv["person"].as_str().unwrap()).unwrap();
    let space = hex_bytes(inv["spaceBytes"].as_str().unwrap()).unwrap();
    let fp = hex_bytes(inv["hostFingerprint"].as_str().unwrap()).unwrap();
    let cat = Catalog {
        threads: Vec::new(),
        boundaries: Vec::new(),
        flows: Default::default(),
        document: "June".into(),
        pages: ["1", "2"].map(String::from).into(),
        objects: [
            ("u1".into(), ["1".into()].into()),
            ("secret".into(), ["2".into()].into()),
        ]
        .into(),
        ..Default::default()
    };
    let assign = json!({"person":member["person"],"pages":["1"],"permission":"Text"});
    let assignment = run.command("collab.assign", &assign, Some(&cat)).unwrap();
    assert!(run.command("collab.assign", &assign, Some(&cat)).is_err());
    // An office address which refuses the connection falls through to the private listener.
    let mut invite = inv.clone();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let office = occupied.local_addr().unwrap();
    drop(occupied);
    invite["office"] = json!(office);
    let copy_root = base.join("copy");
    let copy_data = base.join("copy-data");
    std::fs::create_dir_all(&copy_root).unwrap();
    std::fs::create_dir_all(&copy_data).unwrap();
    folio_project::manifest::create(&copy_root, "작업 사본").unwrap();
    let join = |request: &Value| {
        super::super::participant::Running::join(
            rt.handle(),
            &copy_root,
            &copy_data,
            &*secrets,
            request,
            None,
            Arc::new(|_| {}),
        )
    };
    let peer = join(&json!({"invite":invite,"password":"test-secret"})).unwrap();
    assert_eq!(
        peer.command("collab.assignments", &json!({}))
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        1
    );
    assert!(join(&json!({"invite":invite})).is_err());
    let chat = |name: &str, mut req: Value| {
        req["cmd"] = json!(name);
        peer.command(name, &req)
    };
    let original = r#"<Story Self="u1"><ParagraphStyleRange><CharacterStyleRange><Content>June</Content></CharacterStyleRange></ParagraphStyleRange></Story>"#;
    let part = "Stories/Story_u1.xml";
    let private = original.replace("u1", "secret");
    let published = Arc::new(Mutex::new(folio_edit::Editor::new(
        [
            (part.into(), original.into()),
            ("Stories/Story_secret.xml".into(), private),
        ]
        .into(),
    )));
    let live = published.clone();
    let file = root.join("June.folio");
    let blank=folio_project::newdoc::NewDocument::letter(folio_project::newdoc::FontChoice{
        family:"Arial".into(),style:"Regular".into(),postscript:"ArialMT".into(),font_type:"TrueType".into()});
    let source=root.join("seed.idml");
    std::fs::write(&source,blank.package().unwrap()).unwrap();
    let manifest=serde_json::from_value(json!({"format":"folio-document","version":1,"id":"June","project":"test","created":"","saved":"","references":[],"graphics":[]})).unwrap();
    folio_project::format::write_folio(&file,&source,&mut |_,_| Ok(folio_project::format::PartAction::Keep),&manifest,None,None).unwrap();
    let lock_file=file.clone();
    let (work, jobs) = std::sync::mpsc::channel::<document::Job>();
    run.set_queue(Arc::new(move |job| work.send(job).map_err(|_| missing())))
        .unwrap();
    let thread = std::thread::spawn(move || {
        for job in jobs {
            job.finish(|job| {
                let mut candidate = live.lock().unwrap().clone();
                let index = folio_edit::object_index::ObjectIndex::new(
                    &candidate,
                    folio_project::hash::sha256_bytes,
                )
                .unwrap();
                job.execute(
                    &mut candidate,
                    &index,
                    &cat,
                    &file,
                    &Default::default(),
                    |_| Err(missing()),
                    |edited| {
                        *live.lock().unwrap() = edited.clone();
                        Ok(())
                    },
                )
            });
        }
    });
    let fetch = chat(
        "collab.changes.fetch",
        json!({"document":"June","object":"u1"}),
    )
    .unwrap();
    assert_eq!(fetch["xml"], original);
    assert!(fetch["versions"].get("secret").is_none());
    let revised = original.replace("June", "July");
    let edit = json!({"request":"00000000000000000000000000000002","change":{"document":"June","object":"u1","assignment":assignment["assignment"],"base":fetch["versions"]["u1"],"xml":revised}});
    let restored_root = base.join("restored");
    let restored_collab = restored_root.join(".folio/collab");
    let space_name = run.shared.storage().unwrap().record.state.space.id.clone();
    std::fs::create_dir_all(restored_collab.join(&space_name)).unwrap();
    for path in ["folio.project".to_owned(), ".folio/collab/active.json".into(), format!(".folio/collab/{space_name}/state.json")] {
        std::fs::copy(root.join(&path), restored_root.join(&path)).unwrap();
    }
    let reply = chat("collab.changes.send", edit.clone()).unwrap();
    assert!(reply["receipt"]["Accepted"].is_string(), "{reply}");
    let list = |document| run.command("collab.files.receivedAgain", &json!({"document":document}), None).unwrap();
    assert_eq!(list("June"), json!({"detected":false,"changes":[]}));
    assert!(Storage::load(&restored_root, &data, secrets.clone(), None).err().unwrap().to_string().contains(&super::super::rollback().to_string()));
    {
        // The verified current project opens against the same independent host profile.
        let mut storage = run.shared.storage().unwrap();
        storage.recovery = storage.journal.recovery().unwrap();
    }
    assert_eq!(list("June"), json!({"detected":true,"changes":[]}));
    let mut new_request = edit.clone();
    new_request["request"] = json!("00000000000000000000000000000003");
    chat("collab.changes.send", new_request).unwrap();
    assert_eq!(list("June")["changes"],json!([]));
    assert_eq!(chat("collab.changes.send", edit.clone()).unwrap(), reply);
    assert_eq!(chat("collab.changes.send", edit).unwrap(), reply);
    assert_eq!(list("June")["changes"].as_array().unwrap().len(),1);
    assert_eq!(list("June")["changes"][0]["object"],"u1");
    assert_eq!(list("Other")["changes"],json!([]));

    assert_eq!(published.lock().unwrap().part(part), Some(revised.as_str()));
    let versions = chat("collab.changes.fetch", json!({"document":"June"})).unwrap();
    assert_eq!(versions["assignments"]["u1"], assignment["assignment"]);
    let submit = json!({"document":"June","assignment":assignment["assignment"],"versions":{"u1":versions["versions"]["u1"]},"memo":"6월호 교정"});
    let later = order::lose_seal_reply(&run, &copy_root, &*secrets, space, person, &submit);
    let signed = chat("collab.submit", submit.clone()).unwrap();
    assert_eq!(signed["number"], 1);
    assert_eq!(chat("collab.submit", submit).unwrap(), signed);
    assert_eq!(run.command("collab.submissions",&json!({}),None).unwrap().as_object().unwrap().len(),1);
    let lock = json!({"scope":"assignment","assignment":assignment["assignment"]});
    let accepted = run.command("collab.lock", &lock, None).unwrap();
    assert!(accepted["version"].is_string());
    let device = later["submission"]["device"].as_str().unwrap();
    assert!(run.shared.peer(&folio_project::util::hex(&person), device, &later).is_err());
    assert_eq!(run.shared.storage().unwrap().record.state.submissions.entries.len(), 1);
    assert_eq!(run.command("collab.lock",&lock,None).unwrap()["changed"],false);
    assert_eq!(run.command("collab.assignments",&json!({}),None).unwrap()[assignment["assignment"].as_str().unwrap()]["phase"],"Locked");
    {
        use folio_history::{Stream,VersionKind};
        let store=run.shared.storage().unwrap();
        let history=&store.journal.history;
        let versions=history.referenced_versions("June").unwrap();
        assert_eq!(versions.len(),2);
        for ((_,hash),kind) in versions.iter().zip([VersionKind::Submit,VersionKind::Approve]){
            let version=history.version(hash).unwrap();
            assert_eq!(version.revision.meta.kind,kind);
            let actor=&version.revision.meta.authors[0];
            let signer=if kind==VersionKind::Approve {store.vault().device(None).unwrap().pin().signing()}else{store.pin(actor).unwrap().signing()};
            assert_eq!(version.signature.unwrap().public_key, signer);
            assert_eq!(history.restore(hash).unwrap()[part],revised.as_bytes());
        }
        assert_eq!(history.events(Stream::Journal,"June").unwrap().len(),1);
        assert!(history.events(Stream::Activity,&store.record.state.space.id).unwrap().len()>=5);
    }
    run.command_with_document("collab.unlock",&lock,None,Some((&lock_file,&published.lock().unwrap())),None).unwrap();
    let dm = member["person"].clone();
    let timeline = chat("collab.chat.list", json!({"room":dm})).unwrap();
    let events: Vec<_> = timeline["posts"].as_array().unwrap().iter().map(|row| {
        assert_eq!(row["post"]["system"], true);
        serde_json::from_str::<Value>(row["post"]["text"].as_str().unwrap()).unwrap()["event"].clone()
    }).collect();
    assert_eq!(events, ["assigned", "submitted", "approved", "unlocked"]);
    let message_seq = timeline["sequence"].as_u64().unwrap() + 1;
    let posted =
        json!({"room":dm,"text":"6월호 광고 교정","request":"00000000000000000000000000000001"});
    assert_eq!(
        chat("collab.chat.send", posted.clone()).unwrap()["sequence"],
        message_seq
    );
    assert_eq!(chat("collab.chat.send", posted).unwrap()["sequence"], message_seq);
    assert!(chat("collab.chat.createRoom", json!({"members":[dm]})).is_err());
    assert_eq!(
        run.command("collab.chat.rooms", &json!({}), None).unwrap()[0]["unread"],
        2
    );
    run.command("collab.chat.markRead", &json!({"room":dm,"post":message_seq}), None)
        .unwrap();
    assert_eq!(
        run.command("collab.chat.rooms", &json!({}), None).unwrap()[0]["unread"],
        0
    );
    let restriction = json!({"room":dm,"person":dm,"value":true});
    assert!(chat("collab.chat.restrict",restriction.clone()).is_err());
    run.command("collab.chat.restrict",&restriction,None).unwrap();
    assert!(chat("collab.chat.send",json!({"room":dm,"text":"blocked"})).is_err());
    run.command("collab.chat.restrict",&json!({"room":dm,"person":dm,"value":false}),None).unwrap();
    let host = inv["hostFingerprint"].as_str().unwrap();
    let private = run
        .command("collab.chat.createRoom", &json!({"members":[host]}), None)
        .unwrap();
    assert!(chat("collab.chat.list", private).is_err());
    chat("collab.chat.typing", json!({"room":dm,"active":true})).unwrap();
    assert!(
        run.command("collab.chat.rooms", &json!({}), None)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["room"] == dm && r["typing"] == json!([dm]))
    );
    drop(peer);
    let mut resumed = None;
    for _ in 0..50 {
        if let Ok(peer) = join(&json!({"invite":invite})) {
            resumed = Some(peer);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let peer = resumed.unwrap();
    assert_eq!(
        peer.command("collab.status", &json!({})).unwrap()["connected"],
        true
    );
    drop(peer);
    let [a, b] = DeviceKeys::generate_seeds().unwrap();
    let keys = DeviceKeys::restore(&a, &b).unwrap();
    let password = enrollment_key(b"test-secret", &space, &person).unwrap();
    let uri = format!("wss://localhost:{}/collaboration", run.addr.port());
    rt.block_on(async {
        let mut c = direct(
            run.addr,
            &uri,
            &keys,
            Invitation { space, person },
            ParticipantAuth::Enroll(&password, Some(fp)),
        )
        .await
        .unwrap();
        async fn query(
            c: &mut super::super::connection::Channel<folio_collab_proto::tls::ClientSocket>,
            request: Value,
        ) -> Value {
            c.send(request.to_string().as_bytes()).await.unwrap();
            serde_json::from_slice(&c.receive().await.unwrap().unwrap()).unwrap()
        }
        assert_eq!(
            query(&mut c, json!({"cmd":"sync","pending":7})).await["result"]["assignments"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
        // Another device of the same person reported its own queue moments ago. Its report
        // counts for five seconds, so wait for the total instead of reading it once.
        let pending = |want: u64| {
            let run = &run;
            let person = dm.as_str().unwrap().to_owned();
            async move {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
                loop {
                    let counts = run.command("collab.status", &json!({}), None).unwrap();
                    let seen = counts["pendingByPerson"][person.as_str()]["pending"].clone();
                    if seen == want || tokio::time::Instant::now() >= deadline {
                        return seen;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        };
        assert_eq!(pending(7).await, 7);
        let outside =
            json!({"cmd":"collab.presence.update","position":{"document":"June","page":"2"}});
        assert_eq!(query(&mut c, outside).await["ok"], false);
        let update =
            json!({"cmd":"collab.presence.update","position":{"document":"June","page":"1"}});
        assert_eq!(query(&mut c, update.clone()).await["result"]["sent"], true);
        assert_eq!(query(&mut c, update).await["result"]["sent"], false);
        let status = run
            .command(
                "collab.presence.list",
                &json!({"cmd":"collab.presence.list"}),
                None,
            )
            .unwrap();
        assert_eq!(status["positions"].as_array().unwrap().len(), 1);
        run.command(
            "collab.device.remove",
            &json!({"device":folio_project::util::hex(&keys.pin().fingerprint())}),
            None,
        )
        .unwrap();
        let refused = query(&mut c, json!({"cmd":"sync"})).await;
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["error"], "deviceRevoked");
        assert_eq!(pending(0).await, 0);
        assert!(!matches!(
            timeout(Duration::from_secs(2), c.receive()).await.unwrap(),
            Ok(Some(_))
        ));
        let seeds = DeviceKeys::generate_seeds().unwrap();
        let other = DeviceKeys::restore(&seeds[0], &seeds[1]).unwrap();
        let mut limited = direct(
            run.addr, &uri, &other, Invitation { space, person },
            ParticipantAuth::Enroll(&password, Some(fp)),
        ).await.unwrap();
        let mut change = json!({"cmd":"collab.changes.send","change":{
            "document":"June","object":"secret","assignment":assignment["assignment"],
            "base":fetch["versions"]["u1"],"xml":original}});
        for index in [1, 1, 2, 3] {
            change["request"] = json!(format!("{index:032x}"));
            let response = query(&mut limited, change.clone()).await;
            assert_eq!(response["result"]["receipt"]["Rejected"], "Ownership", "{response}");
        }
        assert!(!matches!(
            timeout(Duration::from_secs(2), limited.receive()).await.unwrap(), Ok(Some(_))
        ));
        assert_eq!(run.command("collab.status", &json!({}), None).unwrap()["blockedDevices"],
            json!([folio_project::util::hex(&other.pin().fingerprint())]));
    });
    drop(run);
    let mut restored = None;
    for _ in 0..50 {
        if let Ok(host) = Running::start(rt.handle(), &root, &data, secrets.clone(), None, addr) {
            restored = Some(host);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let host = restored.unwrap();
    assert_eq!(host.command("collab.files.receivedAgain",&json!({"document":"June"}),None).unwrap()["changes"][0]["object"],"u1");
    assert_eq!(
        host.command("collab.status", &json!({}), None).unwrap()["hostFingerprint"],
        inv["hostFingerprint"]
    );
    assert_eq!(
        host.command("collab.chat.list", &json!({"room":dm}), None)
            .unwrap()["posts"].as_array().unwrap().last().unwrap()["post"]["text"],
        "6월호 광고 교정"
    );
    host.command("collab.space.close", &json!({}), None)
        .unwrap();
    drop(host);
    drop(rt);
    thread.join().unwrap();
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
#[ignore = "T4 supplies the live June project after participant C submits"]
fn t4_check_signed_history() {
    use folio_history::{Action, Payload, Stream, VersionKind};
    let root = std::path::PathBuf::from(std::env::var_os("FOLIO_T4_HOST").unwrap());
    let doc = std::env::var("FOLIO_T4_DOCUMENT").unwrap();
    let space = std::env::var("FOLIO_T4_SPACE").unwrap();
    let host_key = super::hex_bytes::<32>(&std::env::var("FOLIO_T4_HOST_SIGNING").unwrap()).unwrap();
    let journal = crate::store::journal::Journal::open(&root.join("project"), &root.join("profile"), &space).unwrap();
    let record = journal.load::<super::state::Record>().unwrap().0;
    let history = &journal.history;
    let refs = history.referenced_versions(&doc).unwrap();
    let refs: Vec<_> = refs.into_iter().filter(|(_, hash)| {
        matches!(history.version(hash).unwrap().revision.meta.kind,VersionKind::Submit | VersionKind::Approve)
    }).collect();
    assert_eq!(refs.len(), 2);
    let submission = history.version(&refs[0].1).unwrap();
    let approval = history.version(&refs[1].1).unwrap();
    assert_eq!(submission.revision.meta.kind, VersionKind::Submit);
    assert_eq!(approval.revision.meta.kind, VersionKind::Approve);
    assert_eq!(approval.revision.parents, vec![refs[0].1.clone()]);
    assert_eq!(approval.revision.tree, submission.revision.tree);
    let (a, b) = &record.pins[&submission.revision.meta.authors[0]];
    let participant = folio_collab_proto::device::DevicePin::restore(a, b).unwrap();
    assert_ne!(participant.signing(), host_key);
    assert_eq!(submission.signature.unwrap().public_key, participant.signing());
    assert_eq!(approval.signature.unwrap().public_key, host_key);
    let actions: Vec<_> = history.events(Stream::Activity, &space).unwrap().into_iter()
        .filter_map(|row| match row.event.payload { Payload::Activity { action, .. } => Some(action), _ => None }).collect();
    for required in [Action::Assignment, Action::Member, Action::Connect, Action::Submit, Action::Approve, Action::Lock] {
        assert!(actions.contains(&required), "{required:?}");
    }
    let details = history.events(Stream::Journal, &doc).unwrap();
    assert!(!details.is_empty());
    println!("T4 history: {} verified signed versions, {} activity records, {} detailed changes", refs.len(), actions.len(), details.len());
}
