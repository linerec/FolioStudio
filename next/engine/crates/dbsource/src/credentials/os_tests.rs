fn wanted() -> bool {
    let yes = std::env::var("FOLIO_TEST_OS_CREDENTIALS").as_deref() == Ok("1");
    if !yes { eprintln!("skipped: FOLIO_TEST_OS_CREDENTIALS=1 runs the real credential store test"); }
    yes
}

#[test]
fn the_os_store_keeps_reads_and_forgets() {
    if !wanted() { return; }
    let name = format!("folio-test-{}", std::process::id());
    let secret = crate::Secret::new("p@ss 비밀 \"x\" \\ $HOME");
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), None, "nothing before");
    super::os::save(super::SELF_TEST_SERVICE, &name, &secret).unwrap();
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), Some(secret.clone()));
    let other = crate::Secret::new("second value");
    super::os::save(super::SELF_TEST_SERVICE, &name, &other).unwrap();
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), Some(other), "saving again replaces");
    super::os::remove(super::SELF_TEST_SERVICE, &name).unwrap();
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), None);
    super::os::remove(super::SELF_TEST_SERVICE, &name).unwrap();
}

#[test]
fn the_self_test_passes_with_the_os_store() {
    if !wanted() { return; }
    let r = super::self_test::run_on(true);
    eprintln!("self test: {}", serde_json::to_string(&r).unwrap());
    assert!(r.ok, "{r:?}");
    assert!(matches!(r.store.kind, "secretService" | "macosKeychain"), "{r:?}");
}
