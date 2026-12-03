use super::*;

// Store selection and poisoned mutexes are process-wide. Run the case in a fresh test process
// so parallel tests keep their own environment and locks.
fn in_test_process(mode: &str, check: impl FnOnce()) {
    let thread = std::thread::current();
    let case = thread.name().expect("named test");
    if std::env::var("FOLIO_CREDENTIAL_TEST_CASE").as_deref() == Ok(case) {
        assert_eq!(std::env::var("FOLIO_TEST_CREDENTIALS").as_deref(), Ok(mode));
        check();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", case])
        .env("FOLIO_CREDENTIAL_TEST_CASE", case)
        .env("FOLIO_TEST_CREDENTIALS", mode)
        .output()
        .expect("run credential test process");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && report.contains("1 passed;"),
        "{report}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn device_without_a_store_keeps_only_the_session_password() {
    in_test_process("none", || {
        let name = "session-only";
        let value = Secret::new("temporary");
        let info = store_info();
        assert_eq!(
            (info.available, info.kind, info.reason),
            (false, "none", Some("platformNoStore"))
        );
        let error = save(name, &value).unwrap_err();
        assert_eq!(error.kind, Kind::Unsupported);
        assert_eq!(
            error.message,
            "this platform keeps no passwords: a password is kept for this session only"
        );
        assert_eq!(Some(error.message.as_str()), info.message);
        assert_eq!(load(name), Ok(None));
        assert_eq!(remove(name), Ok(()));
        session_set(name, value.clone());
        assert_eq!(resolve(name), Some(value));
        session_clear(name);
        assert_eq!(resolve(name), None);
        let result = self_test();
        assert!(!result.ok && result.steps.is_empty());
        assert_eq!(result.store, info);
    });
}

#[test]
fn poisoned_password_stores_preserve_their_distinct_error_contracts() {
    in_test_process("memory", || {
        let name = "poisoned";
        let value = Secret::new("temporary");
        session_set(name, value.clone());
        assert!(
            std::panic::catch_unwind(|| {
                let _guard = sessions();
                panic!("poison the session lock");
            })
            .is_err()
        );
        assert!(
            std::panic::catch_unwind(|| {
                let _guard = memory().unwrap().lock().unwrap();
                panic!("poison the store lock");
            })
            .is_err()
        );

        for (result, message) in [
            (
                save(name, &value).unwrap_err(),
                "the credential store could not keep the password",
            ),
            (
                load(name).unwrap_err(),
                "the credential store could not read the password",
            ),
            (
                remove(name).unwrap_err(),
                "the credential store could not remove the password",
            ),
        ] {
            assert_eq!(result.kind, Kind::Credentials);
            assert_eq!(result.message, message);
        }
        assert!(session_unlocked(name));
        assert_eq!(resolve(name), Some(value));
        session_clear(name);
        assert!(!session_unlocked(name));
        assert_eq!(resolve(name), None);
        let result = self_test();
        assert!(!result.ok);
        assert_eq!(result.steps.len(), 1);
        let step = &result.steps[0];
        assert_eq!(
            (step.step, step.ok, step.error_kind),
            ("save", false, Some(Kind::Credentials))
        );
        assert_eq!(
            step.error.as_deref(),
            Some("the credential store could not keep the password")
        );
    });
}
