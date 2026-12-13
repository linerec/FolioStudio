use folio_edit::{Command, Editor};
use folio_project::format::{PartAction, write_package};
use std::{fs::File, path::Path};

#[test]
fn leased_ids_round_trip_and_exhaustion_rolls_back_batch() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let fixture = root.join("next/oracle/fixtures/basic.idml");
    let out = root.join("artifacts/collab-c1-20261023/userdata").join(format!("ids-{}.idml", std::process::id()));
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut ed = Editor::new(folio_idml::read_editor_parts(&fixture).unwrap());
    let first = 1u64 << 40;
    ed.set_id_ranges(first..=first+1, first..=first+1, ["r10000000000"]).unwrap();
    assert_eq!(ed.allocate_link_reference_id().unwrap(), "r10000000001");
    assert!(ed.allocate_link_reference_id().is_err());
    for uri in ["$ID/folio:ref/r103#anchor", "idexternalSharedArticle:folio:path-ref/r103?12", "folio:url-ref/r103"] {
        let mut imported = Editor::new([("Links".into(), format!("FilePath=\"{uri}\""))].into());
        imported.set_id_ranges(1..=10, 0x100..=0x104, []).unwrap();
        assert_eq!(imported.allocate_link_reference_id().unwrap(), "r104");
    }
    let layer = |name: &str| Command::NewLayer { name: Some(name.into()), color: None, above: None };
    let outcome = ed.apply("layer", &[layer("A")]).unwrap();
    let before = ed.parts().clone();
    let failed = ed.apply("two layers", &[layer("B"), layer("C")]).unwrap_err();
    assert_eq!(failed.code, "idRangeExhausted");
    assert_eq!(&before, ed.parts());
    assert!(ed.set_id_ranges(first..=first+1, 1..=2, []).is_err());
    let mut source = zip::ZipArchive::new(File::open(&fixture).unwrap()).unwrap();
    write_package(File::create(&out).unwrap(), &mut source, &mut |name, _| Ok(
        if outcome.parts.iter().any(|p| p == name) { PartAction::Replace(ed.part(name).unwrap().into()) }
        else { PartAction::Keep }
    ), &[]).unwrap();
    let read = folio_idml::read_editor_parts(&out).unwrap();
    assert_eq!(read, before);
    let doc = folio_idml::read_package(&out, None).unwrap();
    assert!(doc.layers.iter().any(|l| l.id == "u10000000000" && l.name == "A"));
    std::fs::remove_file(out).unwrap();
}
