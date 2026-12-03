//! The object database stored in the database pages. See
//! `docs/format/database.md`.
//!
//! Every object has a UID and a byte stream. The streams are found through
//! a B+ tree keyed by (UID, segment). These structures are little-endian
//! in every file, whatever the byte order of the object data.

use crate::storage::Storage;
use std::collections::{BTreeMap, BTreeSet};

use crate::audit::Recorder;
use crate::container::PAGE_SIZE;
use crate::object::Encoding;
use crate::{Container, Error};

mod segments;

/// Page types, from the u32 at 0xFF4 of every database page.
pub mod page_type {
    pub const ALLOC_DIR: u32 = 2;
    pub const ALLOC_BITMAP: u32 = 3;
    pub const LOGICAL_DIR: u32 = 4;
    pub const LOGICAL_TABLE: u32 = 5;
    pub const TREE_LEAF: u32 = 6;
    pub const TREE_INTERIOR: u32 = 7;
    pub const DATA: u32 = 8;
    pub const SLOTTED: u32 = 9;
}

const TRAILER_TYPE: usize = 0xFF4;
const TABLE_START: usize = 0x80;
const TABLE_ENTRIES: usize = 989;
const SLOT_FOOTER: usize = 0xFDC;

// Fields of the active master page.
const MASTER_LOGICAL_DIR: usize = 0x3A8;
/// Three u32 tree roots (logical pages): objects, classes, unclassed UIDs.
const MASTER_TREE_ROOTS: usize = 0xB7C;
/// Three u64 entry counts, in the same order as the roots.
const MASTER_TREE_COUNTS: usize = 0xB88;

/// Largest segment stored on a data page.
pub const SEGMENT_MAX: u32 = 0xF70;

const SLOT_CONTINUES: u16 = 0x8000;
// Selects the twelve-bit slot identity from the descriptor (A10 R6, R9).
const SLOT_MASK: u16 = 0x0fff;

/// One leaf entry of the object tree for a 1-based segment of an object (A10 R6–R9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub segment: u32,
    pub uid: u32,
    /// Raw descriptor for data segments (A10 R6). Class-tree entries store a class ID here.
    pub length: u32,
    /// Physical page for data-page segments, logical page for slotted ones.
    pub page: u32,
}

impl Entry {
    pub fn is_slotted(&self) -> bool {
        self.slot() != 0
    }

    fn slot(&self) -> u16 {
        descriptor_slot(self.length)
    }

