//! Password-encrypted host transfer files. The version fixes the KDF cost and cipher.
use chacha20poly1305::{
    XChaCha20Poly1305,
    aead::{Aead, KeyInit},
};
use rand_core_06::{OsRng, RngCore};
use std::io;

const HEADER: &[u8] = b"FOLIO-HOST-KEY\x01";
/// Maximum encrypted file accepted by the importer.
pub const LIMIT: usize = 8 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::other("호스트 키 파일과 비밀번호를 확인하십시오.")
}
fn cipher(password: &[u8], salt: &[u8]) -> io::Result<XChaCha20Poly1305> {
    if password.is_empty() || password.len() > 1024 {
        return Err(invalid());
    }
    let params = argon2::Params::new(65536, 3, 1, Some(32)).map_err(|_| invalid())?;
    let mut key = [0; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(password, salt, &mut key)
        .map_err(|_| invalid())?;
    Ok(XChaCha20Poly1305::new((&key).into()))
}
/// Encrypts one transfer with an independent random salt and nonce.
pub fn encrypt(password: &[u8], secret: &[u8]) -> io::Result<Vec<u8>> {
    if secret.len() > LIMIT - HEADER.len() - 56 {
        return Err(invalid());
    }
    let mut salt = [0; 16];
    let mut nonce = [0; 24];
    OsRng.try_fill_bytes(&mut salt).map_err(|_| invalid())?;
    OsRng.try_fill_bytes(&mut nonce).map_err(|_| invalid())?;
    let bytes = cipher(password, &salt)?
        .encrypt((&nonce).into(), secret)
        .map_err(|_| invalid())?;
    Ok([HEADER, &salt, &nonce, &bytes].concat())
}
/// Authenticity is verified before any credential is returned.
pub fn decrypt(password: &[u8], file: &[u8]) -> io::Result<Vec<u8>> {
    if file.len() > LIMIT {
        return Err(invalid());
    }
    let body = file.strip_prefix(HEADER).ok_or_else(invalid)?;
    let (salt, body) = body.split_at_checked(16).ok_or_else(invalid)?;
    let (nonce, bytes) = body.split_first_chunk::<24>().ok_or_else(invalid)?;
    cipher(password, salt)?
        .decrypt(nonce.into(), bytes)
        .map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_requires_the_password_and_authenticated_bytes() {
        let pass = b"local-test-password";
        let mut encoded = encrypt(pass, b"secret payload").unwrap();
        assert_ne!(encrypt(pass, b"secret payload").unwrap(), encoded);
        assert_eq!(decrypt(pass, &encoded).unwrap(), b"secret payload");
        assert!(decrypt(b"wrong", &encoded).is_err());
        *encoded.last_mut().unwrap() ^= 1;
        assert!(decrypt(pass, &encoded).is_err());
        assert!(decrypt(pass, HEADER).is_err());
    }
}
