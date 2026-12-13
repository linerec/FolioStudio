use super::{missing, now};
use crate::net::vault::{Secrets, Vault};
use crate::store::{
    journal::{Journal, child},
    state::{Activity, HostState},
};
use folio_collab_proto::device::{DeviceKeys, DevicePin};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path, sync::Arc};

pub(crate) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("보안 난수를 만들 수 없습니다."))?;
    Ok(bytes)
}

pub(crate) fn space_name(bytes: &[u8; 16]) -> String {
    let alphabet = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut bits = 0;
    let mut pending = 0u32;
    let mut name = String::with_capacity(26);
    for byte in bytes {
        pending = (pending << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            name.push(alphabet[((pending >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        name.push(alphabet[((pending << (5 - bits)) & 31) as usize] as char);
    }
    name
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<super::transfer::Transfer>,
    #[serde(default)]
    pub history: crate::store::history::Trail,
    #[serde(default)]
    pub milestones: crate::store::history::Milestones,
    #[serde(default)]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub deleted_assets: BTreeMap<String, crate::store::blobs::Digest>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub received_again: BTreeMap<crate::store::blobs::Digest, super::recovery::Received>,
    pub state: HostState,
    pub space: [u8; 16],
    pub region: String,
    #[serde(default)]
    pub migration: Option<String>,
    #[serde(default)]
    pub tickets: BTreeMap<String, Option<[u8; 32]>>,
    pub revision: u64,
    #[serde(default)]
    pub checkpoint: Option<crate::store::blobs::Digest>,
    #[serde(default)]
    pub saved_part: Option<super::document::SavedPart>,
    #[serde(default)]
    pub closing: bool,
    #[serde(default)]
    pub relay_used: bool,
    #[serde(default)]
    pub font_devices: std::collections::BTreeSet<String>,
    pub closed: bool,
    #[serde(default)]
    pub system_chat: Vec<(String, super::chat::Logged)>,
    #[serde(default)]
    pub chat_receipts: BTreeMap<String, u64>,
    #[serde(default)]
    pub deadlines: BTreeMap<String, u64>,
    #[serde(default)]
    pub lock_versions: BTreeMap<u64, crate::store::blobs::Digest>,
    pub pins: BTreeMap<String, ([u8; 32], [u8; 32])>,
}
impl Record {
    pub(super) fn pin(&self, id: &str) -> io::Result<DevicePin> {
        let (exchange, signing) = self.pins.get(id).ok_or_else(missing)?;
        DevicePin::restore(exchange, signing)
    }
    pub(super) fn for_update(&self) -> io::Result<Self> {
        let mut next: Self = serde_json::from_slice(&serde_json::to_vec(self)?)?;
        next.milestones.pending.clear();
        next.system_chat.clear();
        Ok(next)
    }

    pub(super) fn advance(&mut self, floor: u64) -> io::Result<u64> {
        self.revision = self.revision.checked_add(1).ok_or_else(missing)?.max(floor);
        self.checkpoint = Some(crate::store::blobs::Digest::of(&random::<32>()?));
        Ok(self.revision)
    }

    pub(super) fn check_against(&self, seen: Option<&Self>) -> io::Result<()> {
        if let Some(seen) = seen {
            if self.space != seen.space || self.revision < seen.revision
                || self.revision == seen.revision && serde_json::to_value(self)? != serde_json::to_value(seen)?
            {
                return Err(super::super::rollback());
            }
        }
        Ok(())
    }

    pub(super) fn check_restore(&self, journal: &Journal, seen: Option<&Self>) -> io::Result<()> {
        let result = self.check_against(seen);
        if result.is_err() {
            if let Some(recent) = seen { super::recovery::Recovery::observe(journal, self, recent)?; }
        }
        result
    }

    pub fn log(&mut self, actor: &str, event: &str, target: &str) {
        self.state.activity.push(Activity {
            time: now(),
            actor: actor.into(),
            event: event.into(),
            target: target.into(),
        });
    }
}

/// Read assignment and lock information from the current committed host checkpoint.
pub fn history_space(root: &Path, settings: &Path) -> io::Result<Option<(u64, crate::model::space::Space)>> {
    Ok(current(root, settings)?.and_then(|(record, _)| (!record.closed).then_some((record.revision, record.state.space))))
}

pub(super) fn current(root: &Path, settings: &Path) -> io::Result<Option<(Record, Journal)>> {
    match fs::symlink_metadata(root.join(".folio/collab")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e), Ok(_) => {}
    }
    let marker = folio_project::paths::checked_project_path(root, ".folio/collab/active.json").map_err(io::Error::other)?;
    let bytes = match fs::read(marker) { Ok(b) => b, Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(e) };
    let id = serde_json::from_slice::<[u8; 16]>(&bytes)?;
    let journal = Journal::open(root, settings, &space_name(&id))?;
    let (record, source) = journal.load::<Record>()?;
    if source != crate::store::journal::Source::Current || record.space != id { return Err(missing()); }
    record.check_against(journal.host_checkpoint::<Record>()?.as_ref())?;
    Ok(Some((record, journal)))
}

/// A space name as `space_name` writes it: 26 characters of lowercase base32.
fn is_space_name(name: &str) -> bool {
    name.len() == 26 && name.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// The record of an earlier, closed space of this project. Nothing is created on disk.
pub(super) fn closed_space(root: &Path, settings: &Path, name: &str) -> io::Result<(Record, Journal)> {
    if !is_space_name(name) {
        return Err(missing());
    }
    let dir = folio_project::paths::checked_project_path(root, &format!(".folio/collab/{name}/state.json"))
        .map_err(io::Error::other)?;
    if !fs::symlink_metadata(&dir)?.is_file() {
        return Err(missing());
    }
    let journal = Journal::open(root, settings, name)?;
    let (record, source) = journal.load::<Record>()?;
    if source != crate::store::journal::Source::Current || record.state.space.id != name || !record.closed {
        return Err(missing());
    }
    record.check_against(journal.host_checkpoint::<Record>()?.as_ref())?;
    Ok((record, journal))
}

/// Earlier closed spaces of this project besides `active`, in name order. Unreadable ones are skipped.
pub(super) fn closed_spaces(root: &Path, settings: &Path, active: &str) -> io::Result<Vec<(Record, Journal)>> {
    let dir = folio_project::paths::checked_project_path(root, ".folio/collab").map_err(io::Error::other)?;
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str().filter(|n| is_space_name(n) && *n != active)
            && entry.file_type()?.is_dir()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names.iter().filter_map(|name| closed_space(root, settings, name).ok()).collect())
}

pub(super) fn project_id(root: &Path) -> io::Result<[u8; 16]> {
    let project = folio_project::manifest::load(root).map_err(io::Error::other)?;
    let digest = folio_project::hash::sha256_bytes(project.id().as_bytes());
    super::hex_bytes::<16>(&digest[..32])
}

pub(super) struct Storage {
    pub record: Record,
    pub recovery: super::recovery::Recovery,
    pub(super) journal: Journal,
    pub project: [u8; 16],
    pub secrets: Arc<dyn Secrets>,
    _lease: fs::File,
    pub(super) healthy: bool,
}
impl Storage {
    #[cfg(test)]
    pub fn load(
        root: &Path,
        settings: &Path,
        secrets: Arc<dyn Secrets>,
        create: Option<&str>,
    ) -> io::Result<(Self, DeviceKeys)> {
        Self::open(root, settings, secrets, create, false, None)
    }
    pub fn open(
        root: &Path, settings: &Path, secrets: Arc<dyn Secrets>, create: Option<&str>,
        reopen: bool, key: Option<(&Path, &str)>,
    ) -> io::Result<(Self, DeviceKeys)> {
        let project = project_id(root)?;
        let parent = child(&child(root, ".folio", true)?, "collab", true)?;
        let marker = child(&parent, "active.json", false)?;
        let lease = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(child(&parent, "writer.lock", false)?)?;
        lease.try_lock().map_err(|_| {
            io::Error::other("다른 엔진이 이 프로젝트의 협업 공간을 사용 중입니다.")
        })?;
        let active = match fs::read(&marker) {
            Ok(data) => Some(serde_json::from_slice::<[u8; 16]>(&data)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let mut resume = active;
        if let Some(id) = active {
            let vault = Vault::new(&*secrets, &project, &id);
            if reopen && create.is_some() && (vault.host_seeds()?.is_none() || vault.transfer_marker(true)?.is_some()) {
                resume = None;
            }
        }
        if let Some(id) = resume {
            let mut journal = Journal::open(root, settings, &space_name(&id))?;
            let backup = journal.host_checkpoint::<Record>()?;
            let (mut record, _) = if let Some((prepared, expected)) = journal.prepared::<Record>()? {
                let stamp = prepared.saved_part.as_ref().ok_or_else(missing)?;
                let disk = stamp.on_disk(root)?;
                if disk == expected {
                    prepared.check_restore(&journal, backup.as_ref())?;
                } else {
                    journal.load::<Record>()?.0.check_restore(&journal, backup.as_ref())?;
                }
                journal.recover_document::<Record>(&disk)?
            } else {
                journal.load::<Record>()?
            };
            record.check_restore(&journal, backup.as_ref())?;
            if record.closed { super::cleanup::schedule(&record,&journal)?; }
            if !record.closed {
                let vault = Vault::new(&*secrets, &project, &id);
                if let Some((file, password)) = key {
                    super::transfer::import(root, file, password, &vault, &project, &record)?;
                }
                super::transfer::check_machine(&vault, &record)?;
            }
            record.milestones.flush(&journal.history)?;
            record.flush_system_chat(&mut journal)?;
            record.milestones.check(&journal.history)?;
            record.history.flush(&journal.history)?;
            let mut recovered = false;
            if !record.closed {
                let vault = Vault::new(&*secrets, &project, &id);
                for person in record.state.space.people.keys() {
                    if !record.tickets.contains_key(person) {
                        let (_, ticket) = vault.load_invitation(&super::hex_bytes(person)?)?;
                        record.tickets.insert(
                            person.clone(),
                            Some(super::hex_bytes(&folio_project::hash::sha256_bytes(
                                &ticket,
                            ))?),
                        );
                        recovered = true;
                    }
                }
            }
            for room in record.state.rooms.keys().cloned().collect::<Vec<_>>() {
                for logged in journal.read_chat::<super::chat::Logged>(&room)? {
                    if logged.entry.seq > record.state.rooms[&room].sequence() {
                        record.remember(&room, &logged);
                        record
                            .state
                            .rooms
                            .get_mut(&room)
                            .ok_or_else(missing)?
                            .fold(logged.entry)?;
                        recovered = true;
                    }
                }
            }
            if recovered {
                record.advance(0)?;
                journal.save(&record.state.space.host, record.revision, &record)?;
            }
            if record.space != id {
                return Err(missing());
            }
            if !record.closed {
                if create.is_some() {
                    return Err(io::Error::other("이 프로젝트에 이미 협업 공간이 있습니다."));
                }
                let keys = Vault::new(&*secrets, &project, &id).device(None)?;
                if record.state.space.host != folio_project::util::hex(&keys.pin().fingerprint()) {
                    return Err(missing());
                }
                return Ok((
                    Self {
                        record,
                        recovery: journal.recovery()?,
                        journal,
                        project,
                        secrets,
                        _lease: lease,
                        healthy: true,
                    },
                    keys,
                ));
            }
        }
        let region = create.ok_or_else(missing)?;
        let id = random()?;
        let vault = Vault::new(&*secrets, &project, &id);
        let mut journal = Journal::open(root, settings, &space_name(&id))?;
        let keys = vault.create_device(None)?;
        let host = folio_project::util::hex(&keys.pin().fingerprint());
        let mut record = Record {
            transfer: None,
            history: Default::default(),
            milestones:Default::default(),
            deleted_assets: Default::default(),
            received_again: Default::default(),
            state: HostState::default(),
            space: id,
            region: region.into(),
            migration: None,
            tickets: Default::default(),
            revision: 1,
            checkpoint: Some(crate::store::blobs::Digest::of(&random::<32>()?)),
            saved_part: None,
            closing: false,
            relay_used: false,
            font_devices:Default::default(),
            closed: false,
            pins: BTreeMap::new(),
            lock_versions: Default::default(),
            chat_receipts: Default::default(),
            system_chat: Vec::new(),
            deadlines: Default::default(),
        };
        record.state.space.id = space_name(&id);
        record.state.space.host = host.clone();
        record.log(&host, "spaceCreated", &space_name(&id));
        record.stage_history(&keys, None)?;
        journal.save(&host, 1, &record)?;
        record.history.flush(&journal.history)?;
        folio_project::atomic::write_bytes(&marker, &serde_json::to_vec(&id)?)?;
        Ok((
            Self {
                record,
                recovery: Default::default(),
                journal,
                project,
                secrets,
                _lease: lease,
                healthy: true,
            },
            keys,
        ))
    }
    pub fn vault(&self) -> Vault<'_> {
        Vault::new(&*self.secrets, &self.project, &self.record.space)
    }
    pub fn usable(&self) -> io::Result<()> {
        if self.record.closed || !self.healthy {
            Err(missing())
        } else {
            Ok(())
        }
    }
    pub fn update<T>(&mut self, f: impl FnOnce(&mut Record) -> io::Result<T>) -> io::Result<T> {
        self.update_journal(|record, _| f(record))
    }
    pub fn update_journal<T>(
        &mut self,
        f: impl FnOnce(&mut Record, &mut Journal) -> io::Result<T>,
    ) -> io::Result<T> {
        self.usable()?;
        let mut next = self.record.for_update()?;
        let result = f(&mut next, &mut self.journal)?;
        next.advance(0)?;
        next.stage_history(&self.vault().device(None)?, None)?;
        self.healthy = false;
        self.journal
            .save(&next.state.space.host, next.revision, &next)?;
        self.install(next)?;
        Ok(result)
    }
    pub(super) fn install(&mut self, next: Record) -> io::Result<()> {
        self.record = next;
        self.record.flush_system_chat(&mut self.journal)?;
        self.record.milestones.flush(&self.journal.history)?;
        self.record.history.flush(&self.journal.history)?;
        self.healthy = true;
        Ok(())
    }
    pub fn pin(&self, id: &str) -> io::Result<DevicePin> {
        self.record.pin(id)
    }
}