    pub fn len(&self) -> usize {
        usize::from(self.length as u16)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn descriptor_slot(descriptor: u32) -> u16 {
    (descriptor >> 16) as u16 & SLOT_MASK
}

pub struct Database<'a> {
    bytes: Storage<'a>,
    logical: BTreeMap<u32, u32>,
    entries: Vec<Entry>,
    /// (UID, class ID), sorted by UID.
    classes: Vec<(u32, u32)>,
    /// UIDs listed in the third tree. They have no class entry.
    unclassed: Vec<u32>,
    /// The encoding of object data.
    encoding: Encoding,
    /// Records reads for `indd audit`.
    recorder: Option<Recorder>,
}

fn corrupt(msg: impl Into<String>) -> Error {
    Error::Corrupt(msg.into())
}

impl<'a> Database<'a> {
    pub fn open(container: &Container<'a>) -> Result<Database<'a>, Error> {
        let master = container.active * PAGE_SIZE;
        let mut db = Database {
            bytes: Storage::Slice(container.bytes),
            logical: BTreeMap::new(),
            entries: Vec::new(),
            classes: Vec::new(),
            unclassed: Vec::new(),
            encoding: Encoding::of(&container.header),
            recorder: None,
        };
        let db_pages = container.master().db_pages;
        db.initialize(master, db_pages)?;
        Ok(db)
    }

    pub fn open_file(
        file: std::fs::File,
    ) -> Result<(Database<'static>, crate::Header, usize), Error> {
        let bytes = Storage::file(file)?;
        let head = bytes.read(0..2 * PAGE_SIZE)?;
        let (header, active, masters) = crate::container::select_master_pages(&head)?;
        let master = active * PAGE_SIZE;
        let db_pages = masters[active].db_pages;
        drop(head);
        let contig = masters[active].database_len();
        if contig > bytes.len() as u64 || db_pages < 2 {
            return Err(corrupt("database extends outside file"));
        }
        let mut db = Database {
            bytes,
            logical: BTreeMap::new(),
            entries: Vec::new(),
            classes: Vec::new(),
            unclassed: Vec::new(),
            encoding: Encoding::of(&header),
            recorder: None,
        };
        db.initialize(master, db_pages)?;
        Ok((db, header, contig as usize))
    }

    fn initialize(&mut self, master: usize, db_pages: u32) -> Result<(), Error> {
        let directory = self.u32(master + MASTER_LOGICAL_DIR)?;
        if directory >= db_pages {
            return Err(Error::NoDatabase {
                db_pages,
                directory,
            });
        }
        self.read_logical_table(directory)?;
        let mut trees: [Vec<Entry>; 3] = Default::default();
        for (i, tree) in trees.iter_mut().enumerate() {
            let root = self.u32(master + MASTER_TREE_ROOTS + 4 * i)?;
            let expected = self.u32(master + MASTER_TREE_COUNTS + 8 * i)? as usize;
            if self.u32(master + MASTER_TREE_COUNTS + 8 * i + 4)? != 0 || expected > 2_000_000 {
                return Err(corrupt("tree exceeds two million entry limit"));
            }
            self.walk(root, 0, tree, &mut BTreeSet::new(), expected)?;
            if tree.len() != expected {
                return Err(corrupt(format!(
                    "tree {i} has {} entries, master page says {expected}",
                    tree.len()
                )));
            }
        }
        let [entries, classes, unclassed] = trees;
        self.entries = entries;
        self.classes = classes.iter().map(|e| (e.uid, e.length)).collect();
        self.unclassed = unclassed.iter().map(|e| e.uid).collect();
        Ok(())
    }

    fn u16(&self, offset: usize) -> Result<u16, Error> {
        let b = self.bytes.read(
            offset
                ..offset
                    .checked_add(2)
                    .ok_or_else(|| corrupt("offset overflow"))?,
        )?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&self, offset: usize) -> Result<u32, Error> {
        let b = self.bytes.read(
            offset
                ..offset
                    .checked_add(4)
                    .ok_or_else(|| corrupt("offset overflow"))?,
        )?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn page_type(&self, page: u32) -> Result<u32, Error> {
        let base = (page as usize)
            .checked_mul(PAGE_SIZE)
            .ok_or_else(|| corrupt("page offset outside address range"))?;
        self.u32(base + TRAILER_TYPE)
    }

    fn expect_type(&self, page: u32, expected: u32) -> Result<usize, Error> {
        let actual = self.page_type(page)?;
        if actual != expected {
            return Err(corrupt(format!(
                "page {page} has type {actual}, expected {expected}"
            )));
        }
        Ok(page as usize * PAGE_SIZE)
    }

    fn read_logical_table(&mut self, dir_page: u32) -> Result<(), Error> {
        let dir = self.expect_type(dir_page, page_type::LOGICAL_DIR)?;
        for j in 0..TABLE_ENTRIES {
            let table_page = self.u32(dir + TABLE_START + 4 * j)?;
            if table_page == 0 {
                continue;
            }
            let table = self.expect_type(table_page, page_type::LOGICAL_TABLE)?;
            for i in 0..TABLE_ENTRIES {
                let physical = self.u32(table + TABLE_START + 4 * i)?;
                if physical != 0 {
                    self.logical
                        .insert((j * TABLE_ENTRIES + i) as u32, physical);
                }
            }
        }
        Ok(())
    }

    /// Physical page for a logical page number.
    pub fn physical(&self, logical: u32) -> Result<u32, Error> {
        self.logical
            .get(&logical)
            .copied()
            .ok_or_else(|| corrupt(format!("logical page {logical} is not mapped")))
    }

    fn walk(
        &self,
        logical: u32,
        depth: usize,
        out: &mut Vec<Entry>,
        visited: &mut BTreeSet<u32>,
        limit: usize,
    ) -> Result<(), Error> {
        if depth > 32 || !visited.insert(logical) {
            return Err(corrupt("object tree is too deep or repeats a page"));
        }
        let page = self.physical(logical)?;
        let base = page as usize * PAGE_SIZE;
        let count = self.u32(base)? as usize;
        match self.page_type(page)? {
            page_type::TREE_LEAF => {
                if count > 255 || out.len().saturating_add(count) > limit {
                    return Err(corrupt("leaf count outside page/resource bound"));
                }
                for i in 0..count {
                    let o = base + 4 + 16 * i;
                    out.push(Entry {
                        segment: self.u32(o)?,
                        uid: self.u32(o + 4)?,
                        length: self.u32(o + 8)?,
                        page: self.u32(o + 12)?,
                    });
                }
            }
            page_type::TREE_INTERIOR => {
                if count == 0 || count > 340 {
                    return Err(corrupt("interior count outside page"));
                }
                // child, then (segment, uid) key and child, repeated.
                let mut children = vec![self.u32(base + 4)?];
                for i in 1..count {
                    children.push(self.u32(base + 4 + 12 * i)?);
                }
                for child in children {
                    self.walk(child, depth + 1, out, visited, limit)?;
                }
            }
            other => {
                return Err(corrupt(format!("tree page {page} has type {other}")));
            }
        }
        Ok(())
    }

    /// Leaf entries in (UID, segment) order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Class ID of object `uid`.
    pub fn class_of(&self, uid: u32) -> Option<u32> {
        self.classes
            .binary_search_by_key(&uid, |&(u, _)| u)
            .ok()
            .map(|i| self.classes[i].1)
    }

    /// All (UID, class ID) pairs, sorted by UID.
    pub fn classes(&self) -> &[(u32, u32)] {
        &self.classes
    }

    /// UIDs that have no class (listed in the third tree).
    pub fn unclassed(&self) -> &[u32] {
        &self.unclassed
    }

    /// The UIDs of all objects, in ascending order.
    pub fn uids(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, e)| *i == 0 || self.entries[i - 1].uid != e.uid)
            .map(|(_, e)| e.uid)
    }

