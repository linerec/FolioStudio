use crate::{Store, fs, invalid};
use folio_project::hash::sha256_bytes;
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    io::{Error, ErrorKind, Read, Result},
    path::PathBuf,
};

pub const MAX_DELTA: usize = 20;
const HEADER: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hash(String);
impl Hash {
    pub fn of(data: &[u8]) -> Self {
        Self(sha256_bytes(data))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Hash {
    type Error = &'static str;
    fn try_from(s: String) -> std::result::Result<Self, Self::Error> {
        if s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(s))
        } else {
            Err("SHA-256 값이 잘못되었습니다.")
        }
    }
}
impl From<Hash> for String {
    fn from(h: Hash) -> Self {
        h.0
    }
}
impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Kind {
    Blob = 1,
    Tree = 2,
    Version = 3,
}
#[derive(Debug)]
pub(crate) struct Header {
    pub kind: Kind,
    pub base: Option<Hash>,
    size: usize,
}
impl Header {
    fn read(input: &mut impl Read) -> Result<Self> {
        let mut b = [0; HEADER];
        input.read_exact(&mut b)?;
        if &b[..4] != b"FHOB" {
            return Err(invalid("기록 머리글이 손상되었습니다."));
        }
        if b[4] != 1 {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "이 기록을 열려면 더 새로운 Folio가 필요합니다.",
            ));
        }
        let kind = match b[5] {
            1 => Kind::Blob,
            2 => Kind::Tree,
            3 => Kind::Version,
            _ => return Err(invalid("기록 종류가 잘못되었습니다.")),
        };
        let size = usize::try_from(u64::from_be_bytes(b[8..].try_into().unwrap()))
            .map_err(|_| invalid("기록이 너무 큽니다."))?;
        if b[7] != 0 {
            return Err(invalid("기록 머리글이 잘못되었습니다."));
        }
        let base = match b[6] {
            0 => None,
            1 if matches!(kind, Kind::Blob | Kind::Tree) => {
                let mut hex = [0; 64];
                input.read_exact(&mut hex)?;
                Some(
                    String::from_utf8(hex.to_vec())
                        .map_err(Error::other)?
                        .try_into()
                        .map_err(invalid)?,
                )
            }
            _ => return Err(invalid("기록 압축 방식이 잘못되었습니다.")),
        };
        Ok(Self { kind, base, size })
    }
}
impl Store {
    pub(crate) fn object_path(&self, h: &Hash) -> Result<PathBuf> {
        self.path(&format!("objects/{}/{h}", &h.0[..2]))
    }
    pub(crate) fn header(&self, h: &Hash) -> Result<Header> {
        Header::read(&mut std::fs::File::open(self.object_path(h)?)?)
    }
    pub(crate) fn object_ids(&self) -> Result<Vec<Hash>> {
        let mut ids = Vec::new();
        for prefix in fs::names(&self.path("objects")?)? {
            if prefix.len() != 2 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            for name in fs::names(&self.path(&format!("objects/{prefix}"))?)? {
                if name.starts_with(&prefix)
                    && let Ok(h) = Hash::try_from(name)
                {
                    ids.push(h);
                }
            }
        }
        Ok(ids)
    }
    pub(crate) fn object(&self, id: &Hash, kind: Kind) -> Result<(Vec<u8>, usize)> {
        let mut chain = Vec::new();
        let mut h = id.clone();
        loop {
            if chain.len() > MAX_DELTA || chain.iter().any(|(seen, _, _)| seen == &h) {
                return Err(invalid("기록의 델타 사슬이 잘못되었습니다."));
            }
            let mut file = std::fs::File::open(self.object_path(&h)?)?;
            let header = Header::read(&mut file)?;
            if header.kind != kind && kind != Kind::Blob {
                return Err(invalid("기록 종류가 일치하지 않습니다."));
            }
            chain.push((h, file, header.size));
            match header.base {
                Some(base) => h = base,
                None => break,
            }
        }
        let depth = chain.len() - 1;
        let mut data = Vec::new();
        for (h, mut file, size) in chain.into_iter().rev() {
            if size > self.object_limit
                || file.metadata()?.len()
                    > (size.saturating_add(size / 128).saturating_add(1024)) as u64
            {
                return Err(invalid("압축 기록이 너무 큽니다."));
            }
            let mut compressed = Vec::new();
            file.read_to_end(&mut compressed)?;
            data = crate::codec::decode(&compressed, &data, size)?;
            if Hash::of(&data) != h {
                return Err(invalid("기록의 SHA-256 값이 일치하지 않습니다."));
            }
        }
        Ok((data, depth))
    }
    pub(crate) fn put(&self, kind: Kind, data: &[u8], previous: Option<&Hash>) -> Result<Hash> {
        let id = Hash::of(data);
        match self.header(&id) {
            Ok(header) => {
                // A package may contain the exact CBOR bytes of a historical tree or version.
                // Keep the typed header for discovery, while blobs remain readable by content.
                self.object(&id, header.kind)?;
                if header.kind != kind && kind != Kind::Blob {
                    if header.kind != Kind::Blob {
                        return Err(invalid("기록 종류가 일치하지 않습니다."));
                    }
                    self.write_object(&id, kind, data, None)?;
                }
                return Ok(id);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.write_object(&id, kind, data, previous)?;
        Ok(id)
    }
    pub(crate) fn write_object(
        &self,
        id: &Hash,
        kind: Kind,
        data: &[u8],
        previous: Option<&Hash>,
    ) -> Result<()> {
        if data.len() > self.object_limit {
            return Err(invalid("한 기록의 크기 한도를 넘었습니다."));
        }
        let dict = if let Some(base) = previous {
            let (dict, depth) = self.object(base, kind)?;
            (depth < MAX_DELTA).then_some((base, dict))
        } else {
            None
        };
        let mut out = b"FHOB".to_vec();
        out.extend([1, kind as u8, u8::from(dict.is_some()), 0]);
        out.extend((data.len() as u64).to_be_bytes());
        if let Some((base, _)) = &dict {
            out.extend(base.0.as_bytes());
        }
        out.extend(crate::codec::encode(
            data,
            dict.as_ref().map_or(&[], |(_, b)| b),
        )?);
        fs::write(&self.object_path(id)?, &out)
    }
    pub fn read_blob(&self, id: &Hash) -> Result<Vec<u8>> {
        let _lock = self.guard(false)?;
        Ok(self.object(id, Kind::Blob)?.0)
    }
    pub fn archive_blob(&self, data: &[u8]) -> Result<Hash> {
        let _lock = self.guard(true)?;
        self.put(Kind::Blob, data, None)
    }

    /// Collaboration receipts and conflict choices may outlive ordinary journal retention.
    pub fn archive_collaboration_blob(&self, data: &[u8]) -> Result<Hash> {
        let _lock = self.guard(true)?;
        let id = self.put(Kind::Blob, data, None)?;
        let pin = self.path(&format!("collaboration-pins/{id}"))?;
        if !pin.try_exists()? {
            fs::write(&pin, &[])?;
        }
        Ok(id)
    }
}
