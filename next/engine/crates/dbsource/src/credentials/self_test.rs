//! Verify one temporary entry in the credential store and report each completed step.

use super::{Kind, Result, SELF_TEST_SERVICE, Secret, StoreInfo, load_in, memory, no_store, platform_store, remove_in, save_in, store_info};
use serde::Serialize;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// One step of the self test.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    /// `save`, `read` (the value read back is the one kept), `remove`, `gone` (nothing is found after removing).
    pub step: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The result of `self_test` (`dbCredentialStoreSelfTest`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfTest {
    pub ok: bool,
    pub store: StoreInfo,
    pub steps: Vec<Step>,
    pub ms: u64,
}

/// Save a temporary entry, read it back, remove it and verify its absence.
pub fn self_test() -> SelfTest { run_on(memory().is_none() && !no_store()) }

pub(super) fn run_on(os: bool) -> SelfTest {
    let start = Instant::now();
    let store = if os { platform_store() } else { store_info() };
    let steps = if store.available {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let account = format!("selftest-{}-{nanos}", std::process::id());
        let value = Secret::new(format!("folio self test 비밀 \"{nanos}\""));
        check_entry(
            &value,
            |secret| save_in(os, SELF_TEST_SERVICE, &account, secret),
            || load_in(os, SELF_TEST_SERVICE, &account),
            || remove_in(os, SELF_TEST_SERVICE, &account),
        )
    } else {
        Vec::new()
    };
    let ok = store.available && steps.len() == 4 && steps.iter().all(|s| s.ok);
    SelfTest { ok, store, steps, ms: start.elapsed().as_millis() as u64 }
}

fn check_entry(
    value: &Secret,
    save: impl FnOnce(&Secret) -> Result<()>,
    mut load: impl FnMut() -> Result<Option<Secret>>,
    mut remove: impl FnMut() -> Result<()>,
) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut record = |step: &'static str, result: Result<bool>| {
        let ok = matches!(result, Ok(true));
        let (error_kind, error) = match result {
            Ok(true) => (None, None),
            Ok(false) => (Some(Kind::Credentials), Some(format!("the credential store gave a wrong answer at '{step}'"))),
            Err(e) => (Some(e.kind), Some(e.message)),
        };
        steps.push(Step { step, ok, error_kind, error });
        ok
    };
    let _ = record("save", save(value).map(|_| true))
        && record("read", load().map(|got| got.as_ref() == Some(value)))
        && record("remove", remove().map(|_| true))
        && record("gone", load().map(|got| got.is_none()));
    // Always try to clean up, including after a failed removal. This attempt is not a reported step.
    let _ = remove();
    steps
}

#[cfg(test)]
mod tests;