    /// Object `uid` with its class, or `None` if it has no data.
    pub fn get(&self, uid: u32) -> Result<Option<crate::Object>, Error> {
        Ok(self.object(uid)?.map(|bytes| crate::Object {
            uid,
            class: self.class_of(uid),
            bytes,
            encoding: self.encoding,
            recorder: self.recorder.clone(),
        }))
    }

    /// Record what is read from this database's objects (`indd audit`).
    pub fn set_recorder(&mut self, recorder: Recorder) {
        self.recorder = Some(recorder);
    }

    /// The recorder set with [`Database::set_recorder`].
    pub fn recorder(&self) -> Option<&Recorder> {
        self.recorder.as_ref()
    }

    /// The encoding of object data in this database.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The complete byte stream of object `uid`, or `None` if it doesn't exist.
    pub fn object(&self, uid: u32) -> Result<Option<Vec<u8>>, Error> {
        let start = self.entries.partition_point(|e| e.uid < uid);
        let parts = self.entries[start..].iter().take_while(|e| e.uid == uid);
        let mut out = Vec::new();
        let mut found = false;
        for (i, e) in parts.enumerate() {
            if out.len().saturating_add(e.len()) > 64 * 1024 * 1024 {
                return Err(corrupt("object exceeds 64 MiB materialization limit"));
            }
            if e.segment as usize != i + 1 {
                return Err(corrupt(format!(
                    "object {uid} is missing segment {}",
                    i + 1
                )));
            }
            self.read_entry(e, &mut out)?;
            found = true;
        }
        Ok(found.then_some(out))
    }

    pub fn has_object(&self, uid: u32) -> bool {
        let at = self.entries.partition_point(|e| e.uid < uid);
        self.entries.get(at).is_some_and(|e| e.uid == uid)
    }
    pub fn object_len(&self, uid: u32) -> Option<usize> {
        let at = self.entries.partition_point(|e| e.uid < uid);
        let parts = self.entries[at..].iter().take_while(|e| e.uid == uid);
        let mut found = false;
        let mut total = 0usize;
        for e in parts {
            found = true;
            total = total.saturating_add(e.len());
        }
        found.then_some(total)
    }
    pub fn stream_object(
        &self,
        uid: u32,
        mut writer: impl std::io::Write,
        limit: usize,
    ) -> Result<usize, Error> {
        let total = self
            .object_len(uid)
            .ok_or_else(|| corrupt("stream object missing"))?;
        if total > limit {
            return Err(corrupt("stream object exceeds resource limit"));
        }
        let at = self.entries.partition_point(|e| e.uid < uid);
        let mut buffer = Vec::with_capacity(65536);
        for (i, e) in self.entries[at..]
            .iter()
            .take_while(|e| e.uid == uid)
            .enumerate()
        {
            if e.segment as usize != i + 1 {
                return Err(corrupt("missing object segment"));
            }
            buffer.clear();
            self.read_entry(e, &mut buffer)?;
            writer.write_all(&buffer)?;
        }
        Ok(total)
    }
    pub fn read_range(&self, start: usize, len: usize) -> Result<Vec<u8>, Error> {
        if len > 16 * 1024 * 1024 {
            return Err(corrupt("metadata range exceeds 16 MiB"));
        }
        Ok(self
            .bytes
            .read(
                start
                    ..start
                        .checked_add(len)
                        .ok_or_else(|| corrupt("range overflow"))?,
            )?
            .into_owned())
    }
    pub fn storage_stats(&self) -> (u64, u64) {
        self.bytes.stats()
    }
}

/// File images built in code, for tests of the layers above the database.
#[cfg(test)]
pub(crate) mod synthetic {
    use super::*;

