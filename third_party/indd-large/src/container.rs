//! The page and contiguous-object layout of an INDD file. See
//! `docs/format/container.md`.

use crate::{ByteOrder, Error, Header};

/// INDD files are made of pages of this size.
pub const PAGE_SIZE: usize = 4096;

/// Starts every contiguous object header.
pub const CONTIG_HEADER_GUID: [u8; 16] = [
    0xDE, 0x39, 0x39, 0x79, 0x51, 0x88, 0x4B, 0x6C, 0x8E, 0x63, 0xEE, 0xF8, 0xAE, 0xE0, 0xDD, 0x38,
];

/// Starts every contiguous object trailer.
pub const CONTIG_TRAILER_GUID: [u8; 16] = [
    0xFD, 0xCE, 0xDB, 0x70, 0xF7, 0x86, 0x4B, 0x4F, 0xA4, 0xD3, 0xC7, 0x28, 0xB3, 0x41, 0x71, 0x06,
];

const MARKER_LEN: usize = 32;
const SEQUENCE_OFFSET: usize = 0x108;
const DB_PAGES_OFFSET: usize = 0x118;
const CHECKSUM_OFFSET: usize = PAGE_SIZE - 4;
const XMP_START: &[u8] = b"<?xpacket begin=";

/// The little-endian u32 at `offset`. The callers check the length first;
/// like slice indexing, this panics if `bytes` is too short.
fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]))
}

/// The little-endian u64 at `offset`; see [`le_u32`].
fn le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|i| bytes[offset + i]))
}

/// One of the two master pages at the start of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MasterPage {
    /// Generation number. Higher valid generation wins; ties select page 1.
    pub sequence: u64,
    /// Number of database pages, including the two master pages. The
    /// contiguous objects start right after them.
    pub db_pages: u32,
}

impl MasterPage {
    pub(crate) fn database_len(self) -> u64 {
        u64::from(self.db_pages) * PAGE_SIZE as u64
    }

    fn parse(page: &[u8]) -> MasterPage {
        MasterPage {
            sequence: le_u64(page, SEQUENCE_OFFSET),
            db_pages: le_u32(page, DB_PAGES_OFFSET),
        }
    }
}

/// Computes the checksum of a 4096-byte page (A10 R1).
fn page_checksum(page: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut cumulative = 0u32;
    for lane in 0..8 {
        for offset in (lane..PAGE_SIZE).step_by(8) {
            if offset < CHECKSUM_OFFSET {
                sum += u32::from(page[offset]);
            }
            cumulative += sum;
        }
    }
    (cumulative % 65521) << 16 | (sum % 65521)
}

fn valid_master(page: &[u8]) -> bool {
    let stored = le_u32(page, CHECKSUM_OFFSET);
    page.starts_with(&crate::header::SIGNATURE) && (stored == 0 || stored == page_checksum(page))
}

/// Validates and chooses the master page for both reading routes (A10 R2–R5).
pub(crate) fn select_master_pages(bytes: &[u8]) -> Result<(Header, usize, [MasterPage; 2]), Error> {
    let Some(pair) = bytes.get(..2 * PAGE_SIZE) else {
        Header::parse(&bytes[..bytes.len().min(PAGE_SIZE)])?;
        return Err(Error::Truncated {
            needed: 2 * PAGE_SIZE,
            got: bytes.len(),
        });
    };
    let (first, second) = pair.split_at(PAGE_SIZE);
    let pages = [first, second];
    let masters = pages.map(MasterPage::parse);
    let active = (0..2)
        .filter(|&i| valid_master(pages[i]))
        .max_by_key(|&i| (masters[i].sequence, i));
    let Some(active) = active else {
        if !pages
            .iter()
            .any(|page| page.starts_with(&crate::header::SIGNATURE))
        {
            Header::parse(first)?;
        }
        return Err(Error::Corrupt("no valid master page".into()));
    };
    Ok((Header::parse(pages[active])?, active, masters))
}

/// A copy of one database object, stored as a contiguous byte stream after
/// the database pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContigObject<'a> {
    /// File offset of the object's header marker.
    pub offset: usize,
    pub uid: u32,
    pub class_id: u32,
    pub data: &'a [u8],
}

#[derive(Debug, Clone)]
pub struct Container<'a> {
    pub(crate) bytes: &'a [u8],
    pub header: Header,
    /// Index (0 or 1) of the active master page.
    pub active: usize,
    pub masters: [MasterPage; 2],
}

