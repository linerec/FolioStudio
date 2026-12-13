use super::{
    receive::{Conflict, ConflictKind, Ledger},
    replica::Fingerprints,
    space::{Event, Space},
};
use crate::store::blobs::{BlobStore, Digest, verified};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Submission {
    pub assignment: String,
    pub device: String,
    pub versions: Fingerprints,
    pub memo: String,
    pub signature: Vec<u8>,
}
impl Submission {
    pub fn receipt_id(&self, space:&str, document:&str)->io::Result<Digest> {
        Ok(Digest::of(&serde_json::to_vec(&(space,document,&self.assignment,&self.versions))?))
    }
    pub fn signed_bytes(&self, space: &str, doc: &str) -> io::Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "FolioStudio/submission/v1",
            space,
            doc,
            &self.assignment,
            &self.device,
            &self.versions,
            &self.memo,
        ))?)
    }
}
#[derive(Serialize, Deserialize)]
pub struct SubmittedVersion {
    pub assignment: String,
    pub number: u64,
    pub version: Digest,
    pub device: String,
    pub time: u64,
    pub pages: BTreeMap<String, Digest>,
    pub warnings: Vec<String>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Submissions {
    pub entries: BTreeMap<Digest, SubmittedVersion>,
}
impl Submissions {
    /// The host obtains the registered public key and authoritative object versions
    /// inside its document queue. Only the host supplies previews and warnings.
    pub fn record(
        &mut self,
        space: &mut Space,
        submission: &Submission,
        current: &Fingerprints,
        registered_key: &[u8; 32],
        time: u64,
        pages: BTreeMap<String, Digest>,
        warnings: Vec<String>,
        store: &mut dyn BlobStore,
    ) -> io::Result<Digest> {
        let a = space
            .assignments
            .get(&submission.assignment)
            .ok_or_else(|| invalid("unknownAssignment"))?;
        if submission.memo.len() > 8192
            || !space
                .devices
                .get(&submission.device)
                .is_some_and(|d| d.allowed && d.person == a.person)
        {
            return Err(invalid("submissionDevice"));
        }
        let msg = submission.signed_bytes(&space.id, &a.document)?;
        let provider = rustls::crypto::ring::default_provider();
        let signature = provider
            .signature_verification_algorithms
            .mapping
            .iter()
            .find(|(s, _)| *s == rustls::SignatureScheme::ED25519)
            .and_then(|(_, algs)| algs.first());
        if !signature.is_some_and(|alg| {
            alg.verify_signature(registered_key, &msg, &submission.signature)
                .is_ok()
        }) {
            return Err(invalid("invalidSubmissionSignature"));
        }
        let key = submission.receipt_id(&space.id, &a.document)?;
        if self.entries.contains_key(&key) {
            return Ok(key);
        }
        if space.locks.contains(&super::space::Lock::Assignment(submission.assignment.clone())) {
            return Err(invalid("assignmentLocked"));
        }
        let owned = space
            .owners
            .get(&a.document)
            .into_iter()
            .flatten()
            .filter(|(_, owner)| **owner == submission.assignment);
        let mut versions = Fingerprints::new();
        for (id, _) in owned {
            let hash = current
                .get(id)
                .ok_or_else(|| invalid("pendingSubmissionChanges"))?;
            versions.insert(id.clone(), hash.clone());
        }
        if versions != submission.versions || !pages.keys().all(|p| a.pages.contains(p)) {
            return Err(invalid("pendingSubmissionChanges"));
        }
        for h in versions.values().chain(pages.values()) {
            verified(store, h)?;
        }
        let mut next = a.clone();
        next.transition(Event::Submit).map_err(invalid)?;
        let version = store.put(&serde_json::to_vec(submission)?)?;
        let number = self
            .entries
            .values()
            .filter(|v| v.assignment == submission.assignment)
            .count() as u64
            + 1;
        self.entries.insert(
            key.clone(),
            SubmittedVersion {
                number,
                version,
                device: submission.device.clone(),
                time,
                pages,
                warnings,
                assignment: submission.assignment.clone(),
            },
        );
        space
            .assignments
            .insert(submission.assignment.clone(), next);
        Ok(key)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Choice {
    KeepHost,
    AcceptIncoming,
    KeepBoth,
    RestoreAndAccept,
    /// 16-4: bring back the deleted page as it was at the participant's base, without the
    /// submitted layout commands, which stay with the conflict for review.
    RestoreBase,
}
impl Choice {
    pub fn permitted(self, kind: &ConflictKind) -> bool {
        match self {
            Choice::KeepHost => true,
            Choice::AcceptIncoming => matches!(
                kind,
                ConflictKind::Concurrent | ConflictKind::Locked | ConflictKind::AssignmentEnded
            ),
            Choice::KeepBoth => matches!(
                kind,
                ConflictKind::Concurrent | ConflictKind::AssignmentEnded
            ),
            Choice::RestoreAndAccept => matches!(
                kind,
                ConflictKind::DeletedObject | ConflictKind::DeletedPage
            ),
            Choice::RestoreBase => matches!(kind, ConflictKind::DeletedPage),
        }
    }
}
#[derive(Serialize, Deserialize)]
pub struct Decision {
    pub choice: Choice,
    pub time: u64,
    pub previous: Option<Digest>,
    pub result: Option<Digest>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Decisions {
    pub entries: BTreeMap<Digest, Decision>,
}
impl Decisions {
    /// apply is a single atomic host edit. Deleted pages/objects require explicit
    /// restoration; a normal acceptance can never resurrect an entity.
    pub fn resolve(
        &mut self,
        space: &Space,
        actor: &str,
        ledger: &Ledger,
        id: &Digest,
        choice: Choice,
        current: Option<Digest>,
        time: u64,
        blobs: &dyn BlobStore,
        apply: impl FnOnce(&Conflict, Choice, &[u8]) -> io::Result<()>,
    ) -> io::Result<&Decision> {
        if actor != space.host {
            return Err(invalid("hostRequired"));
        }
        if self.entries.contains_key(id) {
            let d = &self.entries[id];
            return if d.choice == choice {
                Ok(d)
            } else {
                Err(invalid("alreadyDecided"))
            };
        }
        let c = ledger
            .conflicts
            .get(id)
            .ok_or_else(|| invalid("unknownConflict"))?;
        if choice != Choice::KeepHost && c.host != current {
            return Err(invalid("conflictHostChanged"));
        }
        if !choice.permitted(&c.kind) {
            return Err(invalid("invalidConflictDecision"));
        }
        if choice != Choice::KeepHost {
            apply(c, choice, &verified(blobs, &c.incoming)?)?;
        }
        let result = if matches!(choice, Choice::AcceptIncoming | Choice::RestoreAndAccept) {
            Some(c.incoming.clone())
        } else {
            current.clone()
        };
        self.entries.insert(
            id.clone(),
            Decision {
                choice,
                time,
                previous: current,
                result,
            },
        );
        Ok(&self.entries[id])
    }
}
