#[test]
fn windows_credential_manager_keeps_and_forgets() {
    let name = format!("folio-test-{}", std::process::id());
    let secret = crate::Secret::new("p@ss 비밀 \"x\"");
    super::os::save(super::SELF_TEST_SERVICE, &name, &secret).unwrap();
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), Some(secret));
    super::os::remove(super::SELF_TEST_SERVICE, &name).unwrap();
    assert_eq!(super::os::load(super::SELF_TEST_SERVICE, &name).unwrap(), None);
    super::os::remove(super::SELF_TEST_SERVICE, &name).unwrap();
}

#[test]
fn the_self_test_passes_with_the_windows_credential_manager() {
    let r = super::self_test::run_on(true);
    assert!(r.ok, "{r:?}");
    assert_eq!(r.store.kind, "windowsCredentialManager");
    assert_eq!(r.steps.iter().map(|s| s.step).collect::<Vec<_>>(), ["save", "read", "remove", "gone"]);
}