impl<'a> Container<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Container<'a>, Error> {
        let (header, active, masters) = select_master_pages(bytes)?;
        // Every complete file holds at least its database pages
        // (container.md).
        let needed = masters[active].database_len();
        if needed > bytes.len() as u64 {
            return Err(Error::Truncated {
                needed: usize::try_from(needed).unwrap_or(usize::MAX),
                got: bytes.len(),
            });
        }
        Ok(Container {
            bytes,
            header,
            active,
            masters,
        })
    }

    pub fn database(&self) -> Result<crate::Database<'a>, Error> {
        crate::Database::open(self)
    }

    pub fn master(&self) -> MasterPage {
        self.masters[self.active]
    }

    /// File offset where the contiguous objects start.
    pub fn contig_start(&self) -> usize {
        self.master().db_pages as usize * PAGE_SIZE
    }

    pub fn contig_objects(&self) -> ContigObjects<'a> {
        ContigObjects {
            bytes: self.bytes,
            pos: self.contig_start(),
            done: false,
        }
    }

    /// The XMP packet, from `<?xpacket begin=` to the end of the packet.
    pub fn xmp(&self) -> Result<Option<&'a [u8]>, Error> {
        for obj in self.contig_objects() {
            if let Some(packet) = xmp_packet(obj?.data, self.header.byte_order) {
                return Ok(Some(packet));
            }
        }
        Ok(None)
    }
}

/// An XMP object is a u32 packet length followed by the packet. Some files
/// store the length in the other byte order, so both are accepted. The
/// packet can be shorter than the object: the rest is left over from an
/// earlier, longer packet (`docs/format/container.md`).
fn xmp_packet(data: &[u8], order: ByteOrder) -> Option<&[u8]> {
    if data.len() < 4 + XMP_START.len() {
        return None;
    }
    let room = data.len() - 4;
    let len = order.read_u32(data, 0) as usize;
    let swapped = order.read_u32(data, 0).swap_bytes() as usize;
    let len = [len, swapped]
        .into_iter()
        .find(|&n| n == room)
        .or_else(|| [len, swapped].into_iter().find(|&n| n <= room))?;
    let packet = &data[4..4 + len];
    packet.starts_with(XMP_START).then_some(packet)
}

pub struct ContigObjects<'a> {
    bytes: &'a [u8],
    pos: usize,
    done: bool,
}

