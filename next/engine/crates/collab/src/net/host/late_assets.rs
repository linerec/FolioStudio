//! Asset files that reach the relay after a space was closed (design 16-30).
//!
//! A file is kept only when a verified late document change of the same device, assignment
//! and object names its reference (`folio:ref/<id>`). The bytes are checked chunk by chunk
//! against the signed transfer offer, then by SHA-256 and size, and stored once under
//! `late/assets/<sha256>` of that space. Nothing enters the project `assets/` folder here.
use super::{missing, state};
use crate::{
    model::layout::Operation,
    net::mail_asset::{MAX_BYTES, Transfer},
    store::{
        blobs::{Digest, publish_verified},
        journal::{Journal, child},
        state::InboxEntry,
    },
};
use folio_collab_proto::frame::CHUNK_BYTES;
use folio_project::{hash::sha256_file, util::hex};
use std::{collections::BTreeSet, fs, io, io::Write, path::Path};

/// Total size of the late asset files kept for one closed space.
pub(super) const SPACE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Reference ids (`folio:ref/<id>`) named by attribute values of a late change.
pub(super) fn references(edit: &InboxEntry) -> BTreeSet<String> {
    let mut texts = Vec::new();
    match edit {
        InboxEntry::Object(m) => texts.push(m.change.xml.as_str()),
        InboxEntry::Layout(m) => {
            if let Operation::Create { xml, story, .. } = &m.layout.operation {
                texts.push(xml.as_str());
                texts.extend(story.iter().map(|(_, s)| s.as_str()));
            }
        }
    }
    let mut out = BTreeSet::new();
    for text in texts {
        let Ok(ix) = folio_edit::xml::Index::scan(text) else {
            continue;
        };
        for n in 0..ix.nodes.len() {
            for a in ix.attrs(text, n) {
                let name = &text[a.name.0..a.name.1];
                if let Some(id) = ix
                    .value(text, n, name)
                    .and_then(|v| v.strip_prefix("folio:ref/").map(str::to_owned))
                {
                    out.insert(id);
                }
            }
        }
    }
    out
}

pub(super) fn target(edit: &InboxEntry) -> (&str, &str, &str) {
    match edit {
        InboxEntry::Object(m) => (&m.device, &m.change.assignment, &m.change.object),
        InboxEntry::Layout(m) => (&m.device, &m.layout.assignment, m.layout.operation.id()),
    }
}

/// True when a kept late change of `device` for the same assignment and object names the
/// transfer's reference.
pub(super) fn wanted(late: &[InboxEntry], device: &str, transfer: &Transfer) -> bool {
    late.iter().any(|edit| {
        target(edit) == (device, &transfer.assignment, &transfer.object)
            && references(edit).contains(&transfer.offer.reference)
    })
}

/// Checks a signed transfer against the closed space: the sending device and person, the
/// reference slot of that device, an assignment of that person for the same document, the
/// size limits, and a kept late change that uses it.
pub(super) fn admit(
    record: &state::Record,
    journal: &Journal,
    late: &[InboxEntry],
    person: &str,
    device: &str,
    transfer: &Transfer,
    wire_bytes: u64,
) -> io::Result<Admission> {
    let space = &record.state.space;
    let offer = &transfer.offer;
    let slot = offer
        .reference
        .strip_prefix('r')
        .and_then(|s| u64::from_str_radix(s, 16).ok())
        .filter(|n| offer.reference == format!("r{n:x}"));
    let Some(d) = space.devices.get(device).filter(|d| d.allowed && d.person == person) else {
        return Err(missing());
    };
    if transfer.wire_size()? != wire_bytes
        || offer.bytes == 0
        || offer.bytes > MAX_BYTES
        || !slot.is_some_and(|n| d.ids().contains(&n))
        || !space
            .assignments
            .get(&transfer.assignment)
            .is_some_and(|a| a.person == person && a.document == transfer.document)
    {
        return Err(missing());
    }
    if !wanted(late, device, transfer) {
        return Ok(Admission::Unreferenced);
    }
    let path = child(&journal.late_assets()?, offer.hash.as_str(), false)?;
    if matches(&path, &offer.hash, offer.bytes)? {
        return Ok(Admission::Kept);
    }
    if journal.late_asset_usage()?.1.saturating_add(offer.bytes) > SPACE_BYTES {
        return Err(missing());
    }
    Ok(Admission::Receive(path))
}

pub(super) enum Admission {
    /// No kept late change uses the file: leave it on the relay.
    Unreferenced,
    /// The same bytes are already kept.
    Kept,
    /// Receive the bytes into this path.
    Receive(std::path::PathBuf),
}

fn matches(path: &Path, hash: &Digest, bytes: u64) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(m) if m.len() == bytes => Ok(sha256_file(path)?.0 == hash.as_str()),
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Opened plaintext of the relay chunk at a wire offset. The first chunk is already open.
pub(super) trait Chunks {
    async fn open(&mut self, wire_offset: u64) -> io::Result<Vec<u8>>;
}

