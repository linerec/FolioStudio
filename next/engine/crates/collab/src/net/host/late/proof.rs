//! Keep the sealed delivery, including the address needed to open it again.
//! For assets the signed first chunk authenticates the hash of the entire file.
use super::*;
use crate::net::assets::Receiver;
use crate::store::journal::{child, immutable};
use folio_project::format::Reference;
use std::io::{Read, Seek};

pub(super) fn file_key(device: &str, t: &Transfer) -> io::Result<Digest> {
    key(device, &t.assignment, &t.object, &t.offer.reference)
}

pub(super) fn key(device: &str, grant: &str, object: &str, id: &str) -> io::Result<Digest> {
    Ok(Digest::of(&serde_json::to_vec(&(
        device, grant, object, id,
    ))?))
}

pub(super) fn save(journal: &Journal, key: &Digest, entry: &Entry, wire: &[u8]) -> io::Result<()> {
    let path = child(&journal.late_dir("proofs")?, key.as_str(), false)?;
    // A retry can have a new message id. The journal already checked that the
    // request id still names the same edit. Preserve the first delivery.
    if path.try_exists()? {
        return Ok(());
    }
    immutable(
        &path,
        &[
            entry.sender.as_slice(),
            &entry.message,
            &entry.bytes.to_le_bytes(),
            wire,
        ]
        .concat(),
    )
}

pub(super) fn read(journal: &Journal, key: &Digest) -> io::Result<(Entry, Vec<u8>, u64)> {
    let path = child(&journal.late_dir("proofs")?, key.as_str(), false)?;
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if meta.len() > mail::DOCUMENT_MAIL_BYTES.max(CHUNK_BYTES as u64) + 40 {
        return Err(missing());
    }
    let mut entry = Entry {
        sender: [0; 16],
        message: [0; 16],
        bytes: 0,
        cursor: 0,
    };
    file.read_exact(&mut entry.sender)?;
    file.read_exact(&mut entry.message)?;
    let mut size = [0; 8];
    file.read_exact(&mut size)?;
    entry.bytes = u64::from_le_bytes(size);
    let mut wire = Vec::new();
    file.read_to_end(&mut wire)?;
    let time = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok((entry, wire, time))
}

pub(super) struct Asset {
    transfer: Transfer,
    path: std::path::PathBuf,
}

impl Asset {
    pub(super) fn check(
        keys: &DeviceKeys,
        record: &state::Record,
        journal: &Journal,
        edit: &InboxEntry,
        id: &str,
    ) -> io::Result<Self> {
        let (device, grant, object) = late_assets::target(edit);
        let (entry, wire, _) = read(journal, &key(device, grant, object, id)?)?;
        let file = asset_offer(keys, record, &entry, &wire)?.ok_or_else(missing)?;
        let transfer = file.transfer;
        if file.device != device
            || transfer.offer.reference != id
            || !matches!(
                late_assets::admit(
                    record,
                    journal,
                    std::slice::from_ref(edit),
                    &hex(&entry.sender),
                    device,
                    &transfer,
                    entry.bytes
                )?,
                late_assets::Admission::Kept
            )
        {
            return Err(missing());
        }
        let path = child(&journal.late_assets()?, transfer.offer.hash.as_str(), false)?;
        Ok(Self { transfer, path })
    }
    pub(super) fn preview(&self, root: &Path) -> io::Result<Reference> {
        let offer = &self.transfer.offer;
        let relative = self.path.strip_prefix(root).map_err(io::Error::other)?;
        Ok(serde_json::from_value(
            json!({"id":offer.reference,"kind":"link","sha256":offer.hash,
            "bytes":offer.bytes,"path":relative.to_string_lossy().replace(char::from(92),"/")}),
        )?)
    }

    pub(super) fn hash(&self) -> &Digest {
        &self.transfer.offer.hash
    }

    pub(super) fn publish(
        self,
        root: &Path,
        references: &[Reference],
        replaced: Option<&str>,
    ) -> io::Result<Reference> {
        let offer = self.transfer.offer;
        let stem = replaced
            .filter(|id| self.transfer.replaces.as_deref() == Some(*id))
            .and_then(|id| references.iter().find(|r| r.id == id))
            .and_then(|r| {
                r.path
                    .as_ref()?
                    .file_name()
                    .rsplit_once('.')
                    .map(|(s, _)| s)
            })
            .filter(|s| !s.is_empty());
        let mut reference: Reference = serde_json::from_value(
            json!({"id":offer.reference,"kind":"link","sha256":offer.hash,"bytes":offer.bytes,"originalName":stem}),
        )?;
        let size = offer.bytes;
        let mut receiver = Receiver::open(root, offer, &reference, size)?;
        let mut file = fs::File::open(self.path)?;
        file.seek(io::SeekFrom::Start(receiver.offset()))?;
        let mut chunk = vec![0; CHUNK_BYTES];
        while receiver.offset() < size {
            let n = (size - receiver.offset()).min(CHUNK_BYTES as u64) as usize;
            file.read_exact(&mut chunk[..n])?;
            receiver.append(receiver.offset(), &chunk[..n])?;
        }
        receiver.finish(&mut reference)?;
        Ok(reference)
    }
}
