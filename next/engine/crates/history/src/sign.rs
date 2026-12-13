use crate::{cbor, invalid};
pub use ed25519_dalek::SigningKey;
use ed25519_dalek::{Signer, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{io::Result, sync::Arc};
#[derive(Clone)]
pub enum Credential {
    Key(Arc<SigningKey>),
    Signed(Signature),
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Signature {
    pub public_key: Vec<u8>,
    pub bytes: Vec<u8>,
}
impl Signature {
    pub fn sign(key: &SigningKey, message: &[u8]) -> Self {
        Self {
            public_key: key.verifying_key().to_bytes().to_vec(),
            bytes: key.sign(message).to_bytes().to_vec(),
        }
    }
    pub fn verify(&self, message: &[u8]) -> Result<()> {
        let key = self
            .public_key
            .as_slice()
            .try_into()
            .ok()
            .and_then(|bytes| VerifyingKey::from_bytes(bytes).ok())
            .ok_or_else(|| invalid("기록의 공개 키가 손상되었습니다."))?;
        let signature = ed25519_dalek::Signature::from_slice(&self.bytes)
            .map_err(|_| invalid("기록 서명이 손상되었습니다."))?;
        key.verify_strict(message, &signature)
            .map_err(|_| invalid("기록 서명을 확인할 수 없습니다."))
    }
}
pub fn signing_bytes<T: Serialize>(domain: &str, record: &T) -> Result<Vec<u8>> {
    cbor::encode(&(domain, record))
}
pub(crate) fn seal<T: Serialize>(
    domain: &str,
    record: &T,
    credential: Option<&Credential>,
    required: bool,
) -> Result<Option<Signature>> {
    let Some(credential) = credential else {
        if required {
            return Err(invalid("이 기록에는 서명이 필요합니다."));
        }
        return Ok(None);
    };
    let msg = signing_bytes(domain, record)?;
    match credential {
        Credential::Key(k) => Ok(Some(Signature::sign(k, &msg))),
        Credential::Signed(s) => {
            s.verify(&msg)?;
            Ok(Some(s.clone()))
        }
    }
}
pub(crate) fn verify<T: Serialize>(
    domain: &str,
    record: &T,
    signature: Option<&Signature>,
    required: bool,
) -> Result<()> {
    match signature {
        Some(s) => s.verify(&signing_bytes(domain, record)?),
        None if required => Err(invalid("기록에 필요한 서명이 없습니다.")),
        None => Ok(()),
    }
}
