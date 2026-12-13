use super::{missing, space_name, state::Record};
use crate::store::journal::{Journal, Source, child};
use folio_history::{AssetSweep, Hash};
use serde_json::Value;
use std::{collections::BTreeSet, fs, io, path::Path};

fn hashes(value: &Value, keep: &mut BTreeSet<Hash>) {
    match value {
        Value::String(s) => {
            if let Ok(hash) = Hash::try_from(s.clone()) {
                keep.insert(hash);
            }
        }
        Value::Array(items) => {
            for item in items {
                hashes(item, keep);
            }
        }
        Value::Object(items) => {
            for (key, item) in items {
                if let Ok(hash) = Hash::try_from(key.clone()) {
                    keep.insert(hash);
                }
                hashes(item, keep);
            }
        }
        _ => (),
    }
}
pub(super) fn record_roots(record: &Record, journal: &Journal, keep: &mut BTreeSet<Hash>) -> io::Result<()> {
    let mut state = serde_json::to_value(record)?;
    // The old versions set lists candidates, not active references.
    if let Some(history) = state["state"]["asset_history"].as_object_mut() {
        history.remove("versions");
    }
    hashes(&state, keep);
    journal.visit_other_spaces(|other: Record| {
        let retained = serde_json::to_value((&other.state.rooms, &other.state.submissions,
            &other.state.decisions, &other.system_chat, &other.history, &other.milestones))?;
        hashes(&retained, keep);
        Ok(())
    })
}
pub(super) fn schedule(record: &Record, journal: &Journal) -> io::Result<()> {
    let closed = record
        .state
        .activity
        .iter()
        .rev()
        .find(|a| a.event == "spaceClosed")
        .ok_or_else(missing)?
        .time;
    journal
        .history
        .schedule_closed_assets(&record.state.space.id, closed as i64)
}
pub(super) fn active(shared: &super::Shared) -> io::Result<()> {
    let store = shared.storage()?;
    store.usable()?;
    if store.record.closing
        || store.record.closed
        || !store
            .journal
            .history
            .asset_cleanup_due(super::now() as i64)?
    {
        return Ok(());
    }
    shared.files.with_registered_assets(|mut keep| {
        record_roots(&store.record, &store.journal, &mut keep)?;
        store
            .journal
            .history
            .sweep_assets(keep, AssetSweep::Expired, super::now() as i64)?;
        Ok(())
    })
}
pub fn clean_closed_assets(root: &Path, settings: &Path, now: u64) -> io::Result<()> {
    let marker = root.join(".folio/collab/active.json");
    if !marker.try_exists()? {
        return Ok(());
    }
    let dir = child(&child(root, ".folio", true)?, "collab", true)?;
    // An active host must be able to acquire its writer lease while a document opens.
    let id = serde_json::from_slice::<[u8; 16]>(&fs::read(child(&dir, "active.json", false)?)?)?;
    let room = child(&dir, &space_name(&id), true)?;
    let snapshot = fs::read(child(&room, "state.json", false)?)?;
    if !crate::store::journal::decode::<Record>(&snapshot)?.closed {
        return Ok(());
    }
    let file =
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(child(&dir, "writer.lock", false)?)?;
    match file.try_lock() {
        Ok(()) => (),
        Err(fs::TryLockError::WouldBlock) => return Ok(()),
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    let id = serde_json::from_slice::<[u8; 16]>(&fs::read(child(&dir, "active.json", false)?)?)?;
    let j = Journal::open(root, settings, &space_name(&id))?;
    let (record, source) = j.load::<Record>()?;
    if source != Source::Current || record.space != id {
        return Err(missing());
    }
    record.check_against(j.host_checkpoint::<Record>()?.as_ref())?;
    if record.closed {
        schedule(&record, &j)?;
        let mut keep = BTreeSet::new();
        record_roots(&record, &j, &mut keep)?;
        j.history
            .sweep_assets(keep, AssetSweep::Expired, now as i64)?;
    }
    Ok(())
}
