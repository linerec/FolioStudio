//! Each relay chunk is independently sealed by the existing device envelope.
//! Its signed plaintext binds the source offset and the complete immutable offer.
use super::{
    assets::Offer,
    host::{field, missing},
};
use crate::store::{
    blobs::{Digest, publish_verified},
    journal::child,
};
use folio_collab_proto::{
    device::{DeviceKeys, DevicePin},
    envelope::{Address, MAX_CONTENT},
    frame::CHUNK_BYTES,
};
use folio_project::{
    hash::sha256_file,
    paths::{RelPath, checked_project_path},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 4] = b"FSA1";
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;
const DEVICE: usize = 32;
const HEADER: usize = 4 + 2 + 8;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transfer {
    pub offer: Offer,
    pub document: String,
    pub assignment: String,
    pub object: String,
    /// A new version of this reference (8.9): the host stores it under that picture's name.
    /// Older transfers omit it, so their metadata bytes stay the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

impl Transfer {
    pub fn snapshot(root: &Path, source_root: &Path, req: &Value) -> io::Result<Self> {
        let rel = RelPath::parse(field(req, "path")?).map_err(|_| missing())?;
        if rel.names().next() != Some("assets") {
            return Err(missing());
        }
        let source = checked_project_path(source_root, rel.as_str()).map_err(|_| missing())?;
        if source.metadata()?.len() > MAX_BYTES {
            return Err(missing());
        }
        let (hash, bytes) = sha256_file(&source)?;
        if bytes > MAX_BYTES
            || req
                .get("expectedHash")
                .is_some_and(|h| h.as_str() != Some(&hash))
        {
            return Err(missing());
        }
        let hash = Digest::try_from(hash).map_err(|_| missing())?;
        let transfer = Self {
            document: field(req, "document")?.into(),
            assignment: field(req, "assignment")?.into(),
            object: field(req, "object")?.into(),
            replaces: req.get("replaces").map(|v| v.as_str().map(str::to_owned).ok_or_else(missing)).transpose()?,
            offer: Offer {
                reference: field(req, "reference")?.into(),
                name: rel.file_name().into(),
                hash,
                bytes,
            },
        };
        transfer.metadata()?;
        publish_verified(&source, &transfer.path(root)?, &transfer.offer.hash, bytes)?;
        Ok(transfer)
    }
    pub fn path(&self, root: &Path) -> io::Result<PathBuf> {
        let dir = child(
            &child(&child(root, ".folio", true)?, "collab", true)?,
            "recovery",
            true,
        )?;
        child(&dir, self.offer.hash.as_str(), false)
    }
    pub fn request(&self) -> Value {
        let mut req = json!({"cmd":"collab.assets.send","document":self.document,"assignment":self.assignment,"object":self.object,
            "reference":self.offer.reference,"hash":self.offer.hash,"bytes":self.offer.bytes});
        if let Some(old) = &self.replaces {
            req["replaces"] = json!(old);
        }
        req
    }
    pub fn receipt(&self) -> Value {
        json!({"reference":self.offer.reference,"hash":self.offer.hash,"bytes":self.offer.bytes})
    }
    fn metadata(&self) -> io::Result<Vec<u8>> {
        let meta = serde_json::to_vec(self)?;
        if meta.len() > 4096 || self.offer.bytes > MAX_BYTES {
            return Err(missing());
        }
        Ok(meta)
    }
    pub fn capacity(&self) -> io::Result<u64> {
        Ok((MAX_CONTENT - DEVICE - HEADER - self.metadata()?.len()) as u64)
    }
    pub fn wire_size(&self) -> io::Result<u64> {
        let capacity = self.capacity()?;
        let chunks = self.offer.bytes.div_ceil(capacity).max(1);
        Ok(self.offer.bytes + chunks * (CHUNK_BYTES as u64 - capacity))
    }
    pub fn seal_at(
        &self,
        file: &mut File,
        wire_offset: u64,
        address: &Address,
        keys: &DeviceKeys,
        host: &DevicePin,
    ) -> io::Result<Vec<u8>> {
        if wire_offset % CHUNK_BYTES as u64 != 0 || wire_offset >= self.wire_size()? {
            return Err(missing());
        }
        let meta = self.metadata()?;
        let capacity = self.capacity()?;
        let offset = wire_offset / CHUNK_BYTES as u64 * capacity;
        let mut content = MAGIC.to_vec();
        content.extend_from_slice(&(meta.len() as u16).to_be_bytes());
        content.extend_from_slice(&offset.to_be_bytes());
        content.extend_from_slice(&meta);
        let start = content.len();
        content.resize(
            start + (self.offer.bytes - offset).min(capacity) as usize,
            0,
        );
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut content[start..])?;
        let mut wire = keys.pin().fingerprint().to_vec();
        wire.extend(address.seal(keys, host, &content)?);
        Ok(wire)
    }
    pub fn is_asset(content: &[u8]) -> bool {
        content.starts_with(MAGIC)
    }
    pub fn unpack(content: &[u8], wire_offset: u64) -> io::Result<(Self, u64, &[u8])> {
        if !Self::is_asset(content)
            || content.len() < HEADER
            || wire_offset % CHUNK_BYTES as u64 != 0
        {
            return Err(missing());
        }
        let size = u16::from_be_bytes(content[4..6].try_into().unwrap()) as usize;
        let offset = u64::from_be_bytes(content[6..14].try_into().unwrap());
        let metadata = content
            .get(HEADER..HEADER + size)
            .filter(|_| size <= 4096)
            .ok_or_else(missing)?;
        let transfer: Self = serde_json::from_slice(metadata)?;
        if transfer.metadata()? != metadata {
            return Err(missing());
        }
        let capacity = transfer.capacity()?;
        let data = &content[HEADER + size..];
        if wire_offset >= transfer.wire_size()?
            || offset != wire_offset / CHUNK_BYTES as u64 * capacity
            || data.len() as u64 != (transfer.offer.bytes - offset).min(capacity)
        {
            return Err(missing());
        }
        Ok((transfer, offset, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sealed_chunks_resume_at_relay_offsets_and_bind_each_fragment() {
        let root = std::env::temp_dir().join(folio_project::util::uuid_v4());
        std::fs::create_dir_all(&root).unwrap();
        let project = folio_project::manifest::create(&root, "Magazine").unwrap();
        let root = project.root;
        std::fs::create_dir_all(root.join("assets")).unwrap();
        let bytes = (0..CHUNK_BYTES * 2)
            .map(|n| (n % 211) as u8)
            .collect::<Vec<_>>();
        std::fs::write(root.join("assets/ad.pdf"), &bytes).unwrap();
        let t=Transfer::snapshot(&root,&root,&json!({"path":"assets/ad.pdf","object":"box","document":"issue","reference":"r1","assignment":"a"})).unwrap();
        let mut source = File::open(t.path(&root).unwrap()).unwrap();
        let sender = DeviceKeys::restore(&[1; 32], &[2; 32]).unwrap();
        let host = DeviceKeys::restore(&[3; 32], &[4; 32]).unwrap();
        let address = Address {
            space: [0; 16],
            sender: [1; 16],
            recipient: [2; 16],
            message: [3; 16],
        };
        let mut offset = 0;
        let mut out = Vec::new();
        while offset < t.wire_size().unwrap() {
            let wire = t
                .seal_at(&mut source, offset, &address, &sender, &host.pin())
                .unwrap();
            let data = address.open(&host, &sender.pin(), &wire[32..]).unwrap();
            assert!(Transfer::unpack(&data, offset + CHUNK_BYTES as u64).is_err());
            let (offer, pos, part) = Transfer::unpack(&data, offset).unwrap();
            assert!(offer == t);
            assert_eq!(pos, out.len() as u64);
            out.extend_from_slice(part);
            offset += wire.len() as u64;
        }
        assert_eq!(out, bytes);
        assert_eq!(offset, t.wire_size().unwrap());
        drop(source);
        std::fs::remove_dir_all(root).unwrap();
    }
}
