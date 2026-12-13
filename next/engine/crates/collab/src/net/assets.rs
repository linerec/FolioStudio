//! A transfer is scoped to a reference already authorized by the host. The peer supplies no path.
use super::connection::Channel;
use crate::store::{blobs::Digest, journal::child};
use folio_collab_proto::frame::CHUNK_BYTES;
use folio_collab_proto::transport::Transport;
use folio_project::{
    format::{RefKind, Reference},
    hash::sha256_file,
    paths::{RelPath, checked_project_path, collision_key, fix_name, numbered_name},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalidAssetTransfer")
}

async fn message<T: Transport>(channel: &mut Channel<T>) -> io::Result<Vec<u8>> {
    channel
        .receive()
        .await?
        .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}
/// The sender reads only a caller-authorized reference in the opened project.
pub async fn send<T: Transport>(
    channel: &mut Channel<T>,
    root: &Path,
    r: &Reference,
) -> io::Result<()> {
    let offer = Offer::from_reference(r)?;
    let path = checked_project_path(root, r.path.as_ref().ok_or_else(invalid)?.as_str())
        .map_err(|_| invalid())?;
    send_offer(channel, &offer, &path).await
}
pub(super) async fn send_offer<T: Transport>(channel:&mut Channel<T>,offer:&Offer,path:&Path)->io::Result<()> {
    channel.send(&serde_json::to_vec(offer)?).await?;
    let offset = u64::from_be_bytes(message(channel).await?.try_into().map_err(|_| invalid())?);
    if offset > offer.bytes || (offset != offer.bytes && offset % CHUNK_BYTES as u64 != 0) {
        return Err(invalid());
    }
    if offset < offer.bytes {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut position = offset;
        let mut buf = vec![0; CHUNK_BYTES];
        while position < offer.bytes {
            let len = (offer.bytes - position).min(CHUNK_BYTES as u64) as usize;
            file.read_exact(&mut buf[..len])?;
            channel.send(&buf[..len]).await?;
            position += len as u64;
            if message(channel).await? != position.to_be_bytes() {
                return Err(invalid());
            }
        }
    }
    if message(channel).await? != b"stored" {
        return Err(invalid());
    }
    Ok(())
}

/// Persist the changed manifest before acknowledging the completed transfer.
pub async fn receive<T: Transport, F: std::future::Future<Output = io::Result<()>>>(
    channel: &mut Channel<T>,
    root: &Path,
    reference: &Reference,
    budget: u64,
    finish: impl FnOnce(Receiver, &mut Reference) -> io::Result<()>,
    persist: impl FnOnce(Reference) -> F,
) -> io::Result<()> {
    let header = message(channel).await?;
    if header.len() > 4096 {
        return Err(invalid());
    }
    let offer: Offer = serde_json::from_slice(&header)?;
    if reference.sha256.as_deref() != Some(offer.hash.as_str())
        || reference.bytes != Some(offer.bytes)
    {
        return Err(invalid());
    }
    let updated = if Receiver::existing(root, &offer, reference)? {
        channel.send(&offer.bytes.to_be_bytes()).await?;
        reference.clone()
    } else {
        let mut receiver = Receiver::open(root, offer, reference, budget)?;
        channel.send(&receiver.offset().to_be_bytes()).await?;
        while receiver.offset() < receiver.offer.bytes {
            let offset = receiver.append(receiver.offset(), &message(channel).await?)?;
            channel.send(&offset.to_be_bytes()).await?;
        }
        let mut updated = reference.clone();
        finish(receiver, &mut updated)?;
        updated
    };
    persist(updated).await?;
    channel.send(b"stored").await
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub reference: String,
    pub hash: Digest,
    pub bytes: u64,
    pub name: String,
}

