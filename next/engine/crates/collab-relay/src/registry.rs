//! Durable owner pins and ticket digests scoped to one relay process.
use crate::{
    mailbox::Id,
    routes::{Owner, Peer, Routes},
};
use folio_collab_proto::registration::Challenge;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io, path::Path, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
/// The relay removes a space after sixty days of inactivity.
pub const IDLE_SECONDS: i64 = 60 * 86400;
/// Reserved mailbox address of the pinned owner. Never issued to a participant.
pub use folio_collab_proto::relay::mail::OWNER_MAILBOX;

/// A single registry serializes admission, revocation and owner turnover.
pub struct Registry {
    index: Connection,
    _lease: Connection,
    live: HashMap<Id, Routes>,
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "relay admission denied")
}

impl Drop for Registry {
    fn drop(&mut self) {
        for active in self.live.values().filter_map(|w| w.upgrade()) {
            active.lock().expect("relay routes").disconnect();
        }
    }
}

impl Registry {
    /// Acquires an exclusive local service lease in an operator-owned directory.
    pub fn open(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root)?;
        let lease = Connection::open(root.join("registry-lease.sqlite3"))?;
        lease.busy_timeout(Duration::ZERO)?;
        lease.execute_batch("BEGIN EXCLUSIVE")?;
        let index = Connection::open(root.join("spaces.sqlite3"))?;
        index.execute_batch("PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS spaces(id BLOB PRIMARY KEY,owner BLOB NOT NULL,used INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS tickets(space BLOB REFERENCES spaces(id) ON DELETE CASCADE,
                person BLOB NOT NULL, digest BLOB NOT NULL, PRIMARY KEY(space,person));
            CREATE TABLE IF NOT EXISTS moves(space BLOB PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
                region TEXT NOT NULL,expires INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS last_used ON spaces(used);")?;
        Ok(Self {
            index,
            _lease: lease,
            live: HashMap::new(),
        })
    }
    /// Registers the first owner or authenticates the pinned owner on a fresh challenge.
    /// The caller retains the challenge on its originating connection, and supplies server time.
    pub fn attach(
        &mut self,
        challenge: Challenge,
        key: [u8; 32],
        signature: &[u8],
        now: i64,
    ) -> Result<Owner> {
        let space = challenge.space();
        if now < 0 || !challenge.verify(&key, signature) {
            return Err(denied().into());
        }
        self.live.retain(|_, w| w.strong_count() != 0);
        if self.live.contains_key(&space) {
            return Err(denied().into());
        }
        let tx = self.index.transaction()?;
        tx.execute(
            "DELETE FROM spaces WHERE id=?1 AND used<=?2",
            params![space, now.saturating_sub(IDLE_SECONDS)],
        )?;
        let changed = tx.execute(
            "INSERT INTO spaces(id,owner,used) VALUES (?1,?2,?3)
            ON CONFLICT(id) DO UPDATE SET used=max(used,excluded.used) WHERE owner=excluded.owner",
            params![space, key, now],
        )?;
        if changed == 0 {
            return Err(denied().into());
        }
        tx.commit()?;
        let owner = Owner::open(space);
        self.live.insert(space, owner.routes());
        Ok(owner)
    }
    /// Replaces the saved SHA-256 digest, or revokes the ticket and current routes.
    pub fn ticket(
        &mut self,
        owner: &Owner,
        person: Id,
        digest: Option<[u8; 32]>,
        now: i64,
    ) -> Result<()> {
        self.check_owner(owner)?;
        if now < 0 || person == OWNER_MAILBOX {
            return Err(denied().into());
        }
        let tx = self.index.transaction()?;
        let changed = if let Some(digest) = digest {
            tx.execute("INSERT INTO tickets(space,person,digest) VALUES (?1,?2,?3)
                ON CONFLICT(space,person) DO UPDATE SET digest=excluded.digest WHERE digest!=excluded.digest",
                params![owner.space,person,digest])?
        } else {
            tx.execute(
                "DELETE FROM tickets WHERE space=?1 AND person=?2",
                params![owner.space, person],
            )?
        };
        tx.execute(
            "UPDATE spaces SET used=max(used,?2) WHERE id=?1",
            params![owner.space, now],
        )?;
        tx.commit()?;
        if changed != 0 {
            owner.revoke(person);
        }
        Ok(())
    }
    /// Checks a random 256-bit ticket for a single participant, also while its owner is offline.
    pub fn authorize(&mut self, space: Id, person: Id, ticket: &[u8; 32], now: i64) -> Result<()> {
        let digest: [u8; 32] = Sha256::digest(ticket).into();
        let cutoff = now.saturating_sub(IDLE_SECONDS);
        let online = self.live.get(&space).is_some_and(|w| w.strong_count() != 0);
        if now < 0
            || person == OWNER_MAILBOX
            || self.index.execute(
                "UPDATE spaces SET used=max(used,?1) WHERE id=?2 AND (used>?3 OR ?4)
            AND EXISTS (SELECT 1 FROM tickets WHERE space=?2 AND person=?5 AND digest=?6)",
                params![now, space, cutoff, online, person, digest],
            )? == 0
        {
            return Err(denied().into());
        }
        Ok(())
    }
    pub(crate) fn check_owner(&self, owner: &Owner) -> Result<()> {
        if self
            .live
            .get(&owner.space)
            .is_some_and(|w| w.ptr_eq(&owner.routes()))
        {
            Ok(())
        } else {
            Err(denied().into())
        }
    }
    pub(crate) fn has_recipient(&self, space: Id, person: Id) -> rusqlite::Result<bool> {
        self.index.query_row(
            "SELECT EXISTS(SELECT 1 FROM tickets WHERE space=?1 AND person=?2)",
            params![space, person],
            |r| r.get(0),
        )
    }
    /// Only the current, authenticated owner can advertise a new signed-directory region.
    pub fn move_region(&mut self, owner: &Owner, region: &str, now: i64) -> Result<()> {
        self.check_owner(owner)?;
        if now < 0 || !folio_collab_proto::relay::valid_region(region) {
            return Err(denied().into());
        }
        let expires = now.checked_add(30 * 86400).ok_or_else(denied)?;
        self.index.execute(
            "INSERT INTO moves(space,region,expires) VALUES(?1,?2,?3)
            ON CONFLICT(space) DO UPDATE SET region=excluded.region,expires=excluded.expires
            WHERE moves.region<>excluded.region OR moves.expires<=?4",
            params![owner.space, region, expires, now],
        )?;
        Ok(())
    }
    /// Verify the old ticket even when the host is offline. Expiry uses server time.
    pub fn destination(
        &mut self,
        space: Id,
        person: Id,
        ticket: &[u8; 32],
        now: i64,
    ) -> Result<Option<String>> {
        self.authorize(space, person, ticket, now)?;
        Ok(self
            .index
            .query_row(
                "SELECT region FROM moves WHERE space=?1 AND expires>?2",
                params![space, now],
                |r| r.get(0),
            )
            .optional()?)
    }
    /// Opens one participant route after checking this participant's own ticket.
    pub fn join(&mut self, space: Id, person: Id, ticket: &[u8; 32], now: i64) -> Result<Peer> {
        self.authorize(space, person, ticket, now)?;
        Ok(Peer::open(
            self.live.get(&space).ok_or_else(denied)?,
            person,
        )?)
    }
    /// Refreshes connected owners and removes expired spaces and their tickets atomically.
    pub fn prune(&mut self, now: i64) -> Result<usize> {
        if now < 0 {
            return Err(denied().into());
        }
        self.live.retain(|_, w| w.strong_count() != 0);
        let tx = self.index.transaction()?;
        for space in self.live.keys() {
            tx.execute(
                "UPDATE spaces SET used=max(used,?1) WHERE id=?2",
                params![now, space],
            )?;
        }
        tx.execute("DELETE FROM moves WHERE expires<=?1", [now])?;
        let count = tx.execute(
            "DELETE FROM spaces WHERE used<=?1",
            [now.saturating_sub(IDLE_SECONDS)],
        )?;
        tx.commit()?;
        Ok(count)
    }
}
