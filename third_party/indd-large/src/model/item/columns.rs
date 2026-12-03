use crate::object::Encoding;
use crate::{Error, model::Reader};

impl Reader<'_> {
    pub(super) fn text_frame_column_count(
        &self,
        frame: u32,
        columns: &[u8],
    ) -> Result<Option<u32>, Error> {
        let count = self.cursor(columns).i32()?;
        if count > 0 {
            return Ok(Some(count as u32));
        }
        self.warn(format!(
            "text frame {frame}: invalid column count {count}; column preferences omitted"
        ));
        Ok(None)
    }
}

fn flag(encoding: Encoding, bytes: &[u8], offset: usize) -> Option<bool> {
    encoding.u16_at(bytes, offset).map(|value| value != 0)
}

pub(super) fn fixed_width(encoding: Encoding, columns: &[u8]) -> bool {
    flag(encoding, columns, 12).unwrap_or(false)
}

pub(super) fn rule_override(encoding: Encoding, rule: Option<&[u8]>) -> Option<bool> {
    flag(encoding, rule?, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::{ByteOrder, Version};

    #[test]
    fn flags_read_both_bytes_and_exclude_adjacent_fields() {
        for order in [ByteOrder::Little, ByteOrder::Big] {
            let enc = Encoding::new(order, Version::default());
            for value in [0, 1, 256] {
                let mut columns = [0xff; 22];
                columns[12..14].copy_from_slice(&enc.u16_bytes(value));
                assert_eq!(fixed_width(enc, &columns), value != 0);
                assert_eq!(rule_override(enc, Some(&columns[12..])), Some(value != 0));
            }
            assert_eq!(rule_override(enc, None), None);
            assert_eq!(rule_override(enc, Some(&[1])), None);
        }
    }
}