/// Writes the transfer to `path` only after every chunk carried the same signed offer at the
/// expected offset and the whole file matches its hash and size.
pub(super) async fn receive(
    chunks: &mut impl Chunks,
    first: &[u8],
    transfer: &Transfer,
    path: &Path,
) -> io::Result<()> {
    let dir = path.parent().ok_or_else(missing)?;
    let stage = child(dir, &format!(".receive-{}", hex(&state::random::<8>()?)), false)?;
    let result = async {
        let mut file = fs::File::create_new(&stage)?;
        let mut written = 0u64;
        let mut wire_offset = 0u64;
        while written < transfer.offer.bytes {
            let opened;
            let plain = if wire_offset == 0 {
                first
            } else {
                opened = chunks.open(wire_offset).await?;
                &opened
            };
            let (same, offset, data) = Transfer::unpack(plain, wire_offset)?;
            if same != *transfer || offset != written || data.is_empty() {
                return Err(missing());
            }
            file.write_all(data)?;
            written += data.len() as u64;
            wire_offset += CHUNK_BYTES as u64;
        }
        file.sync_all()?;
        drop(file);
        publish_verified(&stage, path, &transfer.offer.hash, transfer.offer.bytes)
    }
    .await;
    let _ = fs::remove_file(&stage);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{layout::Request, receive::Change},
        net::assets::Offer,
        store::state::{Incoming, IncomingLayout},
    };
    use folio_collab_proto::{device::DeviceKeys, envelope::Address};

    struct Sealed {
        wires: Vec<Vec<u8>>,
        keys: DeviceKeys,
        sender: DeviceKeys,
        address: Address,
        tamper: Option<usize>,
    }
    impl Chunks for Sealed {
        async fn open(&mut self, wire_offset: u64) -> io::Result<Vec<u8>> {
            let n = (wire_offset / CHUNK_BYTES as u64) as usize;
            let mut plain = self
                .address
                .open(&self.keys, &self.sender.pin(), &self.wires.get(n).ok_or_else(missing)?[32..])?;
            if self.tamper == Some(n) {
                let last = plain.len() - 1;
                plain[last] ^= 1;
            }
            Ok(plain)
        }
    }

    fn sealed(bytes: &[u8], declared: Option<Digest>) -> (Transfer, Sealed, std::path::PathBuf) {
        let root = std::env::temp_dir().join(folio_project::util::uuid_v4());
        fs::create_dir_all(&root).unwrap();
        let root = folio_project::manifest::create(&root, "Late").unwrap().root;
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("assets/new.png"), bytes).unwrap();
        let mut t = Transfer::snapshot(
            &root,
            &root,
            &serde_json::json!({"path":"assets/new.png","object":"u10","document":"issue","reference":"r1a","assignment":"a1"}),
        )
        .unwrap();
        let source = t.path(&root).unwrap();
        if let Some(hash) = declared {
            t.offer.hash = hash;
        }
        let sender = DeviceKeys::restore(&[1; 32], &[2; 32]).unwrap();
        let keys = DeviceKeys::restore(&[3; 32], &[4; 32]).unwrap();
        let address = Address { space: [0; 16], sender: [1; 16], recipient: [2; 16], message: [3; 16] };
        let mut file = fs::File::open(source).unwrap();
        let mut wires = Vec::new();
        let mut offset = 0;
        while offset < t.wire_size().unwrap() {
            let wire = t.seal_at(&mut file, offset, &address, &sender, &keys.pin()).unwrap();
            offset += wire.len() as u64;
            wires.push(wire);
        }
        let out = root.join("late");
        fs::create_dir_all(&out).unwrap();
        (t, Sealed { wires, keys, sender, address, tamper: None }, out)
    }

    fn run(t: &Transfer, s: &mut Sealed, path: &Path) -> io::Result<()> {
        let first = s.address.open(&s.keys, &s.sender.pin(), &s.wires[0][32..]).unwrap();
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(receive(s, &first, t, path))
    }

    #[test]
    fn keeps_whole_verified_file_and_rejects_tampered_or_mislabelled_bytes() {
        let bytes: Vec<u8> = (0..CHUNK_BYTES * 2 + 77).map(|n| (n % 251) as u8).collect();
        let (t, mut s, dir) = sealed(&bytes, None);
        let path = dir.join(t.offer.hash.as_str());
        s.tamper = Some(1);
        assert!(run(&t, &mut s, &path).is_err());
        assert!(!path.exists());
        s.tamper = None;
        run(&t, &mut s, &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no staging file is left");
        let (t, mut s, dir) = sealed(&bytes, Some(Digest::of(b"other")));
        let path = dir.join(t.offer.hash.as_str());
        assert!(run(&t, &mut s, &path).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn only_changes_of_the_same_device_assignment_and_object_reference_a_file() {
        let t = Transfer {
            offer: Offer { reference: "r1a".into(), hash: Digest::of(b"x"), bytes: 1, name: "a.png".into() },
            document: "issue".into(),
            assignment: "a1".into(),
            object: "u10".into(),
            replaces: None,
        };
        let object = |device: &str, object: &str, xml: &str| {
            InboxEntry::Object(Incoming {
                review_overlap: false,
                device: device.into(),
                request: "q".into(),
                change: Change {
                    document: "issue".into(),
                    object: object.into(),
                    assignment: "a1".into(),
                    base: Digest::of(b"b"),
                    xml: xml.into(),
                },
            })
        };
        let linked = r#"<Rectangle Self="u10"><Image Self="u11"><Link Self="u12" LinkResourceURI="folio:ref/r1a"/></Image></Rectangle>"#;
        assert!(wanted(&[object("d", "u10", linked)], "d", &t));
        assert!(!wanted(&[object("e", "u10", linked)], "d", &t));
        assert!(!wanted(&[object("d", "u20", linked)], "d", &t));
        assert!(!wanted(&[object("d", "u10", r#"<Rectangle Self="u10">folio:ref/r1a</Rectangle>"#)], "d", &t));
        let layout = InboxEntry::Layout(IncomingLayout {
            device: "d".into(),
            request: "q".into(),
            layout: Request {
                assignment: "a1".into(),
                page: "p".into(),
                base: Digest::of(b"b"),
                operation: Operation::Create { id: "u10".into(), xml: linked.into(), story: None },
            },
        });
        assert!(wanted(&[layout], "d", &t));
    }
}
