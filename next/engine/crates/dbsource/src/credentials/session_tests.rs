use super::*;

#[test]
fn a_session_password_is_found_first_and_forgotten_on_request() {
    // SAFETY: only this module's tests read this process variable, and each uses its own connection name
    unsafe { std::env::set_var("FOLIO_TEST_CREDENTIALS", "memory") };
    let name = "session-test-잡지";
    assert!(!session_unlocked(name) && resolve(name).is_none());
    save(name, &Secret::new("from-the-store")).unwrap();
    assert_eq!(resolve(name).unwrap().expose(), "from-the-store");
    session_set(name, Secret::new("from-the-session"));
    assert!(session_unlocked(name));
    assert_eq!(resolve(name).unwrap().expose(), "from-the-session", "the session wins over the store");
    session_clear(name);
    assert!(!session_unlocked(name));
    assert_eq!(resolve(name).unwrap().expose(), "from-the-store", "then the store");
    remove(name).unwrap();
    assert!(resolve(name).is_none());
    session_clear(name);
}

#[test]
fn the_self_test_keeps_reads_and_removes_a_throwaway_entry_only() {
    // SAFETY: as above
    unsafe { std::env::set_var("FOLIO_TEST_CREDENTIALS", "memory") };
    save("잡지DB-selftest-neighbour", &Secret::new("kept")).unwrap();
    let r = self_test();
    assert!(r.ok, "{r:?}");
    assert_eq!((r.store.kind, r.store.available), ("memory", true));
    assert_eq!(r.steps.iter().map(|s| (s.step, s.ok)).collect::<Vec<_>>(), [("save", true), ("read", true), ("remove", true), ("gone", true)]);
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains("folio self test"), "the throwaway value is not returned: {json}");
    assert_eq!(load("잡지DB-selftest-neighbour").unwrap().unwrap().expose(), "kept", "a connection's password is not touched");
    assert!(memory().unwrap().lock().unwrap().keys().all(|k| !k.starts_with(SELF_TEST_SERVICE)), "nothing is left behind");
    remove("잡지DB-selftest-neighbour").unwrap();
}

#[test]
fn a_secret_never_prints() {
    let s = Secret::new("hunter2-비밀");
    assert!(!format!("{s:?}").contains("hunter2"));
    assert_eq!(s.clone(), s);
}