impl<'a> Iterator for ContigObjects<'a> {
    type Item = Result<ContigObject<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let b = self.bytes;
        let start = self.pos;
        // The objects end at the first position without a header marker.
        // What follows is padding, sometimes with stale bytes from earlier saves.
        if start + MARKER_LEN > b.len() || b[start..start + 16] != CONTIG_HEADER_GUID {
            self.done = true;
            return None;
        }
        let uid = le_u32(b, start + 16);
        let class_id = le_u32(b, start + 20);
        let len = le_u32(b, start + 24) as usize;
        let data_start = start + MARKER_LEN;
        let trailer = data_start + len;
        let valid = trailer + MARKER_LEN <= b.len()
            && b[trailer..trailer + 16] == CONTIG_TRAILER_GUID
            && le_u32(b, trailer + 16) == uid
            && le_u32(b, trailer + 24) as usize == len;
        if !valid {
            self.done = true;
            return Some(Err(Error::BadContigObject { offset: start }));
        }
        self.pos = trailer + MARKER_LEN;
        Some(Ok(ContigObject {
            offset: start,
            uid,
            class_id,
            data: &b[data_start..trailer],
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::SIGNATURE;

    fn master(sequence: u64, db_pages: u32) -> Vec<u8> {
        let mut p = vec![0u8; PAGE_SIZE];
        p[..16].copy_from_slice(&SIGNATURE);
        p[0x10..0x18].copy_from_slice(b"DOCUMENT");
        p[0x18] = 1;
        p[0x1D] = 20;
        p[SEQUENCE_OFFSET..SEQUENCE_OFFSET + 8].copy_from_slice(&sequence.to_le_bytes());
        p[DB_PAGES_OFFSET..DB_PAGES_OFFSET + 4].copy_from_slice(&db_pages.to_le_bytes());
        p
    }

    fn contig(uid: u32, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for guid in [CONTIG_HEADER_GUID, CONTIG_TRAILER_GUID] {
            if guid == CONTIG_TRAILER_GUID {
                out.extend_from_slice(data);
            }
            out.extend_from_slice(&guid);
            out.extend_from_slice(&uid.to_le_bytes());
            out.extend_from_slice(&0xC000_0000u32.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&u32::MAX.to_le_bytes());
        }
        out
    }

    fn file(seq: [u64; 2], objects: &[Vec<u8>]) -> Vec<u8> {
        let mut f = master(seq[0], 3);
        f.extend(master(seq[1], 3));
        f.extend(vec![0u8; PAGE_SIZE]);
        for o in objects {
            f.extend_from_slice(o);
        }
        f.resize(f.len().next_multiple_of(PAGE_SIZE), 0);
        f
    }

    fn xmp_object(packet: &[u8]) -> Vec<u8> {
        let mut data = (packet.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(packet);
        contig(7, &data)
    }

    #[test]
    fn reports_missing_database_pages_as_truncated() {
        let mut f = master(1, 129);
        f.extend(master(0, 129));
        f.extend(vec![0u8; PAGE_SIZE]);
        assert!(matches!(
            Container::parse(&f),
            Err(Error::Truncated { needed, got }) if needed == 129 * PAGE_SIZE && got == 3 * PAGE_SIZE
        ));
    }

    #[test]
    fn rejects_page_counts_larger_than_a_32_bit_file_offset() {
        let mut bytes = master(2, 1 << 20);
        bytes.extend(master(1, 2));
        assert!(matches!(
            Container::parse(&bytes),
            Err(Error::Truncated { needed, got })
                if needed == usize::try_from(1u64 << 32).unwrap_or(usize::MAX)
                    && got == 2 * PAGE_SIZE
        ));
    }

    #[test]
    fn reports_short_file_of_another_kind_as_not_indd() {
        assert!(matches!(
            Container::parse(b"%PDF-1.5 a short file of another kind"),
            Err(Error::NotIndd)
        ));
    }

    #[test]
    fn picks_master_with_higher_sequence() {
        for (seq, active) in [
            ([1 << 32, u32::MAX as u64], 0),
            ([0, u64::MAX], 1),
            ([8, 8], 1),
        ] {
            let bytes = file(seq, &[]);
            let c = Container::parse(&bytes).unwrap();
            assert_eq!(c.active, active);
            assert_eq!(c.masters.map(|m| m.sequence), seq);
        }
    }

    fn seal_master(bytes: &mut [u8], index: usize) {
        let page = &mut bytes[index * PAGE_SIZE..(index + 1) * PAGE_SIZE];
        let sum = page_checksum(page);
        page[0xffc..].copy_from_slice(&sum.to_le_bytes());
    }

    #[test]
    fn bad_newer_master_falls_back_to_valid_signature_and_checksum() {
        let mut bytes = file([2, 1], &[]);
        seal_master(&mut bytes, 0);
        seal_master(&mut bytes, 1);
        bytes[0x200] ^= 1;
        assert_eq!(Container::parse(&bytes).unwrap().active, 1);
        bytes[PAGE_SIZE + 0x200] ^= 1;
        assert!(matches!(Container::parse(&bytes), Err(Error::Corrupt(_))));
    }

    #[test]
    fn bad_first_signature_does_not_hide_valid_second_master() {
        let mut bytes = file([9, 7], &[]);
        bytes[0] ^= 1;
        bytes[PAGE_SIZE + 0x18] = 2;
        let c = Container::parse(&bytes).unwrap();
        assert_eq!(c.active, 1);
        assert_eq!(c.header.byte_order, ByteOrder::Big);
    }

    #[test]
    fn zero_master_checksum_accepts_changed_page() {
        let mut bytes = file([4, 5], &[]);
        seal_master(&mut bytes, 0);
        bytes[PAGE_SIZE + 0x200] = 0xA5;
        assert_eq!(Container::parse(&bytes).unwrap().active, 1);
    }

    #[test]
    fn checksum_matches_independent_lane_vectors() {
        for (offset, weight) in [(0, 4096), (1, 3584), (7, 512), (8, 4095), (0xffb, 2049)] {
            let mut page = [0; PAGE_SIZE];
            page[offset] = 1;
            page[CHECKSUM_OFFSET..].fill(255);
            assert_eq!(page_checksum(&page), weight << 16 | 1, "offset {offset}");
        }
    }

    #[test]
    fn finds_xmp_after_other_objects() {
        let packet = b"<?xpacket begin=\"\" id=\"x\"?><x/>";
        let f = file([1, 2], &[contig(1, b"other"), xmp_object(packet)]);
        let c = Container::parse(&f).unwrap();
        assert_eq!(c.contig_objects().count(), 2);
        assert_eq!(c.xmp().unwrap(), Some(&packet[..]));
    }

    #[test]
    fn xmp_packet_ignores_leftover_bytes() {
        let packet = b"<?xpacket begin=\"\" id=\"x\"?><x/>";
        let mut data = (packet.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(packet);
        data.extend_from_slice(b"stale tail of an older packet");
        let f = file([1, 2], &[contig(7, &data)]);
        let c = Container::parse(&f).unwrap();
        assert_eq!(c.xmp().unwrap(), Some(&packet[..]));
    }

    #[test]
    fn stops_at_padding() {
        let f = file([1, 2], &[contig(1, b"abc")]);
        let objs: Vec<_> = Container::parse(&f).unwrap().contig_objects().collect();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].as_ref().unwrap().data, b"abc");
    }

    #[test]
    fn reports_bad_trailer() {
        let mut obj = contig(1, b"abc");
        obj[32 + 3] ^= 0xFF; // corrupt trailer GUID
        let f = file([1, 2], &[obj]);
        let c = Container::parse(&f).unwrap();
        let first = c.contig_objects().next().unwrap();
        assert!(matches!(first, Err(Error::BadContigObject { offset }) if offset == 3 * PAGE_SIZE));
    }
}
