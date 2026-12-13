use super::*;
use crate::DbError;
use std::cell::RefCell;

#[test]
fn failed_read_reports_the_store_error_and_cleans_up() {
    let calls = RefCell::new(Vec::new());
    let value = Secret::new("test");
    let steps = check_entry(
        &value,
        |_| {
            calls.borrow_mut().push("save");
            Ok(())
        },
        || {
            calls.borrow_mut().push("load");
            Err(DbError::unsupported("read unavailable"))
        },
        || {
            calls.borrow_mut().push("remove");
            Ok(())
        },
    );
    assert_eq!(calls.into_inner(), ["save", "load", "remove"]);
    assert_eq!(
        steps.iter().map(|s| (s.step, s.ok)).collect::<Vec<_>>(),
        [("save", true), ("read", false)]
    );
    assert_eq!(steps[1].error_kind, Some(Kind::Unsupported));
    assert_eq!(steps[1].error.as_deref(), Some("read unavailable"));
}

#[test]
fn failed_remove_retries_cleanup_without_overwriting_the_first_error() {
    let entry = RefCell::new(None);
    let value = Secret::new("test");
    let mut reads = 0;
    let mut removals = 0;
    let steps = check_entry(
        &value,
        |secret| {
            entry.replace(Some(secret.clone()));
            Ok(())
        },
        || {
            reads += 1;
            Ok(entry.borrow().clone())
        },
        || {
            removals += 1;
            if removals == 1 {
                return Err(DbError::new(Kind::Credentials, "remove unavailable"));
            }
            entry.take();
            Ok(())
        },
    );
    assert_eq!((reads, removals), (1, 2));
    assert!(entry.into_inner().is_none());
    assert_eq!(
        steps.iter().map(|s| (s.step, s.ok)).collect::<Vec<_>>(),
        [("save", true), ("read", true), ("remove", false)]
    );
    assert_eq!(steps[2].error_kind, Some(Kind::Credentials));
    assert_eq!(steps[2].error.as_deref(), Some("remove unavailable"));
}

#[test]
fn a_value_still_present_after_removal_fails_the_gone_step() {
    let value = Secret::new("test");
    let mut removals = 0;
    let steps = check_entry(
        &value,
        |_| Ok(()),
        || Ok(Some(value.clone())),
        || {
            removals += 1;
            Ok(())
        },
    );
    assert_eq!(removals, 2);
    assert_eq!(
        steps.iter().map(|s| (s.step, s.ok)).collect::<Vec<_>>(),
        [("save", true), ("read", true), ("remove", true), ("gone", false)]
    );
    assert_eq!(steps[3].error_kind, Some(Kind::Credentials));
    assert_eq!(
        steps[3].error.as_deref(),
        Some("the credential store gave a wrong answer at 'gone'")
    );
}
