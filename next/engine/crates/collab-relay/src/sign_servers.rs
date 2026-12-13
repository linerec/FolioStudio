//! Offline release tool. The signature covers the original UTF-8 bytes,
//! including whitespace, so verifying a list never requires reserialization.
use rustls::{SignatureScheme, crypto::ring::default_provider, pki_types::PrivatePkcs8KeyDer};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

fn bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}
pub fn sign(key: &Path, list: &Path) -> io::Result<String> {
    let payload = String::from_utf8(bounded(list, 65536)?).map_err(io::Error::other)?;
    let _: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&payload)?;
    let provider = default_provider();
    let key = provider
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(bounded(key, 8192)?).into())
        .map_err(|_| io::Error::other("invalid PKCS#8 signing key"))?;
    let signer = key
        .choose_scheme(&[SignatureScheme::ED25519])
        .ok_or_else(|| io::Error::other("Ed25519 key required"))?;
    let message = [b"FolioStudio/servers/v1\0".as_slice(), payload.as_bytes()].concat();
    let signature = signer.sign(&message).map_err(io::Error::other)?;
    let wire =
        serde_json::to_string(&serde_json::json!({"payload": payload, "signature": signature}))?;
    if wire.len() + 1 > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(wire)
}
