use super::{
    field, hex_bytes, missing, random,
    state::{Record, Storage},
};
use crate::net::vault::Vault;
use folio_collab_proto::{device::DeviceKeys, key_file};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Transfer {
    generation: [u8; 16],
    awaiting: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
struct Credentials {
    project: [u8; 16],
    space: [u8; 16],
    generation: [u8; 16],
    host: Vec<u8>,
    invitations: BTreeMap<String, ([u8; 32], [u8; 32])>,
}

fn outside(root: &Path, file: &Path, existing: bool) -> io::Result<PathBuf> {
    if !file.is_absolute() {
        return Err(missing());
    }
    let path = if existing {
        file.canonicalize()?
    } else {
        file.parent()
            .ok_or_else(missing)?
            .canonicalize()?
            .join(file.file_name().ok_or_else(missing)?)
    };
    if path.starts_with(root.canonicalize()?) {
        return Err(io::Error::other(
            "프로젝트 폴더 밖의 키 파일을 선택하십시오.",
        ));
    }
    Ok(path)
}

pub(super) fn check_machine(vault: &Vault, record: &Record) -> io::Result<()> {
    if vault.transfer_marker(true)?.is_some()
        || vault.transfer_marker(false)?.as_deref()
            != record.transfer.as_ref().map(|t| t.generation.as_slice())
    {
        return Err(io::Error::other(
            "이 협업 공간의 호스트가 다른 기기로 이전되었습니다.",
        ));
    }
    Ok(())
}

pub(super) fn export(s: &mut Storage, root: &Path, req: &Value) -> io::Result<Value> {
    s.usable()?;
    let path = outside(root, Path::new(field(req, "path")?), false)?;
    let generation = random()?;
    let vault = s.vault();
    let mut invitations = BTreeMap::new();
    for person in s.record.state.space.people.keys() {
        invitations.insert(person.clone(), vault.load_invitation(&hex_bytes(person)?)?);
    }
    let credentials = Credentials {
        project: s.project,
        space: s.record.space,
        generation,
        host: vault.host_seeds()?.ok_or_else(missing)?,
        invitations,
    };
    let bytes = key_file::encrypt(
        field(req, "password")?.as_bytes(),
        &serde_json::to_vec(&credentials)?,
    )?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    // A copied key file is valid only against the generation committed below.
    s.update(|r| {
        r.transfer = Some(Transfer {
            generation,
            awaiting: r
                .state
                .space
                .devices
                .iter()
                .filter(|(_, d)| d.allowed)
                .map(|(id, _)| id.clone())
                .collect(),
        });
        r.log(
            &r.state.space.host.clone(),
            "hostTransferred",
            &folio_project::util::hex(&generation),
        );
        Ok(())
    })?;
    s.healthy = false;
    s.vault().mark_transfer(true, &generation)?;
    Ok(json!({"exported":true}))
}

pub(super) fn import(
    root: &Path,
    file: &Path,
    password: &str,
    vault: &Vault,
    project: &[u8; 16],
    record: &Record,
) -> io::Result<()> {
    let path = outside(root, file, true)?;
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(missing());
    }
    let mut bytes = Vec::new();
    file.take(key_file::LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let c: Credentials = serde_json::from_slice(&key_file::decrypt(password.as_bytes(), &bytes)?)?;
    if c.project != *project
        || c.space != record.space
        || record
            .transfer
            .as_ref()
            .is_none_or(|t| t.generation != c.generation)
        || vault.transfer_marker(true)?.is_some()
        || c.host.len() != 64
        || c.invitations.keys().ne(record.state.space.people.keys())
    {
        return Err(missing());
    }
    let keys = DeviceKeys::restore(&c.host[..32], &c.host[32..])?;
    if folio_project::util::hex(&keys.pin().fingerprint()) != record.state.space.host {
        return Err(missing());
    }
    if let Some(existing) = vault.host_seeds()? {
        if existing != c.host {
            return Err(missing());
        }
        return check_machine(vault, record);
    }
    for (person, (_, ticket)) in &c.invitations {
        let hash = hex_bytes(&folio_project::hash::sha256_bytes(ticket))?;
        if record.tickets.get(person) != Some(&Some(hash)) {
            return Err(missing());
        }
        hex_bytes::<16>(person)?;
    }
    for (person, (key, ticket)) in c.invitations {
        vault.save_invitation(&hex_bytes(&person)?, &key, &ticket)?;
    }
    vault.mark_transfer(false, &c.generation)?;
    vault.import_host(&c.host)
}

impl Record {
    pub(super) fn host_change(&self, device: &str) -> Option<String> {
        self.transfer
            .as_ref()
            .filter(|t| t.awaiting.contains(device))
            .map(|t| folio_project::util::hex(&t.generation))
    }
}
pub(super) fn confirm(s: &mut Storage, device: &str, req: &Value) -> io::Result<Value> {
    let generation = hex_bytes::<16>(field(req, "generation")?)?;
    let transfer = s
        .record
        .transfer
        .as_ref()
        .filter(|t| t.generation == generation)
        .ok_or_else(missing)?;
    if transfer.awaiting.contains(device) {
        s.update(|r| {
            r.transfer
                .as_mut()
                .ok_or_else(missing)?
                .awaiting
                .remove(device);
            r.log(
                device,
                "hostTransferConfirmed",
                &folio_project::util::hex(&generation),
            );
            Ok(())
        })?;
    }
    Ok(json!({"confirmed":true}))
}
