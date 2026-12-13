use folio_project::{assets::inspect, format, hash, manifest, util};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn document(root: &Path, name: &str, refs: Vec<Value>, frames: Vec<Value>) {
    let file = std::fs::File::create(root.join(name)).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    writer
        .start_file(
            format::MANIFEST_PART,
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    let data = json!({"format": format::FORMAT, "version":1, "id":name, "project":"fixture",
        "created":"", "saved":"", "references":refs, "graphics":frames});
    writer
        .write_all(&serde_json::to_vec(&data).unwrap())
        .unwrap();
    writer
        .start_file(
            "folio/unknown.bin",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.write_all(b"preserve me").unwrap();
    writer.finish().unwrap();
}

fn fixture(root: &Path) {
    manifest::create(root, "Assets").unwrap();
    std::fs::create_dir_all(root.join("assets/previews")).unwrap();
    for (path, contents) in [
        ("pic", "one"),
        ("copy", "one"),
        ("unused", "two"),
        ("previews/original", "preview"),
    ] {
        std::fs::write(root.join("assets").join(path), contents).unwrap();
    }
    let digest = hash::sha256_file(&root.join("assets/pic")).unwrap().0;
    let link = |path: &str| json!({"kind":"link","path":path,"id":"r1","bytes":3,"sha256":digest});
    let frame = |id: &str| json!({"self":"img", "folioId":id, "frame":id, "link":"r1"});
    document(
        root,
        "a.folio",
        vec![
            link("assets/pic"),
            json!({"id":"r2","kind":"link","hint":"missing.jpg"}),
            json!({"id":"r3","kind":"link","path":"@photos/other.jpg"}),
        ],
        vec![frame("a1")],
    );
    document(
        root,
        "b.folio",
        vec![
            link("assets/pic"),
            json!({"id":"r2","kind":"link","path":"assets/copy","sha256":digest,"bytes":3}),
        ],
        vec![frame("b1")],
    );
}

fn copy_tree(src: &Path, dest: &Path) {
    std::fs::create_dir_all(dest).unwrap();
    for f in src.read_dir().unwrap() {
        let f = f.unwrap();
        let target = dest.join(f.file_name());
        if f.file_type().unwrap().is_dir() {
            copy_tree(&f.path(), &target);
        } else {
            std::fs::copy(f.path(), target).unwrap();
        }
    }
}

fn temp() -> Temp {
    let dir = std::env::var_os("FOLIO_USER_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(util::uuid_v4());
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

#[test]
fn verified_directory_names_match_nested_and_normalized_disk_entries() {
    use folio_project::assets::Verification::{ReuseBuffer, ReuseBufferAndDirectory};

    let tmp = temp();
    let root = tmp.0.join("project");
    manifest::create(&root, "Path bench").unwrap();
    let folder = root.join("assets/Cafe\u{301}/자료");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("e\u{301}.bin"), b"same").unwrap();
    std::fs::write(folder.join("copy"), b"same").unwrap();
    let hidden = folder.join(".Git");
    std::fs::create_dir(&hidden).unwrap();
    std::fs::write(hidden.join("ignored"), b"ignored").unwrap();
    let nested = folder.join("nested");
    std::fs::create_dir_all(nested.join("assets")).unwrap();
    std::fs::copy(root.join(manifest::PROJECT_FILE), nested.join(manifest::PROJECT_FILE)).unwrap();
    std::fs::write(nested.join("assets/ignored"), b"ignored").unwrap();

    let inventory = |mode| inspect(&root, mode, false, None).map(|r| serde_json::to_value(r).unwrap());
    let expected = inventory(ReuseBuffer).unwrap();
    assert_eq!(inventory(ReuseBufferAndDirectory).unwrap(), expected);
    assert_eq!(expected["duplicates"], json!([["assets/Café/자료/copy", "assets/Café/자료/é.bin"]]));
    assert_eq!(expected["assets"].as_array().unwrap().len(), 2);

    // Some file systems keep NFC and NFD disk entries distinct.
    let alias = folder.join("é.bin");
    if !alias.exists() {
        std::fs::write(alias, b"other").unwrap();
        let error = inventory(ReuseBuffer).unwrap_err();
        assert!(error.contains("ambiguous path"));
        assert_eq!(inventory(ReuseBufferAndDirectory).unwrap_err(), error);
    }
}

#[test]
fn inventory_survives_copy_and_checks_content() {
    let tmp = temp();
    let root = tmp.0.join("project");
    fixture(&root);
    let verified = inspect(&root, true, false, None).unwrap();
    let reused = inspect(&root, folio_project::assets::Verification::ReuseBuffer, false, None).unwrap();
    assert_eq!(serde_json::to_value(&verified).unwrap(), serde_json::to_value(reused).unwrap());
    let mixed = inspect(&root, folio_project::assets::Verification::ParallelLocal(8), false, None).unwrap();
    assert_eq!(serde_json::to_value(&verified).unwrap(), serde_json::to_value(mixed).unwrap());
    assert!(verified.issues.is_empty());
    assert_eq!(verified.duplicates, [vec!["assets/copy", "assets/pic"]]);
    let row = |name: &str| verified.assets.iter().find(|r| r.name == name).unwrap();
    assert_eq!(
        row("pic")
            .uses
            .iter()
            .map(|u| (&u.document, u.object.as_deref()))
            .collect::<Vec<_>>(),
        [
            (&"a.folio".to_owned(), Some("a1")),
            (&"b.folio".to_owned(), Some("b1"))
        ]
    );
    assert_eq!(
        (
            row("missing.jpg").status,
            row("other.jpg").status,
            row("unused").status
        ),
        ("missing", "named", "unused")
    );
    assert_eq!(row("original").kind, format::RefKind::Preview);
    let dest = tmp.0.join("another/depth/p");
    copy_tree(&root, &dest);
    assert_eq!(
        serde_json::to_value(verified).unwrap(),
        serde_json::to_value(inspect(&dest, true, false, None).unwrap()).unwrap()
    );
    std::fs::write(dest.join("assets/pic"), b"new").unwrap();
    for (verify, status) in [(false, "pending"), (true, "changed")] {
        let inv = inspect(&dest, verify, false, None).unwrap();
        assert_eq!(
            inv.assets.iter().find(|r| r.name == "pic").unwrap().status,
            status
        );
        assert!(inv.duplicates.is_empty());
    }
}

#[test]
fn parallel_verification_preserves_reference_status_and_duplicates() {
    use folio_project::assets::Verification::{ParallelLocal, ReuseBufferAndDirectory};

    let tmp = temp();
    let root = &tmp.0;
    manifest::create(root, "Local files").unwrap();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let data = vec![7; 4 * 1024 * 1024];
    for name in ["used", "copy", "other"] {
        std::fs::write(root.join("assets").join(name), &data).unwrap();
    }
    document(root, "local.folio", vec![json!({
        "kind":"link","id":"r1","path":"assets/used","bytes":data.len(),"sha256":"old"
    })], vec![]);
    let inventory = |mode| serde_json::to_value(inspect(root, mode, false, None).unwrap()).unwrap();
    let serial = inventory(ReuseBufferAndDirectory);
    assert_eq!(serial["assets"][2]["status"], "changed");
    assert_eq!(serial["duplicates"][0].as_array().unwrap().len(), 3);
    for workers in [1, 2, 8] {
        assert_eq!(inventory(ParallelLocal(workers)), serial);
    }
}

#[test]
fn medium_asset_groups_match_serial_verification() {
    use folio_project::assets::Verification::{ParallelLocal, ReuseBufferAndDirectory};

    let tmp = temp();
    let root = &tmp.0;
    manifest::create(root, "Medium files").unwrap();
    let dir = root.join("assets");
    std::fs::create_dir_all(&dir).unwrap();
    let data = vec![7; 256 * 1024];
    for i in 0..7 {
        std::fs::write(dir.join(i.to_string()), &data).unwrap();
    }
    let inventory = |mode| serde_json::to_value(inspect(root, mode, false, None).unwrap()).unwrap();
    for extra in [
        None,
        Some(("eighth", &data[..])),
        Some(("tiny", &data[..1])),
    ] {
        if let Some((name, bytes)) = extra {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let serial = inventory(ReuseBufferAndDirectory);
        for workers in [1, 2, 8] {
            assert_eq!(inventory(ParallelLocal(workers)), serial);
        }
    }
}

#[test]
fn merge_reopens_and_undo_restores_each_package() {
    use folio_project::assets::{merge, trash_lease};
    let tmp = temp();
    let root = tmp.0.join("project");
    fixture(&root);
    let old: Vec<_> = ["a.folio", "b.folio"]
        .map(|p| std::fs::read(root.join(p)).unwrap())
        .into();
    let receipt = merge::consolidate(&root, "assets/copy", None, || Ok(())).unwrap();
    assert_eq!(receipt.changed(), 2);
    for doc in ["a.folio", "b.folio"] {
        let file = root.join(doc);
        let (manifest, _) = format::read_manifest(&file).unwrap();
        let r = manifest.reference("r1").unwrap();
        let path = r.path.as_ref().unwrap();
        assert_eq!(path.as_str(), "assets/copy");
        assert_eq!(
            Some(hash::sha256_file(&path.to_native(&root)).unwrap().0),
            r.sha256
        );
        assert_eq!(
            format::read_part(&file, "folio/unknown.bin")
                .unwrap()
                .unwrap(),
            b"preserve me"
        );
    }
    let inv = inspect(&root, true, false, None).unwrap();
    assert_eq!(
        inv.assets
            .iter()
            .find(|r| r.key == "assets/pic")
            .unwrap()
            .status,
        "unused"
    );
    {
        let _lease = trash_lease(&root, "assets/pic", None).unwrap();
        assert!(receipt.undo(None, || Ok(())).is_err());
    }
    receipt.undo(None, || Ok(())).unwrap();
    for (doc, bytes) in ["a.folio", "b.folio"].iter().zip(old) {
        assert_eq!(std::fs::read(root.join(doc)).unwrap(), bytes);
    }
    for rel in [
        "assets/pic",
        "assets/previews/original",
        "@photos/other.jpg",
        "../elsewhere",
        "folio.project",
    ] {
        assert!(trash_lease(&root, rel, None).is_err(), "{rel}");
    }
    let _lock = folio_project::lock::acquire(&root, "b.folio", "b.folio").unwrap();
    assert!(merge::consolidate(&root, "assets/copy", None, || Ok(())).is_err());
    assert!(trash_lease(&root, "assets/unused", None).is_err());
}
