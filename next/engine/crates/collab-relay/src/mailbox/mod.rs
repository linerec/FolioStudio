//! Durable storage for already-sealed envelopes. The authenticated caller supplies the
//! space and actor IDs. Network messages must never supply their own authenticated identity.
pub mod access;
mod receive;
mod upload;

use rusqlite::{Connection, TransactionBehavior};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Binary, opaque identifiers. They are never used as path components.
pub type Id = [u8; 16];

/// Stable upload identity, scoped to the authenticated sender and intended recipient.
#[derive(Clone, Copy, Debug)]
pub struct Delivery {
    pub space: Id,
    pub sender: Id,
    pub recipient: Id,
    pub message: Id,
}

/// A recipient's pending delivery. The cursor is local to this relay.
#[derive(Debug, PartialEq, Eq)]
pub struct Pending {
    pub cursor: i64,
    pub sender: Id,
    pub message: Id,
    pub bytes: u64,
}

/// Per-space limits. Production callers may lower these limits with configuration.
#[derive(Clone, Copy)]
pub struct Limits {
    pub bytes: u64,
    pub entries: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 5_000_000_000,
            entries: 100_000,
        }
    }
}

/// Envelopes expire thirty days after the first reservation, including unfinished uploads.
pub const RETENTION_SECS: i64 = 30 * 86400;

#[derive(Debug)]
pub enum Error {
    Invalid,
    Conflict,
    Limit,
    Missing,
    Storage(io::Error),
    Index(rusqlite::Error),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid mailbox request",
            Self::Conflict => "upload does not match committed data",
            Self::Limit => "space mailbox limit reached",
            Self::Missing => "mailbox item unavailable",
            Self::Storage(_) | Self::Index(_) => "mailbox storage unavailable",
        })
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Storage(err)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Index(err)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

/// Open one handle per worker. SQLite serializes the on-disk changes across handles.
pub struct Mailbox {
    index: Connection,
    files: PathBuf,
    limits: Limits,
}

impl Mailbox {
    /// Opens an operator-owned directory. It must be private to the relay account.
    pub fn open(root: &Path, limits: Limits) -> Result<Self> {
        let max = Limits::default();
        if limits.bytes == 0
            || limits.bytes > max.bytes
            || limits.entries == 0
            || limits.entries > max.entries
        {
            return Err(Error::Invalid);
        }
        let files = root.join("envelopes");
        fs::create_dir_all(&files)?;
        let index = Connection::open(root.join("mailbox.sqlite3"))?;
        index.busy_timeout(Duration::from_secs(5))?;
        index.execute_batch(
            "PRAGMA journal_mode=WAL;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS envelopes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                space BLOB NOT NULL, sender BLOB NOT NULL, recipient BLOB NOT NULL,
                message BLOB NOT NULL, total INTEGER NOT NULL, received INTEGER NOT NULL DEFAULT 0,
                expires INTEGER NOT NULL, retired INTEGER NOT NULL DEFAULT 0,
                UNIQUE(space,sender,recipient,message));
            CREATE INDEX IF NOT EXISTS deliveries ON envelopes(space,recipient,id);
            CREATE INDEX IF NOT EXISTS expiration ON envelopes(retired,expires);",
        )?;
        Ok(Self {
            index,
            files,
            limits,
        })
    }

    /// Includes partial uploads and every recipient so a region move cannot strand data.
    pub fn has_deliveries(&self, space: Id, now: i64) -> Result<bool> {
        Ok(self.index.query_row(
            "SELECT EXISTS(SELECT 1 FROM envelopes WHERE space=?1 AND retired=0 AND expires>?2)",
            rusqlite::params![space, now],
            |row| row.get(0),
        )?)
    }

    /// Reclaims at most 128 items per call. Also resumes interrupted acknowledgements.
    /// Call periodically and repeat while a full batch was reclaimed.
    pub fn prune(&mut self, now: i64) -> Result<usize> {
        let tx = self
            .index
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = {
            let mut stmt =
                tx.prepare("SELECT id FROM envelopes WHERE retired=1 OR expires<=?1 LIMIT 128")?;
            let rows = stmt.query_map([now], |r| r.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for id in &ids {
            tx.execute("UPDATE envelopes SET retired=1 WHERE id=?1", [id])?;
        }
        tx.commit()?;
        for id in &ids {
            self.reclaim(*id)?;
        }
        Ok(ids.len())
    }

    fn reclaim(&mut self, id: i64) -> Result<()> {
        // Commit the tombstone first. After a crash, prune can safely retry the unlink.
        let tx = self
            .index
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("DELETE FROM envelopes WHERE id=?1 AND retired=1", [id])? == 1 {
            match fs::remove_file(self.files.join(id.to_string())) {
                Ok(()) => sync_directory(&self.files)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}
#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> {
    Ok(())
}