impl Offer {
    pub fn from_reference(r: &Reference) -> io::Result<Self> {
        let path = r.path.as_ref().ok_or_else(invalid)?;
        let offer = Self {
            reference: r.id.clone(),
            hash: Digest::try_from(r.sha256.clone().ok_or_else(invalid)?).map_err(|_| invalid())?,
            bytes: r.bytes.ok_or_else(invalid)?,
            name: path.file_name().into(),
        };
        offer.validate(r)?;
        Ok(offer)
    }
    fn validate(&self, r: &Reference) -> io::Result<()> {
        if !matches!(r.kind, RefKind::Link | RefKind::Embedded | RefKind::Preview)
            || r.id != self.reference
            || self.name.is_empty()
            || self.name.len() > 1024
            || self.name.contains(['/', '\\'])
            || self.name == "."
            || self.name == ".."
            || self.bytes > i64::MAX as u64
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn matches(&self, path: &Path) -> io::Result<bool> {
        Ok(path.metadata()?.len() == self.bytes && sha256_file(path)?.0 == self.hash.as_str())
    }
}

fn locked(dir: &Path, name: &str) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(child(dir, name, false)?)?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

pub struct Receiver {
    offer: Offer,
    root: PathBuf,
    stage: PathBuf,
    data: File,
    _owner: File,
    offset: u64,
}

impl Receiver {
    /// Check the existing reference by hash before accepting any chunks.
    pub fn existing(root: &Path, offer: &Offer, r: &Reference) -> io::Result<bool> {
        offer.validate(r)?;
        let Some(path) = &r.path else {
            return Ok(false);
        };
        if r.sha256.as_deref() != Some(offer.hash.as_str()) || r.bytes != Some(offer.bytes) {
            return Ok(false);
        }
        let path = checked_project_path(root, path.as_str()).map_err(|_| invalid())?;
        match offer.matches(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            result => result,
        }
    }
    /// The caller allocates the total byte budget before opening a transfer.
    pub fn open(root: &Path, offer: Offer, r: &Reference, budget: u64) -> io::Result<Self> {
        offer.validate(r)?;
        if offer.bytes > budget {
            return Err(invalid());
        }
        let dir = child(&child(root, ".folio", true)?, "transfers", true)?;
        let owner = locked(&dir, &format!("{}.lock", offer.hash.as_str()))?;
        let stage = child(&dir, offer.hash.as_str(), false)?;
        let mut data = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&stage)?;
        let len = data.metadata()?.len();
        let offset = if len > offer.bytes {
            0
        } else if len == offer.bytes {
            len
        } else {
            len - len % CHUNK_BYTES as u64
        };
        data.set_len(offset)?;
        data.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            root: root.into(),
            offer,
            stage,
            data,
            _owner: owner,
            offset,
        })
    }
    pub fn offset(&self) -> u64 {
        self.offset
    }
    pub fn append(&mut self, offset: u64, chunk: &[u8]) -> io::Result<u64> {
        let size = (self.offer.bytes - self.offset).min(CHUNK_BYTES as u64);
        if offset != self.offset || size == 0 || chunk.len() as u64 != size {
            return Err(invalid());
        }
        self.data.seek(SeekFrom::Start(offset))?;
        self.data.write_all(chunk)?;
        self.data.sync_data()?;
        self.offset += size;
        Ok(self.offset)
    }
    /// Publish without replacing a local file. A lost final acknowledgement can repeat this step.
    pub fn finish(self, r: &mut Reference) -> io::Result<()> {
        self.finish_allowed(r, |_, _| true)
    }

    pub(super) fn finish_allowed(self, r: &mut Reference, allowed: impl Fn(&str, &Digest) -> bool) -> io::Result<()> {
        self.offer.validate(r)?;
        if self.offset != self.offer.bytes {
            return Err(invalid());
        }
        if !self.offer.matches(&self.stage)? {
            self.data.set_len(0)?;
            self.data.sync_all()?;
            return Err(invalid());
        }
        self.data.sync_all()?;
        drop(self.data);
        let _publish = locked(self.stage.parent().ok_or_else(invalid)?, "publish.lock")?;
        let assets = child(&self.root, "assets", true)?;
        let dir = child(&assets, "collaboration", true)?;
        if let Some(existing) = &r.path {
            if !allowed(existing.as_str(), &self.offer.hash) { return Err(invalid()); }
            let mut names = existing.names();
            if names.next() != Some("assets") || names.next() != Some("collaboration") {
                return Err(invalid());
            }
            let target = child(&dir, names.next().ok_or_else(invalid)?, false)?;
            if names.next().is_some() {
                return Err(invalid());
            }
            crate::store::blobs::publish_verified(
                &self.stage,
                &target,
                &self.offer.hash,
                self.offer.bytes,
            )?;
            fs::remove_file(&self.stage)?;
            return Ok(());
        }
        let names: HashMap<_, _> = fs::read_dir(&dir)?
            .map(|entry| {
                let name = entry?.file_name().to_string_lossy().into_owned();
                Ok((collision_key(&name), name))
            })
            .collect::<io::Result<_>>()?;
        // A new picture version takes the file name of the version it replaces (8.9). The
        // host put that name in `original_name` when it authorized the upload; the offered
        // name only gives the extension of the new content.
        let offered = match r.original_name.take() {
            Some(stem) => {
                let ext = self.offer.name.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty());
                ext.map_or(stem.clone(), |e| format!("{stem}.{e}"))
            }
            None => self.offer.name.clone(),
        };
        let fixed = fix_name(&offered);
        // A crash after publishing must never leave a writable staging alias of a project file.
        let ready = child(
            self.stage.parent().ok_or_else(invalid)?,
            &format!("{}.ready", self.offer.hash.as_str()),
            false,
        )?;
        if ready.exists() {
            fs::remove_file(&ready)?
        }
        fs::rename(&self.stage, &ready)?;
        let mut n = 1;
        let chosen = loop {
            let candidate = if n == 1 {
                fixed.clone()
            } else {
                numbered_name(&fixed, n)
            };
            let relative = format!("assets/collaboration/{candidate}");
            if !allowed(&relative, &self.offer.hash) {
                n += 1;
                continue;
            }
            if let Some(name) = names.get(&collision_key(&candidate)) {
                if let Ok(path) = child(&dir, name, false) {
                    if self.offer.matches(&path)? {
                        break name.clone();
                    }
                }
            } else {
                let path = child(&dir, &candidate, false)?;
                match fs::hard_link(&ready, &path) {
                    Ok(()) => break candidate,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e),
                }
            }
            n += 1;
        };
        let path =
            RelPath::from_names(&["assets", "collaboration", &chosen]).map_err(|_| invalid())?;
        fs::remove_file(ready)?;
        r.path = Some(path);
        r.original_name = (chosen != offered).then_some(offered);
        r.sha256 = Some(self.offer.hash.into());
        r.bytes = Some(self.offer.bytes);
        r.status = Some(
            if r.kind == RefKind::Embedded {
                "embedded"
            } else {
                "found"
            }
            .into(),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resumes_checked_chunks_and_publishes_without_replacing_a_file() {
        let root = std::env::temp_dir().join(folio_project::util::uuid_v4());
        fs::create_dir(&root).unwrap();
        let project = folio_project::manifest::create(&root, "Magazine").unwrap();
        let root = &project.root;
        let mut r: Reference =
            serde_json::from_value(serde_json::json!({"id":"r1","kind":"link"})).unwrap();
        let mut bytes = vec![7; CHUNK_BYTES];
        bytes.extend(b"end");
        let offer = Offer {
            reference: r.id.clone(),
            hash: Digest::of(&bytes),
            bytes: bytes.len() as u64,
            name: "cover?.png".into(),
        };
        let open = || Receiver::open(root, offer.clone(), &r, offer.bytes).unwrap();
        let mut partial = open();
        assert!(Receiver::open(root, offer.clone(), &r, offer.bytes).is_err());
        assert!(partial.append(3, &bytes[..CHUNK_BYTES]).is_err());
        partial.append(0, &bytes[..CHUNK_BYTES]).unwrap();
        drop(partial);
        let mut resumed = open();
        assert_eq!(resumed.offset(), CHUNK_BYTES as u64);
        resumed.append(resumed.offset(), b"bad").unwrap();
        assert!(resumed.finish(&mut r.clone()).is_err());
        let mut retry = open();
        assert_eq!(retry.offset(), 0);
        retry.append(0, &bytes[..CHUNK_BYTES]).unwrap();
        retry.append(retry.offset(), b"end").unwrap();
        let dir = root.join("assets/collaboration");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cover_.png"), b"local").unwrap();
        retry.finish(&mut r).unwrap();
        assert!(Receiver::existing(root, &offer, &r).unwrap());
        assert_eq!(r.path.unwrap().file_name(), "cover_ (2).png");
        assert_eq!(r.original_name.as_deref(), Some("cover?.png"));
        assert_eq!(fs::read(dir.join("cover_.png")).unwrap(), b"local");
        fs::remove_dir_all(root).unwrap();
    }
}
