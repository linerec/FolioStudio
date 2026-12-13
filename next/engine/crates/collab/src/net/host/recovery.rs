use super::state::Record;
use crate::{
    model::receive::{Ledger, Receipt},
    store::{blobs::Digest, journal::Journal},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

/// The host profile retains the two checkpoints it compared when opening a restored project.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Recovery {
    incident: Option<Digest>,
    expected: BTreeMap<Digest, Digest>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Received {
    pub incident: Digest,
    pub document: String,
    pub object: String,
    pub time: u64,
}

impl Recovery {
    pub(super) fn observe(journal: &Journal, old: &Record, recent: &Record) -> io::Result<()> {
        if old.space != recent.space || old.revision >= recent.revision {
            return Ok(());
        }
        let mut expected = BTreeMap::new();
        for (before, after) in [
            (&old.state.ledger, &recent.state.ledger),
            (&old.state.layout.ledger, &recent.state.layout.ledger),
        ] {
            for (key, item) in &after.receipts {
                if !before.receipts.contains_key(key)
                    && matches!(item.receipt, Receipt::Accepted(_))
                {
                    expected.insert(key.clone(), item.fingerprint.clone());
                }
            }
        }
        let incident = Digest::of(&serde_json::to_vec(&(
            old.revision,
            &old.checkpoint,
            recent.revision,
            &recent.checkpoint,
        ))?);
        journal.save_recovery(&Self {
            incident: Some(incident),
            expected,
        })
    }

    pub(super) fn received(
        &self,
        next: &mut Record,
        device: &str,
        request: &str,
        document: &str,
        object: &str,
        receipt: &Receipt,
        layout: bool,
    ) -> io::Result<()> {
        let Some(incident) = &self.incident else {
            return Ok(());
        };
        if !matches!(receipt, Receipt::Accepted(_) | Receipt::Already(_)) {
            return Ok(());
        }
        let key = Digest::of(&serde_json::to_vec(&(
            &next.state.space.id,
            device,
            request,
        ))?);
        let ledger: &Ledger = if layout {
            &next.state.layout.ledger
        } else {
            &next.state.ledger
        };
        if let Some(expected) = self.expected.get(&key) {
            if ledger
                .receipts
                .get(&key)
                .is_some_and(|item| item.fingerprint == *expected)
            {
                next.received_again
                    .retain(|_, row| &row.incident == incident);
                next.received_again.entry(key).or_insert_with(|| Received {
                    incident: incident.clone(),
                    document: document.into(),
                    object: object.into(),
                    time: super::now(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn list(&self, record: &Record, document: &str) -> serde_json::Value {
        let mut rows: Vec<_> = record
            .received_again
            .iter()
            .filter(|(_, row)| {
                Some(&row.incident) == self.incident.as_ref() && row.document == document
            })
            .collect();
        rows.sort_by_key(|(_, row)| std::cmp::Reverse(row.time));
        serde_json::json!({"detected": self.incident.is_some(), "changes": rows.into_iter().map(|(id,row)|
            serde_json::json!({"id":id,"object":row.object,"time":row.time})).collect::<Vec<_>>()})
    }
}
