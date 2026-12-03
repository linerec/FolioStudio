//! Decode packed RGB into the allocation that will hold the preview's RGBA pixels.

use image::{ColorType, ImageDecoder, Limits, codecs::png::PngDecoder};
use std::io::Cursor;

/// The PNG layout used by large-preview transforms, gated by the per-worker budget.
pub(super) fn large_type(bytes: &[u8], allowance: Option<u64>) -> Option<u8> {
    let limit = allowance?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let [8, kind @ (2 | 6)] = bytes.get(24..26)? else {
        return None;
    };
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    let size = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    (size > limit).then_some(*kind)
}

pub(super) fn decode_rgb(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut limits = Limits::default();
    let mut decoder = PngDecoder::with_limits(Cursor::new(bytes), limits.clone()).ok()?;
    // A PNG with a transparency key already expands to RGBA in the ordinary decoder.
    if decoder.color_type() != ColorType::Rgb8 {
        return None;
    }
    let (width, height) = decoder.dimensions();
    limits
        .reserve_buffer(width, height, ColorType::Rgba8)
        .ok()?;
    decoder.set_limits(limits).ok()?;
    let len = usize::try_from(decoder.total_bytes()).ok()?;
    let pixels = len / 3;
    let size = pixels.checked_mul(4)?;
    let mut data = Vec::new();
    data.try_reserve_exact(size).ok()?;
    data.resize(size, 0);
    decoder.read_image(&mut data[..len]).ok()?;
    expand(&mut data);
    Some((width, height, data))
}

fn expand(data: &mut [u8]) {
    let mut end = data.len() / 4;
    // The last quarter's RGBA destination starts beyond the unread RGB.
    // Convert that disjoint range forwards, then repeat on the packed prefix.
    while end >= 4 {
        let start = end - end / 4;
        let (packed, rgba) = data[..end * 4].split_at_mut(start * 4);
        let source = packed[start * 3..end * 3].as_chunks::<3>().0;
        for (&[r, g, b], out) in source.iter().zip(rgba.as_chunks_mut::<4>().0) {
            *out = [r, g, b, 255];
        }
        end = start;
    }
    for index in (0..end).rev() {
        let rgb = index * 3;
        let pixel = [data[rgb], data[rgb + 1], data[rgb + 2], 255];
        data[index * 4..index * 4 + 4].copy_from_slice(&pixel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    #[test]
    fn every_tail_and_odd_scanline_matches_the_image_decoder() {
        for width in 1..=65 {
            let pixels: Vec<_> = (0..width * 3 * 3).map(|i| (i * 139) as u8).collect();
            let mut png = Vec::new();
            PngEncoder::new(&mut png)
                .write_image(&pixels, width, 3, ExtendedColorType::Rgb8)
                .unwrap();
            let size = u64::from(width) * 3 * 4;
            assert_eq!(large_type(&png, None), None);
            assert_eq!(large_type(&png, Some(size)), None);
            assert_eq!(large_type(&png, Some(size - 1)), Some(2));
            let (w, h, actual) = decode_rgb(&png).unwrap();
            assert_eq!((w, h), (width, 3));
            assert_eq!(
                actual,
                image::load_from_memory(&png)
                    .unwrap()
                    .to_rgba8()
                    .as_raw()
                    .as_slice()
            );
        }
    }
    #[test]
    fn keyed_rgb_and_truncated_pixels_return_to_the_general_decoder() {
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&[0, 255, 0, 1, 2, 3], 2, 1, ExtendedColorType::Rgb8)
            .unwrap();
        assert!(decode_rgb(&png[..40]).is_none());
        png.splice(33..33, *b"\0\0\0\x06tRNS\0\0\0\xff\0\0\xd0\x3e\x33\x7c");
        assert_eq!(large_type(&png, Some(0)), Some(2));
        assert!(decode_rgb(&png).is_none());
        assert_eq!(
            image::load_from_memory(&png).unwrap().to_rgba8().as_raw()[3],
            0
        );
    }
}
