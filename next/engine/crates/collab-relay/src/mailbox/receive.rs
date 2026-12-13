use super::*;
use folio_collab_proto::frame::CHUNK_BYTES;
use rusqlite::{OptionalExtension, params};
use std::io::{Read, Seek, SeekFrom};

impl Mailbox {
    /// Lists at most 128 complete, unexpired deliveries after a cursor.
    pub fn pending(&self, space: Id, recipient: Id, after: i64, now: i64) -> Result<Vec<Pending>> {
        let mut stmt = self.index.prepare(
            "SELECT id,sender,message,total FROM envelopes WHERE space=?1 AND recipient=?2
             AND id>?3 AND expires>?4 AND retired=0 AND received=total ORDER BY id LIMIT 128",
        )?;
        let rows = stmt.query_map(params![space, recipient, after, now], |r| {
            Ok(Pending {
                cursor: r.get(0)?,
                sender: r.get(1)?,
                message: r.get(2)?,
                bytes: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Reads from an authenticated recipient's delivery. Each read is bounded to 1 MiB.
    pub fn read(
        &mut self,
        space: Id,
        recipient: Id,
        cursor: i64,
        offset: u64,
        now: i64,
    ) -> Result<Vec<u8>> {
        let tx = self
            .index
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let total: u64 = tx
            .query_row(
                "SELECT total FROM envelopes WHERE space=?1 AND recipient=?2 AND id=?3
            AND expires>?4 AND received=total AND retired=0",
                params![space, recipient, cursor, now],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Missing)?;
        let left = total.checked_sub(offset).ok_or(Error::Invalid)?;
        let mut chunk = vec![0; left.min(CHUNK_BYTES as u64) as usize];
        let mut file = fs::File::open(self.files.join(cursor.to_string()))?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut chunk)?;
        Ok(chunk)
    }

    /// Removes only a complete delivery for this recipient. Retried acknowledgements
    /// and unknown cursors have the same result so other recipients cannot be enumerated.
    pub fn acknowledge(&mut self, space: Id, recipient: Id, cursor: i64) -> Result<()> {
        let changed = self.index.execute(
            "UPDATE envelopes SET retired=1 WHERE space=?1 AND recipient=?2
            AND id=?3 AND received=total",
            params![space, recipient, cursor],
        )?;
        if changed != 0 {
            self.reclaim(cursor)?;
        }
        Ok(())
    }
}
