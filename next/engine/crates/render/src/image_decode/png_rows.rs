//! Reuse pointwise display conversions across identical scanlines in large RGBA previews.

pub(super) fn transform(data: &mut [u8], stride: usize, mut convert: impl FnMut(&mut [u8])) {
    // Probe one adjacent pair per band. Photos keep the contiguous conversion loop.
    for band in data.chunks_mut(stride.saturating_mul(32)) {
        let (first, rest) = band.split_at(stride);
        if rest.get(..stride) != Some(first) {
            convert(band);
            continue;
        }
        let mut remaining = band;
        while !remaining.is_empty() {
            let (row, tail) = remaining.split_at_mut(stride);
            let repeats = tail
                .chunks_exact(stride)
                .take_while(|other| *other == row)
                .count();
            let (copies, next) = tail.split_at_mut(repeats * stride);
            convert(row);
            for copy in copies.chunks_exact_mut(stride) {
                copy.copy_from_slice(row);
            }
            remaining = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::transform;

    #[test]
    fn equal_rows_are_reused_only_after_all_channels_match() {
        let mut original = Vec::new();
        for y in 0..67u8 {
            let alpha = match y {
                0..=15 => 0,
                16..=31 => 1,
                32..=63 => y,
                _ => 255,
            };
            original.extend_from_slice(&[13, 67, 253, 128, 0, 1, 2, alpha]);
        }
        let convert = |bytes: &mut [u8]| {
            for pixel in bytes.chunks_exact_mut(4) {
                pixel[0] ^= pixel[3];
                pixel[3] = 255 - pixel[3];
            }
        };
        let mut expected = original.clone();
        convert(&mut expected);
        let mut lengths = Vec::new();
        transform(&mut original, 8, |part| {
            lengths.push(part.len());
            convert(part);
        });
        assert_eq!(original, expected);
        assert_eq!(lengths, [8, 8, 32 * 8, 8]);
    }
}
