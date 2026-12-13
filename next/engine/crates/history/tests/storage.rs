mod common;
use common::*;
use folio_history::*;
#[test]
fn keyframe_after_twenty_and_exact_binary_package() {
    let f = Fixture::new();
    let mut parent = None;
    for n in 0..24 {
        let data = vec![0, 255, n];
        let mut s = snapshot(&data);
        s.parents = parent.into_iter().collect();
        let h = f.store.save(&s, None).unwrap();
        let v = f.store.version(&h).unwrap();
        let t = f.store.tree(&v.revision.tree).unwrap();
        let raw = std::fs::read(obj(&f, &t.parts["folio/content.bin"])).unwrap();
        assert_eq!(raw[6], u8::from(n % 21 != 0));
        assert_eq!(
            raw[if n % 21 == 0 { 16 } else { 80 }..][..4],
            [0x28, 0xb5, 0x2f, 0xfd]
        );
        assert_eq!(f.store.restore(&h).unwrap()["folio/content.bin"], data);
        parent = Some(h);
    }
}
#[test]
fn typed_content_and_raw_package_bytes_share_one_hash() {
    let source = Fixture::new();
    let dest = Fixture::new();
    let s = snapshot(b"four");
    let rev = source.store.save(&s, None).unwrap();
    let tree = source.store.version(&rev).unwrap().revision.tree;
    let raw = source.store.read_blob(&tree).unwrap();
    assert_eq!(dest.store.archive_blob(&raw).unwrap(), tree);
    assert_eq!(dest.store.save(&s, None).unwrap(), rev);
    assert_eq!(dest.store.read_blob(&tree).unwrap(), raw);
    assert!(dest.store.verify().unwrap().issues.is_empty());
    let mut invalid = s.clone();
    invalid
        .parts
        .insert(r"hidden\path".into(), Part::Stored(tree));
    assert!(dest.store.save(&invalid, None).is_err());
}
#[test]
fn signed_milestone_rejects_missing_or_wrong_key() {
    let f = Fixture::new();
    let mut s = snapshot(b"text");
    s.meta.kind = VersionKind::Submit;
    assert!(f.store.save(&s, None).is_err());
    let key = SigningKey::from_bytes(&[7; 32]);
    let h = f
        .store
        .save(&s, Some(&Credential::Key(key.into())))
        .unwrap();
    let v = f.store.version(&h).unwrap();
    let proof = v.signature.unwrap();
    assert!(proof.verify(b"unrelated").is_err());
    assert_eq!(
        f.store.save(&s, Some(&Credential::Signed(proof))).unwrap(),
        h
    );
}

#[test]
fn changed_asset_must_be_available_before_publication() {
    let f = Fixture::new();
    let mut snap = snapshot(b"document");
    let id = Hash::of(b"original");
    snap.assets.insert("assets/logo".into(), id.clone());
    assert!(f.store.save(&snap, None).is_err());
    assert!(f.store.verify().unwrap().heads.is_empty());
    let dir = f.project.join("assets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("logo"), b"original").unwrap();
    let h = f.store.save(&snap, None).unwrap();
    assert_eq!(f.store.archive_blob(b"original").unwrap(), id);
    std::fs::write(dir.join("logo"), b"replacement").unwrap();
    let tree = f
        .store
        .tree(&f.store.version(&h).unwrap().revision.tree)
        .unwrap();
    assert_eq!(
        f.store
            .asset("assets/logo", &tree.assets["assets/logo"])
            .unwrap(),
        b"original"
    );
}
