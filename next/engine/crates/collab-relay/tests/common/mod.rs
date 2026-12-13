use folio_collab_proto::registration::{Challenge, owner_message};
use rustls::{SignatureScheme, crypto::ring::default_provider, pki_types::PrivatePkcs8KeyDer};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

pub struct Temp(pub PathBuf);
impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::var_os("FOLIO_USER_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../artifacts/collab-c2-20261023/userdata")
            });
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "routes-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn signed(space: [u8; 16], seed: u8) -> (Challenge, [u8; 32], Vec<u8>) {
    let challenge = Challenge::new(space).unwrap();
    let (key, sig) = sign_nonce(space, seed, challenge.nonce());
    (challenge, key, sig)
}

pub fn sign_nonce(space: [u8; 16], seed: u8, nonce: [u8; 32]) -> ([u8; 32], Vec<u8>) {
    // Synthetic test key, PKCS#8 v1 wrapping a 32-byte Ed25519 seed.
    let mut der = vec![
        0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20,
    ];
    der.extend_from_slice(&[seed; 32]);
    let key = default_provider()
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(der).into())
        .unwrap();
    let spki = key.public_key().unwrap();
    let public: [u8; 32] = spki.as_ref()[spki.as_ref().len() - 32..]
        .try_into()
        .unwrap();
    let message = owner_message(&space, &public, &nonce);
    let signature = key
        .choose_scheme(&[SignatureScheme::ED25519])
        .unwrap()
        .sign(&message)
        .unwrap();
    (public, signature)
}
