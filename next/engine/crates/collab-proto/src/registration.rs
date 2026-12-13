//! One-time relay challenges for an owner's Ed25519 signing key.
use rustls::{SignatureScheme, crypto::ring::default_provider};
use std::io;
use std::time::{Duration, Instant};

/// Held by the relay for one connection until consumed or expired.
pub struct Challenge {
    space: [u8; 16],
    nonce: [u8; 32],
    issued: Instant,
}

impl Challenge {
    /// Creates a fresh challenge using the cryptographic provider's random source.
    pub fn new(space: [u8; 16]) -> io::Result<Self> {
        let mut nonce = [0; 32];
        default_provider()
            .secure_random
            .fill(&mut nonce)
            .map_err(|_| io::Error::other("secure randomness unavailable"))?;
        Ok(Self {
            space,
            nonce,
            issued: Instant::now(),
        })
    }
    /// Binary space identifier bound to this challenge.
    pub fn space(&self) -> [u8; 16] {
        self.space
    }
    /// Public single-use nonce for the owner to sign.
    pub fn nonce(&self) -> [u8; 32] {
        self.nonce
    }
    /// Consumes the local challenge, also on failure. Keys and signatures are raw Ed25519.
    pub fn verify(self, key: &[u8; 32], signature: &[u8]) -> bool {
        if self.issued.elapsed() >= Duration::from_secs(60) || signature.len() != 64 {
            return false;
        }
        let provider = default_provider();
        let algorithms = provider.signature_verification_algorithms.mapping;
        let Some(verifier) = algorithms
            .iter()
            .find(|(s, _)| *s == SignatureScheme::ED25519)
            .and_then(|(_, list)| list.first())
        else {
            return false;
        };
        verifier
            .verify_signature(
                key,
                &owner_message(&self.space, key, &self.nonce),
                signature,
            )
            .is_ok()
    }
}

/// Canonical message for relay authentication, in domain, space, key, nonce order.
pub fn owner_message(space: &[u8; 16], key: &[u8; 32], nonce: &[u8; 32]) -> Vec<u8> {
    [
        b"FolioStudio/relay-owner/v1\0".as_slice(),
        space,
        key,
        nonce,
    ]
    .concat()
}
