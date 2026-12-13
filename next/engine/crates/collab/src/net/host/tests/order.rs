use super::*;
use crate::{model::versions::Submission, net::vault::{Secrets, Vault}};
use folio_history::{Revision, VERSION_DOMAIN, signing_bytes};

/// Deliver both requests through the authenticated peer handler. Discard the seal
/// reply after the durable commit, at the same boundary as a broken connection.
pub(super) fn lose_seal_reply(
    host: &Running, enrollment: &Path, secrets: &dyn Secrets,
    space: [u8; 16], person: [u8; 16], request: &Value,
) -> Value {
    let project = folio_project::manifest::load(enrollment).unwrap();
    let digest = folio_project::hash::sha256_bytes(project.id().as_bytes());
    let scope = hex_bytes(&digest[..32]).unwrap();
    let keys = Vault::new(secrets, &scope, &space).device(Some(&person)).unwrap();
    let device = folio_project::util::hex(&keys.pin().fingerprint());
    let document = request["document"].as_str().unwrap();
    let mut submission = Submission {
        assignment: request["assignment"].as_str().unwrap().into(),
        memo: request["memo"].as_str().unwrap().into(),
        versions: serde_json::from_value(request["versions"].clone()).unwrap(),
        device: device.clone(),
        signature: Vec::new(),
    };
    submission.signature = keys.sign(&submission.signed_bytes(&space_name(&space), document).unwrap()).to_vec();
    let submit = json!({"cmd":"collab.submit","document":document,"submission":submission});
    let peer = |req| host.shared.peer(&folio_project::util::hex(&person), &device, req).unwrap();
    let first = peer(&submit);
    let challenge: Revision = serde_json::from_value(first["challenge"].clone()).unwrap();
    let signature = keys.sign(&signing_bytes(VERSION_DOMAIN, &challenge).unwrap()).to_vec();
    let seal = json!({"cmd":"history.seal","version":first["version"],"signature":signature});
    drop(peer(&seal));
    let retry = peer(&submit);
    assert_eq!(retry, json!({"version":first["version"],"number":1}));
    assert_eq!(peer(&seal), retry);
    let store = host.shared.storage().unwrap();
    assert_eq!(store.record.state.submissions.entries.len(), 1);
    assert_eq!(store.journal.history.referenced_versions(document).unwrap().len(), 1);
    assert!(store.record.milestones.waiting.is_empty());
    drop(store);
    submission.versions.insert("u1".into(), crate::store::blobs::Digest::of(b"next version"));
    submission.signature = keys.sign(&submission.signed_bytes(&space_name(&space), document).unwrap()).to_vec();
    json!({"cmd":"collab.submit","document":document,"submission":submission})
}
