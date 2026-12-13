//! Mailbox requests bound to the authenticated connection. Each grant is used once.
use super::{Delivery, Error, Id, Mailbox, Pending, Result};
use crate::{
    registry::{OWNER_MAILBOX, Registry},
    routes::Owner,
};

/// An authenticated request. Holding the registry borrow prevents simultaneous revocation.
pub struct Access<'a> {
    registry: &'a Registry,
    store: &'a mut Mailbox,
    space: Id,
    actor: Id,
    now: i64,
}

type AuthResult<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

impl<'a> Access<'a> {
    /// Authenticates a participant even when their owner is offline.
    pub fn participant(
        registry: &'a mut Registry,
        store: &'a mut Mailbox,
        space: Id,
        person: Id,
        ticket: &[u8; 32],
        now: i64,
    ) -> AuthResult<Self> {
        if registry.destination(space, person, ticket, now)?.is_some() {
            return Err(Error::Missing.into());
        }
        Ok(Self {
            registry,
            store,
            space,
            actor: person,
            now,
        })
    }
    /// Authenticates the current pinned owner connection.
    pub fn owner(
        registry: &'a Registry,
        store: &'a mut Mailbox,
        owner: &'a Owner,
        now: i64,
    ) -> AuthResult<Self> {
        registry.check_owner(owner)?;
        if now < 0 {
            return Err(Error::Invalid.into());
        }
        Ok(Self {
            registry,
            store,
            space: owner.space,
            actor: OWNER_MAILBOX,
            now,
        })
    }
    fn delivery(&self, recipient: Id, message: Id) -> Result<Delivery> {
        let allowed = if self.actor == OWNER_MAILBOX {
            self.registry.has_recipient(self.space, recipient)?
        } else {
            recipient == OWNER_MAILBOX
        };
        if !allowed {
            return Err(Error::Missing);
        }
        Ok(Delivery {
            space: self.space,
            sender: self.actor,
            recipient,
            message,
        })
    }
    /// Reserves a delivery and returns its committed byte offset.
    pub fn begin(self, recipient: Id, message: Id, bytes: u64) -> Result<u64> {
        self.store
            .begin(self.delivery(recipient, message)?, bytes, self.now)
    }
    /// Returns the deadline recorded when this sender reserved the delivery.
    pub fn expiry(self, recipient: Id, message: Id) -> Result<i64> {
        self.store.expiry(self.delivery(recipient, message)?)
    }
    /// Commits or retries a single bounded chunk.
    pub fn append(self, recipient: Id, message: Id, offset: u64, chunk: &[u8]) -> Result<u64> {
        self.store
            .append(self.delivery(recipient, message)?, offset, chunk, self.now)
    }
    /// Lists deliveries addressed to this actor.
    pub fn pending(self, after: i64) -> Result<Vec<Pending>> {
        self.store.pending(self.space, self.actor, after, self.now)
    }
    /// Reads one chunk addressed to this actor.
    pub fn read(self, cursor: i64, offset: u64) -> Result<Vec<u8>> {
        self.store
            .read(self.space, self.actor, cursor, offset, self.now)
    }
    /// Acknowledges a delivery addressed to this actor.
    pub fn acknowledge(self, cursor: i64) -> Result<()> {
        self.store.acknowledge(self.space, self.actor, cursor)
    }
}
