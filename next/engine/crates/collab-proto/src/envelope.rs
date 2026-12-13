//! Recipient-only sealed boxes for mailbox chunks, signed by the pinned sender.
use crate::{
    device::{DeviceKeys, DevicePin, invalid},
    frame::CHUNK_BYTES,
};
use rand_core_06::OsRng;
use std::io;

const SIGNATURE: usize = 64;
const OVERHEAD: usize = SIGNATURE + crypto_box::SEALBYTES;
/// Maximum plaintext in a single signed envelope that fits one mailbox upload chunk.
pub const MAX_CONTENT: usize = CHUNK_BYTES - OVERHEAD;

/// Immutable delivery identity. Reusing a signature in a different delivery must fail.
#[derive(Clone, Copy)]
pub struct Address {
    /// Space ID.
    pub space: [u8; 16],
    /// Sender's person ID.
    pub sender: [u8; 16],
    /// Recipient's person ID.
    pub recipient: [u8; 16],
    /// Unique ID for this delivery.
    pub message: [u8; 16],
}

impl Address {
    fn signed(&self, recipient: &DevicePin, ciphertext: &[u8]) -> Vec<u8> {
        [
            b"FolioStudio/mailbox/v1\0".as_slice(),
            &self.space,
            &self.sender,
            &self.recipient,
            &self.message,
            &recipient.fingerprint(),
            ciphertext,
        ]
        .concat()
    }

    /// Seals to the recipient and signs the complete ciphertext and its delivery identity.
    pub fn seal(
        &self,
        sender: &DeviceKeys,
        recipient: &DevicePin,
        content: &[u8],
    ) -> io::Result<Vec<u8>> {
        if content.len() > MAX_CONTENT {
            return Err(invalid());
        }
        let key = crypto_box::PublicKey::from(recipient.exchange());
        let mut ciphertext = key.seal(&mut OsRng, content).map_err(|_| invalid())?;
        let signature = sender.sign(&self.signed(recipient, &ciphertext));
        ciphertext.extend_from_slice(&signature);
        Ok(ciphertext)
    }

    /// Verifies the sender and address before decrypting with the recipient's device key.
    pub fn open(
        &self,
        recipient: &DeviceKeys,
        sender: &DevicePin,
        wire: &[u8],
    ) -> io::Result<Vec<u8>> {
        if !(OVERHEAD..=CHUNK_BYTES).contains(&wire.len()) {
            return Err(invalid());
        }
        let (cipher, signature) = wire.split_at(wire.len() - SIGNATURE);
        sender.verify(&self.signed(&recipient.pin(), cipher), signature)?;
        crypto_box::SecretKey::from(recipient.exchange.to_bytes())
            .unseal(cipher)
            .map_err(|_| invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verify_sender_recipient_address_and_complete_ciphertext() {
        let a = DeviceKeys::restore(&[1; 32], &[2; 32]).unwrap();
        let b = DeviceKeys::restore(&[3; 32], &[4; 32]).unwrap();
        let addr = Address {
            space: [1; 16],
            sender: [2; 16],
            recipient: [3; 16],
            message: [4; 16],
        };
        for n in [0, 31, MAX_CONTENT] {
            let plain = vec![0xa7; n];
            let mut sealed = addr.seal(&a, &b.pin(), &plain).unwrap();
            assert_eq!(addr.open(&b, &a.pin(), &sealed).unwrap(), plain);
            assert!(addr.open(&a, &a.pin(), &sealed).is_err());
            assert!(addr.open(&b, &b.pin(), &sealed).is_err());
            assert!(
                Address {
                    message: [9; 16],
                    ..addr
                }
                .open(&b, &a.pin(), &sealed)
                .is_err()
            );
            sealed[0] ^= 1;
            assert!(addr.open(&b, &a.pin(), &sealed).is_err());
            sealed[0] ^= 1;
            *sealed.last_mut().unwrap() ^= 1;
            assert!(addr.open(&b, &a.pin(), &sealed).is_err());
        }
        assert!(addr.seal(&a, &b.pin(), &vec![0; MAX_CONTENT + 1]).is_err());
    }
}
