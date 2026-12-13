//! Closed spaces receive document edits into a separate journal, outside document replay.
mod proof;
mod review;
mod decision;
mod proposal;
use super::{document, field, late_assets, mail, missing, state, transfer};
use crate::{
    net::{
        mail_asset::Transfer,
        participant::RegionalRelays,
        vault::{Secrets, Vault},
    },
    store::{blobs::Digest, journal::Journal, state::InboxEntry},
};
use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    envelope::Address,
    frame::CHUNK_BYTES,
    relay::{
        Host,
        mail::{Entry, OWNER_MAILBOX, Reply, Request},
    },
    tls,
};
use folio_project::util::hex;
use serde_json::{Value, json};
use std::{fs, io, path::Path, time::Duration};
use tokio::runtime::Handle;

pub(in crate::net) fn command(
    rt: &Handle,
    root: &Path,
    settings: &Path,
    secrets: &dyn Secrets,
    request: &Value,
    collect: bool,
    routes: Option<RegionalRelays>,
) -> io::Result<Value> {
    // Collection and creation of the next space must agree on the active marker.
    let _lease = if collect {
        let path = folio_project::paths::checked_project_path(root, ".folio/collab/writer.lock")
            .map_err(io::Error::other)?;
        let file = fs::OpenOptions::new().read(true).write(true).open(path)?;
        file.try_lock().map_err(io::Error::other)?;
        Some(file)
    } else {
        None
    };
    let Some((latest, latest_journal)) = state::current(root, settings)? else {
        return Ok(Value::Null);
    };
    // An earlier closed space of this project can still receive late changes on its relay mailbox.
    let wanted = request.get("space").and_then(Value::as_str).filter(|name| *name != latest.state.space.id);
    let older = if wanted.is_none() && !collect {
        state::closed_spaces(root, settings, &latest.state.space.id)?
            .into_iter()
            .filter_map(|(record, journal)| {
                let row = summary(secrets, root, &record, &journal).ok()?;
                (record.relay_used || row["count"].as_u64() > Some(0)).then_some(row)
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let (record, journal) = match wanted {
        Some(name) => state::closed_space(root, settings, name)?,
        None => (latest, latest_journal),
    };
    if !record.closed {
        return Ok(if older.is_empty() {
            Value::Null
        } else {
            json!({"space":null,"count":0,"relay":false,"older":older})
        });
    }
    let keys = host_keys(secrets, root, &record)?;
    let mut result = json!({"space":record.state.space.id,"count":journal.late_count()?,"assets":journal.late_asset_usage()?.0,"relay":record.relay_used});
    if !older.is_empty() {
        result["older"] = json!(older);
    }
    if collect {
        if field(request, "space")? != record.state.space.id || !record.relay_used {
            return Err(missing());
        }
        let routes = routes.ok_or_else(missing)?;
        let uri = routes.endpoints.get(&record.region).ok_or_else(missing)?;
        let cursor = request
            .get("cursor")
            .map(|v| v.as_i64().filter(|c| *c >= 0).ok_or_else(missing))
            .transpose()?
            .unwrap_or(0);
        let next = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let socket = tls::dial(uri, routes.tls).await?;
                let mut host = Host::connect(socket, record.space, &keys).await?;
                collect_page(&mut host, &keys, &record, &journal, cursor).await
            })
            .await?
        })?;
        result["cursor"] = json!(next);
        result["count"] = json!(journal.late_count()?);
        result["assets"] = json!(journal.late_asset_usage()?.0);
    }
    Ok(result)
}

/// This device's keys for a closed space it hosted.
fn host_keys(secrets: &dyn Secrets, root: &Path, record: &state::Record) -> io::Result<DeviceKeys> {
    let project = state::project_id(root)?;
    let vault = Vault::new(secrets, &project, &record.space);
    transfer::check_machine(&vault, record)?;
    let keys = vault.device(None)?;
    if record.state.space.host != hex(&keys.pin().fingerprint()) {
        return Err(missing());
    }
    Ok(keys)
}

