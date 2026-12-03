use super::{
    Database, Entry, Error, SEGMENT_MAX, SLOT_CONTINUES, SLOT_FOOTER, SLOT_MASK, corrupt,
    descriptor_slot, page_type,
};
use std::borrow::Cow;

struct SlotRecord<'a> {
    payload: Cow<'a, [u8]>,
    continues: bool,
}

impl Database<'_> {
    fn slot_record(&self, logical: u32, slot: u16) -> Result<SlotRecord<'_>, Error> {
        let base = self.expect_type(self.physical(logical)?, page_type::SLOTTED)?;
        let count = self.u32(base + SLOT_FOOTER)?;
        if slot == 0 || u32::from(slot) > count || usize::from(slot) > SLOT_FOOTER / 4 {
            return Err(corrupt("slot number outside page directory"));
        }
        let pointer = self.u32(base + SLOT_FOOTER - 4 * usize::from(slot))?;
        let offset = (pointer & !3) as usize;
        if offset > SLOT_FOOTER - 4 {
            return Err(corrupt("slot header outside record area"));
        }
        let start = base + offset;
        let length = usize::from(self.u16(start)?);
        let id = self.u16(start + 2)?;
        if id & SLOT_MASK != slot {
            return Err(corrupt("slot number differs from record header"));
        }
        if length < 4 || length > SLOT_FOOTER - offset {
            return Err(corrupt("slot record length outside page"));
        }
        Ok(SlotRecord {
            payload: self.bytes.read(start + 4..start + length)?,
            continues: id & SLOT_CONTINUES != 0,
        })
    }

    pub(super) fn read_slotted(
        &self,
        mut logical: u32,
        mut slot: u16,
        mut remaining: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        loop {
            let record = self.slot_record(logical, slot)?;
            if !record.continues {
                let tail = record
                    .payload
                    .get(..remaining)
                    .ok_or_else(|| corrupt("short final slot record"))?;
                out.extend_from_slice(tail);
                return Ok(());
            }
            let (link, fragment) = record
                .payload
                .split_at_checked(8)
                .ok_or_else(|| corrupt("short slot continuation header"))?;
            if fragment.is_empty() || fragment.len() >= remaining {
                return Err(corrupt("invalid slot continuation length"));
            }
            slot = descriptor_slot(u32::from_le_bytes(link[..4].try_into().unwrap()));
            logical = u32::from_le_bytes(link[4..].try_into().unwrap());
            out.extend_from_slice(fragment);
            remaining -= fragment.len();
        }
    }

    pub(super) fn read_entry(&self, entry: &Entry, out: &mut Vec<u8>) -> Result<(), Error> {
        let length = entry.len();
        let slot = entry.slot();
        if slot != 0 {
            return self.read_slotted(entry.page, slot, length, out);
        }
        if length > SEGMENT_MAX as usize {
            return Err(corrupt("data segment exceeds page payload limit"));
        }
        let base = self.expect_type(entry.page, page_type::DATA)?;
        out.extend_from_slice(&self.bytes.read(base..base + length)?);
        Ok(())
    }
}
