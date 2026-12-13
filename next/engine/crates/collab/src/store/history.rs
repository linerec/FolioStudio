//! Replay checkpoints saved with the space. Object contents live in the project history.
use folio_history::{EventRecord, Hash, Revision, Version};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
pub struct Trail {
    pub(crate) activity_count: usize,
    pub(crate) heads: BTreeMap<String, (u64, Hash)>,
    pub(crate) pending: Vec<EventRecord>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Milestones {
    pub(crate) waiting: BTreeMap<String, Revision>,
    pub(crate) sealed: BTreeMap<String, Hash>,
    pub(crate) heads: BTreeMap<String, (u64, Hash)>,
    pub(crate) pending: Vec<Version>,
}
