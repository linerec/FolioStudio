use super::*;
use folio_collab_proto::frame::CHUNK_BYTES;
use rusqlite::{OptionalExtension, params};
use std::io::{Read, Seek, SeekFrom, Write};

impl Mailbox {
    /// Query the same reservation across retries, without refreshing its deadline.
    pub fn expiry(&self, key: Delivery) -> Result<i64> {
        self.index.query_row(
            "SELECT expires FROM envelopes WHERE space=?1 AND sender=?2 AND recipient=?3 AND message=?4",
            params![key.space, key.sender, key.recipient, key.message],
            |r| r.get(0),
        ).optional()?.ok_or(Error::Missing)
    }
    /// Reserves declared bytes before any chunk is accepted. Retrying returns the
    /// committed byte offset. Supply the relay's Unix timestamp, never a client's clock.
    pub fn begin(&mut self, key: Delivery, bytes: u64, now: i64) -> Result<u64> {
        let expires = now.checked_add(RETENTION_SECS).ok_or(Error::Invalid)?;
        if bytes == 0 || now < 0 {
            return Err(Error::Invalid);
        }
        let tx = self
            .index
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old = tx
            .query_row(
                "SELECT total,received,expires,retired FROM envelopes
             WHERE space=?1 AND sender=?2 AND recipient=?3 AND message=?4",
                params![key.space, key.sender, key.recipient, key.message],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((size, received, end, retired)) = old {
            if retired || now >= end {
                return Err(Error::Missing);
            }
            if bytes != size {
                return Err(Error::Conflict);
            }
            return Ok(received);
        }
        let (used, count): (u64, u32) = tx.query_row(
            "SELECT COALESCE(SUM(total),0),COUNT(*) FROM envelopes WHERE space=?1",
            [key.space],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // Keep the last chunk of capacity available for small changes in large spaces.
        let small_reserve = if bytes > CHUNK_BYTES as u64 {
            CHUNK_BYTES as u64
        } else {
            0
        };
        if count >= self.limits.entries
            || bytes
                > self
                    .limits
                    .bytes
                    .saturating_sub(used)
                    .saturating_sub(small_reserve)
        {
            return Err(Error::Limit);
        }
        tx.execute(
            "INSERT INTO envelopes(space,sender,recipient,message,total,expires)
                    VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                key.space,
                key.sender,
                key.recipient,
                key.message,
                bytes,
                expires
            ],
        )?;
        tx.commit()?;
        Ok(0)
    }

    /// Appends at the indexed offset or verifies a previously committed chunk.
    /// The file reaches durable storage before SQLite advances the offset.
    pub fn append(&mut self, key: Delivery, offset: u64, chunk: &[u8], now: i64) -> Result<u64> {
        if now < 0 || chunk.is_empty() || chunk.len() > CHUNK_BYTES {
            return Err(Error::Invalid);
        }
        let tx = self
            .index
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (id, total, received): (i64, u64, u64) = tx
            .query_row(
                "SELECT id,total,received FROM envelopes WHERE space=?1 AND sender=?2
             AND recipient=?3 AND message=?4 AND expires>?5 AND retired=0",
                params![key.space, key.sender, key.recipient, key.message, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Error::Missing)?;
        let end = offset
            .checked_add(chunk.len() as u64)
            .ok_or(Error::Invalid)?;
        if offset > received || end > total || (offset < received && end > received) {
            return Err(Error::Conflict);
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(received == 0)
            .truncate(false)
            .open(self.files.join(id.to_string()))?;
        let len = file.metadata()?.len();
        if len < received {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
        if len > received {
            file.set_len(received)?;
        }
        file.seek(SeekFrom::Start(offset))?;
        if offset < received {
            let mut old = vec![0; chunk.len()];
            file.read_exact(&mut old)?;
            if old != chunk {
                return Err(Error::Conflict);
            }
            return Ok(received);
        }
        file.write_all(chunk)?;
        file.sync_all()?;
        if received == 0 {
            sync_directory(&self.files)?;
        }
        tx.execute(
            "UPDATE envelopes SET received=?1 WHERE id=?2",
            params![end, id],
        )?;
        tx.commit()?;
        Ok(end)
    }
}
