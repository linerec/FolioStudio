//! Signed official server directory. The release key and download address come
//! from trusted application configuration, never from a downloaded directory.
use super::{
    http::{Client, Url},
    invalid,
};
use rustls::{SignatureScheme, crypto::ring::default_provider};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Catalog {
    pub format: u8,
    pub revision: u64,
    pub expires_at: u64,
    pub regions: Vec<Region>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Region {
    pub id: String,
    pub name_ko: String,
    pub name_en: String,
    pub country: String,
    pub servers: Vec<Server>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Server {
    pub id: String,
    pub endpoint: Option<Endpoint>,
    pub notice: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Endpoint {
    pub address: String,
    pub status_url: String,
    pub key_fingerprint: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: Vec<u8>,
}
pub fn builtin() -> Catalog {
    Catalog {
        format: 1,
        revision: 0,
        expires_at: 0,
        regions: vec![Region {
            id: "us-east-nyc".into(),
            name_ko: "미국 동부 (뉴욕·뉴저지)".into(),
            name_en: "US East (New York · New Jersey)".into(),
            country: "US".into(),
            servers: vec![Server {
                id: "us-east-nyc-1".into(),
                endpoint: None,
                notice: None,
            }],
        }],
    }
}
fn id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn label(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
}
impl Catalog {
    fn valid(&self) -> bool {
        if self.format != 1
            || self.revision == 0
            || self.expires_at == 0
            || !(1..=64).contains(&self.regions.len())
        {
            return false;
        }
        let mut regions = HashSet::new();
        let mut servers = HashSet::new();
        for region in &self.regions {
            if !id(&region.id)
                || !regions.insert(&region.id)
                || !label(&region.name_ko, 160)
                || !label(&region.name_en, 160)
                || region.country.len() != 2
                || !region.country.bytes().all(|b| b.is_ascii_uppercase())
                || !(1..=64).contains(&region.servers.len())
            {
                return false;
            }
            for server in &region.servers {
                if !id(&server.id)
                    || !servers.insert(&server.id)
                    || server.notice.as_ref().is_some_and(|s| !label(s, 2048))
                {
                    return false;
                }
                if let Some(e) = &server.endpoint {
                    let relay = e
                        .address
                        .strip_prefix("wss://")
                        .and_then(|s| Url::parse(&format!("https://{s}")).ok());
                    if relay.is_none()
                        || !Url::parse(&e.status_url).is_ok_and(|url| url.secure())
                        || e.key_fingerprint.len() != 64
                        || !e.key_fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return false;
                    }
                }
            }
        }
        true
    }
}
struct Verified {
    payload: String,
    catalog: Catalog,
}
fn verify(wire: &[u8], key: &[u8; 32]) -> io::Result<Verified> {
    if wire.len() > 65536 {
        return Err(invalid());
    }
    let env: Envelope = serde_json::from_slice(wire)?;
    if env.signature.len() != 64 {
        return Err(invalid());
    }
    let provider = default_provider();
    let algorithm = provider
        .signature_verification_algorithms
        .mapping
        .iter()
        .find(|(scheme, _)| *scheme == SignatureScheme::ED25519)
        .and_then(|(_, algorithms)| algorithms.first())
        .ok_or_else(invalid)?;
    let message = [
        b"FolioStudio/servers/v1\0".as_slice(),
        env.payload.as_bytes(),
    ]
    .concat();
    algorithm
        .verify_signature(key, &message, &env.signature)
        .map_err(|_| invalid())?;
    let catalog: Catalog = serde_json::from_str(&env.payload)?;
    if !catalog.valid() {
        return Err(invalid());
    }
    Ok(Verified {
        payload: env.payload,
        catalog,
    })
}
pub struct Source {
    pub url: String,
    pub public_key: [u8; 32],
}
fn cached(path: &Path, key: &[u8; 32]) -> io::Result<Verified> {
    let mut wire = Vec::new();
    File::open(path)?.take(65537).read_to_end(&mut wire)?;
    verify(&wire, key)
}
/// The engine owns one directory per user. Old or conflicting downloads leave
/// the last successfully installed revision intact, including across restarts.
pub struct Directory {
    source: Option<Source>,
    path: PathBuf,
    verified: Option<Verified>,
    default: Catalog,
}
impl Directory {
    pub fn open(settings: &Path, source: Option<Source>) -> Self {
        let path = settings.join("collab-servers.signed.json");
        let verified = source
            .as_ref()
            .and_then(|s| cached(&path, &s.public_key).ok());
        Self {
            source,
            path,
            verified,
            default: builtin(),
        }
    }
    pub fn list(&self, now: u64) -> &Catalog {
        self.verified
            .as_ref()
            .filter(|v| v.catalog.expires_at > now)
            .map(|v| &v.catalog)
            .unwrap_or(&self.default)
    }
    pub fn refresh(&mut self, client: &Client, now: u64) -> io::Result<&Catalog> {
        let Some(source) = self.source.as_ref() else {
            return Ok(self.list(now));
        };
        let wire = client.get(&source.url)?;
        let next = verify(&wire, &source.public_key)?;
        let parent = self.path.parent().ok_or_else(invalid)?;
        std::fs::create_dir_all(parent)?;
        // Another engine using the same profile may have installed a newer
        // revision while this request was in flight. Serialize the compare and save.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(parent.join("collab-servers.lock"))?;
        lock.lock()?;
        match cached(&self.path, &source.public_key) {
            Ok(latest)
                if self
                    .verified
                    .as_ref()
                    .is_none_or(|v| latest.catalog.revision >= v.catalog.revision) =>
            {
                self.verified = Some(latest);
            }
            Err(e)
                if !matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                return Err(e);
            }
            _ => {}
        }
        if next.catalog.expires_at <= now
            || self.verified.as_ref().is_some_and(|v| {
                v.catalog.revision > next.catalog.revision
                    || (v.catalog.revision == next.catalog.revision && v.payload != next.payload)
            })
        {
            return Err(invalid());
        }
        folio_project::atomic::write_bytes(&self.path, &wire)?;
        self.verified = Some(next);
        Ok(self.list(now))
    }
}
#[cfg(test)]
mod tests;
