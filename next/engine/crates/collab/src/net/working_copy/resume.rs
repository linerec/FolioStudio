//! A private, bounded cache of verified chunks for an interrupted first download.
//! Fonts stay in the transient stage so revocation can release every installed font.
use super::{CHUNK_BYTES, Digest, Entry, MAX_ENTRIES, MAX_TOTAL, child, missing, sha256_file};
use std::{collections::BTreeSet, fs, io::{self, Read, Seek}, path::{Path, PathBuf}};

pub(super) struct Cache {
    dir: PathBuf,
    known: BTreeSet<String>,
    bytes: u64,
    _lease: fs::File,
}

impl Cache {
    pub fn open(parent: &Path, document_hash: &str) -> io::Result<Self> {
        let dir = child(parent, &format!(".download-{document_hash}"), true)?;
        let lease = fs::OpenOptions::new().create(true).truncate(false).write(true)
            .open(child(&dir, "active.lock", false)?)?;
        lease.try_lock().map_err(io::Error::other)?;
        let mut known = BTreeSet::new();
        let mut bytes = 0u64;
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let name = item.file_name().into_string().map_err(|_| missing())?;
            if name == "active.lock" { continue; }
            if Digest::try_from(name.clone()).is_err() { continue; }
            let path = child(&dir, &name, false)?;
            bytes = bytes.checked_add(fs::metadata(path)?.len()).ok_or_else(missing)?;
            known.insert(name);
        }
        Ok(Self { dir, known, bytes, _lease: lease })
    }
    pub fn has_chunks(&self) -> bool { !self.known.is_empty() }
    pub fn verified(&self, hash: &Digest, len: usize) -> io::Result<bool> {
        if !self.known.contains(hash.as_str()) { return Ok(false); }
        let path = child(&self.dir, hash.as_str(), false)?;
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == len as u64) { return Ok(false); }
        Ok(sha256_file(&path)?.0 == hash.as_str())
    }
    pub fn read(&self, hash: &Digest, len: usize) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        fs::File::open(child(&self.dir, hash.as_str(), false)?)?.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    pub fn put(&mut self, data: &[u8]) -> io::Result<()> {
        let hash = Digest::of(data);
        if self.verified(&hash, data.len())? { return Ok(()); }
        let path = child(&self.dir, hash.as_str(), false)?;
        let existing = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let bytes = self.bytes.saturating_sub(existing).saturating_add(data.len() as u64);
        if bytes <= MAX_TOTAL && self.known.len() < MAX_ENTRIES + (MAX_TOTAL / CHUNK_BYTES as u64) as usize {
            folio_project::atomic::write_bytes(&path, data)?;
            self.known.insert(hash.as_str().into());
            self.bytes = bytes;
        }
        Ok(())
    }
    pub fn clear(self) -> io::Result<()> {
        for name in &self.known {
            fs::remove_file(child(&self.dir, name, false)?)?;
        }
        Ok(())
    }
}

impl Entry {
    pub(super) fn chunk_len(&self, i: usize) -> usize {
        (self.bytes - i as u64 * CHUNK_BYTES as u64).min(CHUNK_BYTES as u64) as usize
    }
    pub(super) fn chunk_hashes(&self, file: &mut fs::File) -> io::Result<Vec<Digest>> {
        if self.bytes == 0 { return Ok(Vec::new()); }
        if self.bytes <= CHUNK_BYTES as u64 { return Ok(vec![self.hash.clone()]); }
        let mut buf = vec![0; CHUNK_BYTES];
        let mut hashes = Vec::new();
        for i in 0..self.bytes.div_ceil(CHUNK_BYTES as u64) as usize {
            let len = self.chunk_len(i);
            file.read_exact(&mut buf[..len])?;
            hashes.push(Digest::of(&buf[..len]));
        }
        file.rewind()?;
        Ok(hashes)
    }
}