fn summary(secrets: &dyn Secrets, root: &Path, record: &state::Record, journal: &Journal) -> io::Result<Value> {
    host_keys(secrets, root, record)?;
    Ok(json!({"space":record.state.space.id,"count":journal.late_count()?,"assets":journal.late_asset_usage()?.0,"relay":record.relay_used}))
}

async fn collect_page(
    host: &mut Host,
    keys: &DeviceKeys,
    record: &state::Record,
    journal: &Journal,
    cursor: i64,
) -> io::Result<Option<i64>> {
    let Reply::Entries(entries) = host.mail(Request::Pending(cursor)).await? else {
        return Err(missing());
    };
    // Serve one bounded batch. The next scan starts at zero to retry unacknowledged records.
    // Document changes come first so an asset file deposited before its change in the same
    // batch already finds the change that uses it.
    let mut last = None;
    let mut files = Vec::new();
    for entry in entries.iter().take(8) {
        last = Some(entry.cursor);
        if entry.bytes <= 32 || entry.bytes > crate::net::mail_asset::MAX_BYTES * 2 {
            continue;
        }
        let Reply::Chunk(bytes) = host
            .mail(Request::Read {
                cursor: entry.cursor,
                offset: 0,
            })
            .await?
        else {
            return Err(missing());
        };
        if let Ok(Some(file)) = asset_offer(keys, record, entry, &bytes) {
            files.push((entry, file, bytes));
            continue;
        }
        if entry.bytes > mail::DOCUMENT_MAIL_BYTES {
            continue;
        }
        // A change larger than one envelope arrives as sealed pieces in several relay chunks.
        let bytes = if (bytes.len() as u64) < entry.bytes && bytes.len() == CHUNK_BYTES {
            mail::read_whole(host, entry, bytes).await?
        } else {
            bytes
        };
        let Ok((key, edit)) = verified(keys, record, entry, &bytes) else {
            continue;
        };
        let (ledger, fingerprint) = match &edit {
            InboxEntry::Object(m) => (
                &record.state.ledger,
                m.change.fingerprint(m.review_overlap)?,
            ),
            InboxEntry::Layout(m) => (
                &record.state.layout.ledger,
                Digest::of(&serde_json::to_vec(&m.layout)?),
            ),
        };
        match ledger.receipts.get(&key) {
            Some(old) if old.fingerprint != fingerprint => continue,
            Some(_) => (),
            None => {
                journal.keep_late(&key, &edit)?;
                proof::save(journal, &key, entry, &bytes)?;
            }
        }
        if !matches!(
            host.mail(Request::Acknowledge(entry.cursor)).await?,
            Reply::Acknowledged
        ) {
            return Err(missing());
        }
    }
    if !files.is_empty() {
        let late = journal.late_entries()?;
        for (entry, file, wire) in files {
            let key = proof::file_key(&file.device, &file.transfer)?;
            if !keep_asset(host, keys, record, journal, &late, entry, file).await.unwrap_or(false) {
                continue;
            }
            proof::save(journal, &key, entry, &wire)?;
            if !matches!(
                host.mail(Request::Acknowledge(entry.cursor)).await?,
                Reply::Acknowledged
            ) {
                return Err(missing());
            }
        }
    }
    Ok(last.filter(|_| entries.len() >= 8))
}

/// One opened asset transfer from the relay: its sender, the signed offer and the opened
/// first chunk.
struct AssetFile {
    device: String,
    pin: DevicePin,
    address: Address,
    transfer: Transfer,
    first: Vec<u8>,
}

/// Opens the first chunk of an entry. `Some` when it is an asset transfer of an allowed device.
fn asset_offer(
    keys: &DeviceKeys,
    record: &state::Record,
    entry: &Entry,
    bytes: &[u8],
) -> io::Result<Option<AssetFile>> {
    let device = hex(bytes.get(..32).ok_or_else(missing)?);
    let person = hex(&entry.sender);
    let space = &record.state.space;
    if record.host_change(&device).is_some()
        || !space
            .devices
            .get(&device)
            .is_some_and(|d| d.allowed && d.person == person)
    {
        return Err(missing());
    }
    let pin = record.pin(&device)?;
    let address = Address {
        space: record.space,
        sender: entry.sender,
        recipient: OWNER_MAILBOX,
        message: entry.message,
    };
    let first = address.open(keys, &pin, &bytes[32..])?;
    if !Transfer::is_asset(&first) {
        return Ok(None);
    }
    let (transfer, _, _) = Transfer::unpack(&first, 0)?;
    Ok(Some(AssetFile { device, pin, address, transfer, first }))
}