    /// A file image with one data page per object, starting at page 1.
    pub fn image(objects: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = vec![0u8; PAGE_SIZE * (objects.len() + 1)];
        for (i, (_, _, data)) in objects.iter().enumerate() {
            assert!(data.len() <= SEGMENT_MAX as usize);
            let base = (i + 1) * PAGE_SIZE;
            bytes[base..base + data.len()].copy_from_slice(data);
            bytes[base + TRAILER_TYPE..base + TRAILER_TYPE + 4]
                .copy_from_slice(&page_type::DATA.to_le_bytes());
        }
        bytes
    }

    /// The database of an image made by [`image`] from the same objects
    /// (UID, class, chunk bytes).
    pub fn database<'a>(bytes: &'a [u8], objects: &[(u32, u32, Vec<u8>)]) -> Database<'a> {
        let mut entries: Vec<Entry> = objects
            .iter()
            .enumerate()
            .map(|(i, (uid, _, data))| Entry {
                segment: 1,
                uid: *uid,
                length: data.len() as u32,
                page: i as u32 + 1,
            })
            .collect();
        entries.sort_by_key(|e| e.uid);
        let mut classes: Vec<(u32, u32)> = objects.iter().map(|o| (o.0, o.1)).collect();
        classes.sort_unstable();
        Database {
            bytes: Storage::Slice(bytes),
            logical: BTreeMap::new(),
            entries,
            classes,
            unclassed: Vec::new(),
            encoding: Encoding::default(),
            recorder: None,
        }
    }

    /// An object of class `class` made of chunks (ID, data), in
    /// `encoding`.
    pub fn object(
        uid: u32,
        class: u32,
        chunks: &[(u32, Vec<u8>)],
        encoding: Encoding,
    ) -> crate::Object {
        let mut bytes = Vec::new();
        for (id, data) in chunks {
            bytes.extend_from_slice(&encoding.u32_bytes(*id));
            bytes.extend_from_slice(&encoding.u32_bytes(data.len() as u32));
            bytes.extend_from_slice(data);
        }
        crate::Object {
            uid,
            class: Some(class),
            bytes,
            encoding,
            recorder: None,
        }
    }

    /// A flag byte and an in-object string of single-byte characters, as
    /// stored in `encoding` (in big-endian data the string tag comes
    /// before the flag; `docs/format/big-endian.md`).
    pub fn flagged_string(encoding: Encoding, flag: u8, s: &str) -> Vec<u8> {
        let tag = encoding.string_tag();
        let mut out = if encoding.big_endian() {
            vec![tag, flag, 0]
        } else {
            vec![flag, tag, 0]
        };
        out.extend_from_slice(&encoding.u16_bytes(s.len() as u16));
        if !s.is_empty() {
            out.extend_from_slice(&encoding.u16_bytes(0x4000 | s.len() as u16));
            out.extend_from_slice(s.as_bytes());
        }
        out
    }

    /// Object bytes made of chunks (ID, data).
    pub fn chunks(chunks: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (id, data) in chunks {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_lengths() {
        let data = Entry {
            segment: 1,
            uid: 5,
            length: 0xF70,
            page: 214,
        };
        assert!(!data.is_slotted());
        assert_eq!(data.len(), 0xF70);
        let slotted = Entry {
            segment: 1,
            uid: 2,
            length: 0x0002_0010,
            page: 4,
        };
        assert!(slotted.is_slotted());
        assert_eq!(slotted.len(), 0x10);
    }

    /// A database whose logical page 7 is physical page 1, a slotted page
    /// with one record in slot 1 at offset 0x10.
    fn slotted(record: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; PAGE_SIZE * 2];
        let base = PAGE_SIZE;
        bytes[base + TRAILER_TYPE..base + TRAILER_TYPE + 4]
            .copy_from_slice(&page_type::SLOTTED.to_le_bytes());
        bytes[base + SLOT_FOOTER - 4..base + SLOT_FOOTER].copy_from_slice(&0x10u32.to_le_bytes());
        bytes[base + SLOT_FOOTER..base + SLOT_FOOTER + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[base + 0x10..base + 0x10 + record.len()].copy_from_slice(record);
        bytes
    }

    fn slotted_db(bytes: &[u8]) -> Database<'_> {
        Database {
            bytes: Storage::Slice(bytes),
            logical: BTreeMap::from([(7, 1)]),
            entries: Vec::new(),
            classes: Vec::new(),
            unclassed: Vec::new(),
            encoding: Encoding::default(),
            recorder: None,
        }
    }

    /// A continued record whose pointer leads back to itself.
    fn cyclic_record(fragment: &[u8]) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend_from_slice(&((12 + fragment.len()) as u16).to_le_bytes());
        r.extend_from_slice(&(1 | SLOT_CONTINUES).to_le_bytes());
        r.extend_from_slice(&(1u32 << 16).to_le_bytes());
        r.extend_from_slice(&7u32.to_le_bytes());
        r.extend_from_slice(fragment);
        r
    }

    #[test]
    fn cyclic_continuations_end_with_an_error() {
        for fragment in [&[][..], &[1][..]] {
            let bytes = slotted(&cyclic_record(fragment));
            let db = slotted_db(&bytes);
            let mut out = Vec::new();
            assert!(db.read_slotted(7, 1, 100, &mut out).is_err());
            assert!(out.len() < 100);
        }
    }

    #[test]
    fn large_slot_numbers_are_an_error() {
        let bytes = slotted(&cyclic_record(&[1]));
        let db = slotted_db(&bytes);
        assert!(db.read_slotted(7, 0xFFFF, 4, &mut Vec::new()).is_err());
    }

    #[test]
    fn direct_descriptor_ignores_high_bits_without_becoming_a_slot() {
        let objects = [(7, 5, b"direct".to_vec())];
        let bytes = synthetic::image(&objects);
        let mut db = synthetic::database(&bytes, &objects);
        db.entries[0].length |= 0xf000_0000;
        assert!(!db.entries[0].is_slotted());
        assert_eq!(db.object_len(7), Some(6));
        assert_eq!(db.object(7).unwrap().unwrap(), b"direct");
        db.entries[0].page += 1 << 20;
        assert!(matches!(db.object(7), Err(Error::Corrupt(_))));
    }

    #[test]
    fn slotted_read_uses_twelve_bit_identity_and_aligned_pointer() {
        let mut bytes = slotted(&[8, 0, 1, 0x70, b'a', b'b', 0xff, 0xff]);
        bytes[PAGE_SIZE + SLOT_FOOTER - 4] |= 3;
        let mut out = vec![b':'];
        slotted_db(&bytes).read_slotted(7, 1, 2, &mut out).unwrap();
        assert_eq!(out, b":ab");
    }

    #[test]
    fn continuation_uses_only_twelve_slot_bits_from_next_descriptor() {
        let mut first = cyclic_record(b"one");
        first[4..8].copy_from_slice(&0xf001_ffffu32.to_le_bytes());
        first[8..12].copy_from_slice(&8u32.to_le_bytes());
        let mut bytes = slotted(&first);
        bytes.extend_from_slice(&slotted(&[8, 0, 1, 0, b't', b'w', b'o', 0])[PAGE_SIZE..]);
        let mut db = slotted_db(&bytes);
        db.logical.insert(8, 2);
        let mut out = Vec::new();
        db.read_slotted(7, 1, 6, &mut out).unwrap();
        assert_eq!(out, b"onetwo");
    }

    #[test]
    fn slotted_read_checks_declared_slot_count_and_aligned_record_bounds() {
        for (count, pointer, length) in [
            (0, 0x10u32, 4u16),
            (1, 0xfdc, 4),
            (1, 0x13, 3),
            (1, 0x10, 0xfcd),
        ] {
            let mut bytes = slotted(&[4, 0, 1, 0]);
            bytes[PAGE_SIZE + SLOT_FOOTER] = count;
            bytes[PAGE_SIZE + SLOT_FOOTER - 4..PAGE_SIZE + SLOT_FOOTER]
                .copy_from_slice(&pointer.to_le_bytes());
            bytes[PAGE_SIZE + 0x10..PAGE_SIZE + 0x12].copy_from_slice(&length.to_le_bytes());
            let result = slotted_db(&bytes).read_slotted(7, 1, 0, &mut Vec::new());
            assert!(matches!(result, Err(Error::Corrupt(_))));
        }
    }

    #[test]
    fn synthetic_database_reads_objects() {
        let objects = [(5, 9, synthetic::chunks(&[(0x10, vec![1, 2, 3])]))];
        let bytes = synthetic::image(&objects);
        let db = synthetic::database(&bytes, &objects);
        assert_eq!(db.class_of(5), Some(9));
        let o = db.get(5).unwrap().unwrap();
        assert_eq!(o.chunk(0x10), Some(&[1u8, 2, 3][..]));
    }
}
