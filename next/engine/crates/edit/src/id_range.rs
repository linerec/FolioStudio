use super::{EditError, Editor};
use std::ops::RangeInclusive;

/// Both endpoints are usable. u128 distinguishes "used u64::MAX" from "one ID left".
#[derive(Clone)]
pub(crate) struct Numbers {
    next: u128,
    end: u64,
    scanned: bool,
    assigned: bool,
}

impl Default for Numbers {
    fn default() -> Self { Self { next: 1, end: u64::MAX, scanned: false, assigned: false } }
}

impl Numbers {
    fn lease(&self, range: RangeInclusive<u64>) -> Result<Self, EditError> {
        let (start, end) = range.into_inner();
        if start == 0 || start > end || (self.assigned && start <= self.end) ||
            (self.scanned && u128::from(start) < self.next) {
            return Err(EditError::new("invalid", "expected a fresh, increasing nonzero ID range"));
        }
        Ok(Self { next: start.into(), end, scanned: false, assigned: true })
    }

    fn see(&mut self, id: u64) {
        if id <= self.end { self.next = self.next.max(u128::from(id) + 1); }
    }

    fn observe(&mut self, text: &str, prefix: &str) {
        let bytes = text.as_bytes();
        let object = prefix == "u";
        // Keep the ordinary editor's quoted and space-separated object ID scan.
        // Link URIs may also follow "$ID/" or end directly before a fragment.
        let ordinary = object && !self.assigned;
        let boundary = |b| if ordinary { matches!(b, b'"' | b' ') } else { xml_boundary(b) };
        for (i, _) in text.match_indices(prefix) {
            if object && (i == 0 || !boundary(bytes[i - 1])) { continue; }
            let start = i + prefix.len();
            let len = bytes[start..].iter().take_while(|b| b.is_ascii_hexdigit()).count();
            let end = start + len;
            let ends = bytes.get(end).map_or(!object, |&b| boundary(b) || (!object && matches!(b, b'?' | b'#')));
            if len != 0 && ends &&
                let Ok(id) = u64::from_str_radix(&text[start..end], 16) { self.see(id); }
        }
    }

    fn observe_references(&mut self, text: &str) {
        for prefix in ["folio:ref/r", "folio:path-ref/r", "folio:url-ref/r"] {
            self.observe(text, prefix);
        }
    }

    fn issue(&mut self, prefix: char) -> Result<String, EditError> {
        if self.next > self.end.into() { return Err(EditError::new("idRangeExhausted", "ID range exhausted")); }
        let n = self.next;
        self.next += 1;
        Ok(format!("{prefix}{n:x}"))
    }
}

fn xml_boundary(b: u8) -> bool { b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'<' | b'>') }

impl Editor {
    /// Starts or renews the two leases atomically. The host includes manifest-only reference IDs.
    pub fn set_id_ranges<'a>(&mut self, objects: RangeInclusive<u64>, references: RangeInclusive<u64>,
                             manifest_ids: impl IntoIterator<Item = &'a str>) -> Result<(), EditError> {
        let object_ids = self.object_ids.lease(objects)?;
        let mut reference_ids = self.reference_ids.lease(references)?;
        for id in manifest_ids {
            if let Some(n) = id.strip_prefix('r').and_then(|s| u64::from_str_radix(s, 16).ok()) { reference_ids.see(n); }
        }
        self.object_ids = object_ids;
        self.reference_ids = reference_ids;
        Ok(())
    }

    pub(crate) fn allocate_object_id(&mut self) -> Result<String, EditError> {
        if !self.object_ids.scanned {
            for text in self.parts.values() { self.object_ids.observe(text, "u"); }
            self.object_ids.scanned = true;
        }
        self.object_ids.issue('u')
    }

    /// Returns the reference key used by the manifest and by folio:ref/<key>.
    pub fn allocate_link_reference_id(&mut self) -> Result<String, EditError> {
        if !self.reference_ids.assigned { return Err(EditError::new("invalid", "set reference ID range first")); }
        if !self.reference_ids.scanned {
            for text in self.parts.values() { self.reference_ids.observe_references(text); }
            self.reference_ids.scanned = true;
        }
        self.reference_ids.issue('r')
    }

    pub(crate) fn observe_external_ids(&mut self, text: &str) {
        if self.object_ids.scanned { self.object_ids.observe(text, "u"); }
        if self.reference_ids.scanned { self.reference_ids.observe_references(text); }
    }
}
