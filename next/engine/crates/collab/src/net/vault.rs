//! Credentials belong to the local account. A missing or locked credential
//! never causes replacement of an existing space or device identity.
use folio_collab_proto::device::DeviceKeys;
use std::io;

const SERVICE: &str = "Folio Studio Collaboration";

pub trait Secrets: Send + Sync {
    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>>;
    fn write(&self, name: &str, secret: &[u8]) -> io::Result<()>;
    fn remove(&self, name: &str) -> io::Result<()>;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{collections::BTreeMap, sync::Mutex};

    #[derive(Default)]
    pub(crate) struct Memory(Mutex<BTreeMap<String, Vec<u8>>>);
    impl Secrets for Memory {
        fn read(&self, n: &str) -> io::Result<Option<Vec<u8>>> {
            Ok(self.0.lock().unwrap().get(n).cloned())
        }
        fn write(&self, n: &str, b: &[u8]) -> io::Result<()> {
            self.0.lock().unwrap().insert(n.into(), b.to_vec());
            Ok(())
        }
        fn remove(&self, n: &str) -> io::Result<()> {
            self.0.lock().unwrap().remove(n);
            Ok(())
        }
    }
    #[test]
    fn retains_identity_and_separates_roles_projects_and_invitations() {
        let store = Memory::default();
        let vault = Vault::new(&store, &[1; 16], &[2; 16]);
        let person = [3; 16];
        let host = vault.create_device(None).unwrap().pin();
        let peer = vault.create_device(Some(&person)).unwrap().pin();
        assert_ne!(host, peer);
        assert!(vault.create_device(None).is_err());
        assert_eq!(vault.device(None).unwrap().pin(), host);
        assert!(Vault::new(&store, &[4; 16], &[2; 16]).device(None).is_err());
        vault.save_invitation(&person, &[5; 32], &[6; 32]).unwrap();
        assert_eq!(vault.load_invitation(&person).unwrap(), ([5; 32], [6; 32]));
        vault.revoke_invitation(&person).unwrap();
        vault.forget_device(Some(&person)).unwrap();
        assert!(vault.load_invitation(&person).is_err());
        assert!(vault.device(Some(&person)).is_err());
        assert_eq!(vault.device(None).unwrap().pin(), host);
        store.write(&vault.key(None), &[7; 31]).unwrap();
        assert!(vault.device(None).is_err());
        assert!(vault.create_device(None).is_err());
    }
}

pub struct SystemSecrets;
fn unavailable(_: keyring::Error) -> io::Error {
    io::Error::other("시스템 자격 증명 보관함을 사용할 수 없습니다.")
}
impl Secrets for SystemSecrets {
    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let entry = keyring::Entry::new(SERVICE, name).map_err(unavailable)?;
        match entry.get_secret() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(unavailable(e)),
        }
    }
    fn write(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        keyring::Entry::new(SERVICE, name)
            .and_then(|e| e.set_secret(secret))
            .map_err(unavailable)
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        let entry = keyring::Entry::new(SERVICE, name).map_err(unavailable)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(unavailable(e)),
        }
    }
}

/// Keys have fixed-width scope components. A participant can have a working
/// copy on the same machine as its host without sharing any credentials.
pub struct Vault<'a> {
    store: &'a dyn Secrets,
    scope: String,
}
impl<'a> Vault<'a> {
    pub fn new(store: &'a dyn Secrets, project: &[u8; 16], space: &[u8; 16]) -> Self {
        let scope = format!(
            "v1/{}/{}",
            folio_project::util::hex(project),
            folio_project::util::hex(space)
        );
        Self { store, scope }
    }
    fn key(&self, person: Option<&[u8; 16]>) -> String {
        match person {
            Some(id) => format!("{}/device/{}", self.scope, folio_project::util::hex(id)),
            None => format!("{}/host", self.scope),
        }
    }
    fn invitation(&self, person: &[u8; 16]) -> String {
        format!(
            "{}/invitation/{}",
            self.scope,
            folio_project::util::hex(person)
        )
    }
    /// Call with the exclusive project writer or participant store held.
    pub fn create_device(&self, person: Option<&[u8; 16]>) -> io::Result<DeviceKeys> {
        let name = self.key(person);
        if self.store.read(&name)?.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let [exchange, signing] = DeviceKeys::generate_seeds()?;
        let keys = DeviceKeys::restore(&exchange, &signing)?;
        self.store.write(&name, &[exchange, signing].concat())?;
        Ok(keys)
    }
    pub fn device(&self, person: Option<&[u8; 16]>) -> io::Result<DeviceKeys> {
        let bytes = self
            .store
            .read(&self.key(person))?
            .ok_or(io::ErrorKind::NotFound)?;
        let (exchange, signing) = bytes
            .split_at_checked(32)
            .ok_or(io::ErrorKind::InvalidData)?;
        DeviceKeys::restore(exchange, signing)
    }
    pub(super) fn host_seeds(&self) -> io::Result<Option<Vec<u8>>> {
        self.store.read(&self.key(None))
    }
    pub(super) fn import_host(&self, seeds: &[u8]) -> io::Result<()> {
        self.store.write(&self.key(None), seeds)
    }
    pub(super) fn transfer_marker(&self, retired: bool) -> io::Result<Option<Vec<u8>>> {
        self.store.read(&format!("{}/{}", self.scope, if retired {"retired"} else {"generation"}))
    }
    pub(super) fn mark_transfer(&self, retired: bool, generation: &[u8]) -> io::Result<()> {
        self.store.write(&format!("{}/{}", self.scope, if retired {"retired"} else {"generation"}), generation)
    }
    pub fn save_invitation(
        &self,
        person: &[u8; 16],
        password_key: &[u8; 32],
        ticket: &[u8; 32],
    ) -> io::Result<()> {
        self.store
            .write(&self.invitation(person), &[*password_key, *ticket].concat())
    }
    pub fn load_invitation(&self, person: &[u8; 16]) -> io::Result<([u8; 32], [u8; 32])> {
        let bytes = self
            .store
            .read(&self.invitation(person))?
            .ok_or(io::ErrorKind::NotFound)?;
        let pair: &[u8; 64] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidData)?;
        Ok((
            pair[..32].try_into().unwrap(),
            pair[32..].try_into().unwrap(),
        ))
    }
    pub fn revoke_invitation(&self, person: &[u8; 16]) -> io::Result<()> {
        self.store.remove(&self.invitation(person))
    }
    pub fn forget_device(&self, person: Option<&[u8; 16]>) -> io::Result<()> {
        self.store.remove(&self.key(person))
    }
}
