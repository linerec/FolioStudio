use super::*;
use crate::{
    model::permission::Resources,
    store::blobs::{BlobStore, Digest},
};
use folio_project::format::Reference;

#[test]
fn damaged_host_file_cannot_register_a_reference_or_relink_a_frame() -> io::Result<()> {
    let base = std::env::var_os("FOLIO_USER_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(folio_project::util::uuid_v4());
    let root = base.join("host");
    let copy = base.join("peer");
    for path in [&root, &copy] {
        std::fs::create_dir_all(path)?;
        folio_project::manifest::create(path, "June").map_err(io::Error::other)?;
    }
    let rt = tokio::runtime::Runtime::new()?;
    let secrets = Arc::new(Memory::default());
    let host = Running::start(
        rt.handle(),
        &root,
        &base.join("host-settings"),
        secrets.clone(),
        Some("us-east-nyc"),
        "127.0.0.1:0".parse().unwrap(),
    )?;
    let catalog = || Catalog {
        document: "June".into(),
        pages: ["page".into()].into(),
        objects: [("frame".into(), ["page".into()].into())].into(),
        ..Default::default()
    };
    let cat = catalog();
    let member = host.command(
        "collab.member.add",
        &json!({"name":"Editor","password":"local-asset-test"}),
        None,
    )?;
    let assignment = host.command(
        "collab.assign",
        &json!({"person":member["person"],"pages":["page"],"permission":"Layout"}),
        Some(&cat),
    )?;
    let invite = host.command("collab.invite.create", &member, None)?;
    let peer = crate::net::participant::Running::join(
        rt.handle(),
        &copy,
        &base.join("peer-settings"),
        &*secrets,
        &json!({"invite":invite,"password":"local-asset-test"}),
        None,
        Arc::new(|_| {}),
    )?;
    let state = peer.command("collab.status", &json!({}))?;
    let id = format!("r{:x}", state["ids"]["start"].as_u64().unwrap());
    let device = host
        .shared
        .storage()?
        .record
        .state
        .space
        .devices
        .keys()
        .next()
        .unwrap()
        .clone();
    let part = "Spreads/Spread_s.xml";
    let frame = r#"<Rectangle Self="frame"><Image Self="image"><Link Self="link" LinkResourceURI="folio:ref/r1"/></Image></Rectangle>"#;
    let mut editor = folio_edit::Editor::new(
        [(part.into(), format!("<Spread Self=\"s\">{frame}</Spread>"))].into(),
    );
    let mut resources = Resources::default();
    resources
        .assets
        .insert("r1".into(), Digest::of(b"original"));
    let file = root.join("June.folio");
    let (send, jobs) = std::sync::mpsc::channel::<document::Job>();
    host.set_queue(Arc::new(move |job| send.send(job).map_err(|_| missing())))?;
    let worker = std::thread::spawn(move || {
        for job in jobs {
            job.finish(|job| {
                if job.is_asset() {
                    return job.asset(&cat, &[], Some("r1"), |_| {
                        panic!("damaged reference published")
                    });
                }
                let index = folio_edit::object_index::ObjectIndex::new(
                    &editor,
                    folio_project::hash::sha256_bytes,
                )
                .map_err(|error| io::Error::other(error.to_string()))?;
                job.execute(
                    &mut editor,
                    &index,
                    &cat,
                    &file,
                    &resources,
                    |_| Ok(catalog()),
                    |_| panic!("frame linked to unregistered reference"),
                )
            });
        }
    });
    let hash = Digest::of(b"offer");
    let req = json!({"document":"June","assignment":assignment["assignment"],"object":"frame",
        "reference":id,"hash":hash,"bytes":5,"replaces":"r1"});
    let (request, _) = rt.block_on(document::asset::authorize(
        host.shared.clone(),
        &device,
        &req,
    ))?;
    let record: Reference =
        serde_json::from_value(json!({"id":id,"kind":"link","path":"assets/offered",
        "sha256":hash,"bytes":5}))?;
    std::fs::create_dir_all(root.join("assets"))?;
    std::fs::write(root.join("assets/offered"), b"other")?;
    for cached in [false, true] {
        if cached {
            host.shared.storage()?.journal.blobs()?.put(b"offer")?;
        }
        let err = rt
            .block_on(document::asset::commit(
                host.shared.clone(),
                &device,
                request.clone(),
                record.clone(),
            ))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
    let fetch = peer.command(
        "collab.changes.fetch",
        &json!({"cmd":"collab.changes.fetch","document":"June","object":"frame"}),
    )?;
    let offered = frame.replace("folio:ref/r1", &format!("folio:ref/{id}"));
    let answer = peer.command("collab.changes.send", &json!({"cmd":"collab.changes.send","request":"00000000000000000000000000000001",
        "change":{"document":"June","object":"frame","assignment":assignment["assignment"],"base":fetch["versions"]["frame"],"xml":offered}}))?;
    assert!(answer["receipt"].get("Rejected").is_some(), "{answer}");
    let after = peer.command(
        "collab.changes.fetch",
        &json!({"cmd":"collab.changes.fetch","document":"June","object":"frame"}),
    )?;
    assert_eq!(after["xml"], frame);
    drop(peer);
    drop(host);
    drop(rt);
    worker.join().unwrap();
    std::fs::remove_dir_all(base)
}
