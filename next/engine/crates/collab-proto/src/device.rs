//! Long-lived device keys and the two public keys saved after authentication.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rustls::crypto::ring::{cipher_suite::TLS13_CHACHA20_POLY1305_SHA256, default_provider};
use std::io;
use x25519_dalek::{PublicKey, StaticSecret};

pub(crate) fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "협업 연결을 인증할 수 없습니다.",
    )
}

/// Independent X25519 and Ed25519 secrets loaded from the device's key store.
pub struct DeviceKeys {
    pub(crate) exchange: StaticSecret,
    signing: SigningKey,
}

/// Verified public identity of one device. Store both keys together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePin {
    exchange: [u8; 32],
    signing: VerifyingKey,
}

pub(crate) fn valid_exchange(key: &[u8; 32]) -> bool {
    StaticSecret::from([0x42; 32])
        .diffie_hellman(&PublicKey::from(*key))
        .was_contributory()
}

impl DeviceKeys {
    /// Generates independent seeds for storage in the OS key store.
    pub fn generate_seeds() -> io::Result<[[u8; 32]; 2]> {
        let mut seeds = [[0; 32]; 2];
        for seed in &mut seeds {
            default_provider()
                .secure_random
                .fill(seed)
                .map_err(|_| invalid())?;
        }
        Ok(seeds)
    }

    /// Restores a device without silently replacing a missing key.
    pub fn restore(exchange: &[u8], signing: &[u8]) -> io::Result<Self> {
        let x: [u8; 32] = exchange.try_into().map_err(|_| invalid())?;
        let ed: &[u8; 32] = signing.try_into().map_err(|_| invalid())?;
        if x == [0; 32] || ed == &[0; 32] || &x == ed {
            return Err(invalid());
        }
        Ok(Self {
            exchange: x.into(),
            signing: SigningKey::from_bytes(ed),
        })
    }

    /// Public pair used by invitations and subsequent connections.
    pub fn pin(&self) -> DevicePin {
        DevicePin {
            exchange: PublicKey::from(&self.exchange).to_bytes(),
            signing: self.signing.verifying_key(),
        }
    }

    /// Signs the single-use relay challenge for this space.
    pub fn relay_signature(&self, space: &[u8; 16], nonce: &[u8; 32]) -> [u8; 64] {
        self.sign(&crate::registration::owner_message(
            space,
            &self.pin().signing(),
            nonce,
        ))
    }

    /// Signs canonical protocol bytes assembled by the local engine.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }
}

impl DevicePin {
    /// Reads a stored pin, rejecting incomplete or low-order keys.
    pub fn restore(exchange: &[u8], signing: &[u8]) -> io::Result<Self> {
        let exchange = exchange.try_into().map_err(|_| invalid())?;
        let signing = VerifyingKey::from_bytes(signing.try_into().map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        if !valid_exchange(&exchange) || signing.is_weak() {
            return Err(invalid());
        }
        Ok(Self { exchange, signing })
    }

    /// Raw X25519 public key.
    pub fn exchange(&self) -> [u8; 32] {
        self.exchange
    }

    /// Raw Ed25519 verification key.
    pub fn signing(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    /// SHA-256 invitation fingerprint of the domain-separated public pair.
    pub fn fingerprint(&self) -> [u8; 32] {
        let message = [
            b"FolioStudio/device/v1\0".as_slice(),
            &self.exchange,
            self.signing.as_bytes(),
        ]
        .concat();
        let hash = TLS13_CHACHA20_POLY1305_SHA256
            .tls13()
            .unwrap()
            .common
            .hash_provider
            .hash(&message);
        hash.as_ref().try_into().unwrap()
    }

    pub(crate) fn verify(&self, data: &[u8], signature: &[u8]) -> io::Result<()> {
        let signature = Signature::from_slice(signature).map_err(|_| invalid())?;
        self.signing
            .verify_strict(data, &signature)
            .map_err(|_| invalid())
    }
}