struct Relay<'a> {
    host: &'a mut Host,
    keys: &'a DeviceKeys,
    entry: &'a Entry,
    file: &'a AssetFile,
}
impl late_assets::Chunks for Relay<'_> {
    async fn open(&mut self, wire_offset: u64) -> io::Result<Vec<u8>> {
        let Reply::Chunk(wire) = self
            .host
            .mail(Request::Read {
                cursor: self.entry.cursor,
                offset: wire_offset,
            })
            .await?
        else {
            return Err(missing());
        };
        if wire.get(..32) != Some(self.file.pin.fingerprint().as_slice()) {
            return Err(missing());
        }
        self.file.address.open(self.keys, &self.file.pin, &wire[32..])
    }
}

/// Keeps one late asset file when a kept late change uses it. `Ok(true)` acknowledges it.
async fn keep_asset(
    host: &mut Host,
    keys: &DeviceKeys,
    record: &state::Record,
    journal: &Journal,
    late: &[InboxEntry],
    entry: &Entry,
    file: AssetFile,
) -> io::Result<bool> {
    let person = hex(&entry.sender);
    match late_assets::admit(record, journal, late, &person, &file.device, &file.transfer, entry.bytes)? {
        late_assets::Admission::Unreferenced => Ok(false),
        late_assets::Admission::Kept => Ok(true),
        late_assets::Admission::Receive(path) => {
            let mut chunks = Relay { host, keys, entry, file: &file };
            late_assets::receive(&mut chunks, &file.first, &file.transfer, &path).await?;
            Ok(true)
        }
    }
}

fn verified(
    keys: &DeviceKeys,
    record: &state::Record,
    entry: &Entry,
    bytes: &[u8],
) -> io::Result<(Digest, InboxEntry)> {
    if bytes.len() as u64 != entry.bytes {
        return Err(missing());
    }
    let device = hex(bytes.get(..32).ok_or_else(missing)?);
    let person = hex(&entry.sender);
    let space = &record.state.space;
    if !space.people.contains_key(&person)
        || record.host_change(&device).is_some()
        || !space
            .devices
            .get(&device)
            .is_some_and(|d| d.allowed && d.person == person)
    {
        return Err(missing());
    }
    let pin = record.pin(&device)?;
    let address = Address {
        space: record.space,
        sender: entry.sender,
        recipient: OWNER_MAILBOX,
        message: entry.message,
    };
    let request: Value = serde_json::from_slice(&crate::net::mail_pieces::open(&address, keys, &pin, bytes)?)?;
    if request["cmd"] != "collab.changes.send" {
        return Err(missing());
    }
    let edit = document::inbox_entry(&device, &request)?;
    let grant = document::inbox_assignment(&edit);
    let a = space
        .assignments
        .get(grant)
        .filter(|a| a.active() && a.person == person)
        .ok_or_else(missing)?;
    match &edit {
        InboxEntry::Object(m)
            if m.change.document == a.document
                && record.state.issued_heads(
                    &device,
                    &a.document,
                    &[(m.change.object.clone(), m.change.base.clone())].into(),
                )
                && space
                    .granted
                    .get(grant)
                    .is_some_and(|g| g.contains_key(&m.change.object)) =>
        {
            ()
        }
        InboxEntry::Layout(m)
            if a.permission == crate::model::space::Permission::Layout
                && a.pages.contains(&m.layout.page)
                && record.state.layout.issued_base(space, &device, &m.layout)? =>
        {
            ()
        }
        _ => return Err(missing()),
    }
    let (_, request) = document::inbox_identity(&edit);
    let key = Digest::of(&serde_json::to_vec(&(&space.id, device, request))?);
    Ok((key, edit))
}
