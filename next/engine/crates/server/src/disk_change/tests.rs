use crate::{FontStore, Fonts, Profiles, project};
use folio_project::{format, hash, manifest, util};
use serde_json::json;
use std::{fs, path::Path, sync::Arc};

#[test]
fn shared_choices_keep_each_external_package_through_changes_and_restart() {
    use super::shared;
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(4).unwrap();
    let fixture = repo.join("samples/riverbend-letters/november.folio");
    for choice in ["keep", "copy", "import"] {
        let root = repo.join("artifacts/collab-c10-20261023/userdata").join(util::uuid_v4());
        let project = manifest::create(&root, "external changes").unwrap();
        let (mut doc, _) = format::read_manifest(&fixture).unwrap();
        doc.project = project.file.id;
        doc.id = util::uuid_v4();
        let path = root.join("original.folio");
        let write = |manifest: &format::DocManifest| {
            format::write_folio(&path, &fixture, &mut |_, _| Ok(format::PartAction::Keep), manifest, None, None).unwrap();
            fs::read(&path).unwrap()
        };
        let initial = write(&doc);
        let profiles = Arc::new(Profiles {
            startup: Default::default(), index: Arc::new(folio_color::ProfileIndex::default()).into(),
        });
        let fonts = Fonts { startup: Default::default(), spare: Some(FontStore::empty()).into() };
        let open = || crate::load_session(path.to_str().unwrap(), true, &fonts, &profiles, &|_, _| {}).unwrap();
        let s = open();
        let f = s.folio.as_deref().unwrap();
        fs::create_dir_all(root.join(".folio/collab")).unwrap();
        let file = shared::pending_file(f).unwrap();
        let base = hash::sha256_bytes(&initial);
        doc.created = "2000-01-01T00:00:00Z".into();
        let first = write(&doc);
        let notice = shared::capture(&s, f, Some(&base), super::inspect(&path,Some(&base)).unwrap(), &file).unwrap().unwrap();
        let first_version = &notice["externalVersion"];
        doc.created = "2001-01-01T00:00:00Z".into();
        let second = write(&doc);
        assert!(shared::resolve(&s, f, &json!({"version":first_version,"choice":"keep"})).is_err());
        let latest = project::disk_state(&json!({}), &s)["change"]["externalVersion"].clone();
        assert_ne!(&latest, first_version);
        drop(s);
        let s = open();
        let f = s.folio.as_deref().unwrap();
        assert_eq!(project::disk_state(&json!({}), &s)["change"]["externalVersion"], latest);
        assert_eq!(project::save(&json!({"expectedHash":hash::sha256_bytes(&second)}), &s)["externalVersion"],latest);
        assert_eq!(fs::read(&path).unwrap(),second);
        let copy = root.join("copy.folio");
        let resolved = shared::resolve(&s, f, &json!({"version":latest,"choice":choice,"path":copy})).unwrap();
        assert_eq!(resolved["diskHash"], hash::sha256_file(&path).unwrap().0);
        if choice == "import" { assert_eq!(fs::read(&path).unwrap(),second); }
        else { assert_ne!(format::read_manifest(&path).unwrap().0.created,doc.created); }
        if choice == "copy" {
            let cloned = format::read_manifest(&copy).unwrap().0;
            assert_ne!(cloned.id,doc.id);
            assert_eq!(cloned.created,doc.created);
        }
        shared::finish(f, &latest).unwrap();
        for (version, bytes, name) in [(first_version,&first,"first.folio"),(&latest,&second,"second.folio")] {
            let target = root.join(name);
            shared::resolve(&s, f, &json!({"version":version,"choice":"export","path":target})).unwrap();
            assert_eq!(&fs::read(target).unwrap(),bytes);
        }
        drop(s);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn save_preserves_changed_original_until_explicit_confirmation() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(4).unwrap();
    let root = repo.join("artifacts/extchange-c1-20261023").join(util::uuid_v4());
    let project = manifest::create(&root, "external changes").unwrap();
    let fixture = repo.join("samples/riverbend-letters/november.folio");
    let (mut doc, _) = format::read_manifest(&fixture).unwrap();
    doc.project = project.file.id;
    doc.id = util::uuid_v4();
    let path = root.join("original.folio");
    format::write_folio(&path, &fixture, &mut |_, _| Ok(format::PartAction::Keep), &doc, None, None).unwrap();
    let profiles = Arc::new(Profiles {
        startup: Default::default(), index: Arc::new(folio_color::ProfileIndex::default()).into(),
    });
    let fonts = Fonts { startup: Default::default(), spare: Some(FontStore::empty()).into() };
    let s = crate::load_session(path.to_str().unwrap(), true, &fonts, &profiles, &|_, _| {}).unwrap();
    let (expected, size) = hash::sha256_file(&path).unwrap();
    let outside = vec![b'X'; size as usize];
    fs::write(&path, &outside).unwrap();
    let conflict = project::save(&json!({}), &s);
    assert_eq!(conflict["code"], "documentChangedOnDisk");
    assert_eq!(conflict["expectedHash"], expected);
    assert_eq!(conflict["diskBytes"], size);
    assert_eq!(conflict["diskHash"], hash::sha256_bytes(&outside));
    let copy = root.join("copy.folio");
    let reply = project::save_copy(&json!({"path":copy}), &s);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_ne!(format::read_manifest(&copy).unwrap().0.id, doc.id);
    assert_eq!(fs::read(&path).unwrap(), outside);
    let saved = project::save(&json!({"expectedHash":conflict["diskHash"]}), &s);
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(format::read_manifest(&path).unwrap().0.id, doc.id);
    assert!(project::disk_state(&json!({}), &s)["change"].is_null());
    drop(s);
    fs::remove_dir_all(root).unwrap();
}
