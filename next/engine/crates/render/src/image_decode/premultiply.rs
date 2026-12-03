//! Convert straight RGBA8 colours to tiny-skia's premultiplied RGBA8.
pub(super) fn apply(data: &mut [u8], large_preview: bool) {
    #[cfg(target_arch = "x86_64")]
    if large_preview && std::is_x86_feature_detected!("avx2") {
        // SAFETY: The running CPU and OS support AVX2.
        unsafe { avx2(data) };
        return;
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = large_preview;
    scalar(data);
}

fn scalar(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        let a = u16::from(px[3]);
        if a < 255 {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx2(data: &mut [u8]) {
    use std::arch::x86_64::*;

    // Each 128-bit half contains four RGBA pixels.
    let indices = _mm256_broadcastsi128_si256(_mm_setr_epi32(
        0x03030303, 0x07070707, 0x0b0b0b0b, 0x0f0f0f0f,
    ));
    let alpha_bytes = _mm256_set1_epi32(-0x01000000);
    let zero = _mm256_setzero_si256();
    let (groups, tail) = data.as_chunks_mut::<32>();
    for group in groups {
        // SAFETY: Each group has exactly 32 writable bytes. Alignment is not required.
        let rgba = unsafe { _mm256_loadu_si256(group.as_ptr().cast()) };
        if _mm256_testc_si256(rgba, alpha_bytes) != 0 {
            continue;
        }
        let alpha = _mm256_shuffle_epi8(rgba, indices);
        let color = _mm256_or_si256(rgba, alpha_bytes); // 255 × alpha preserves the alpha byte.
        let scale = |c, a| {
            // For 0..=65025, round(product / 255) = ((product + 128) * 257) >> 16.
            let biased = _mm256_add_epi16(_mm256_mullo_epi16(c, a), _mm256_set1_epi16(128));
            _mm256_mulhi_epu16(biased, _mm256_set1_epi16(257))
        };
        let lo = scale(
            _mm256_unpacklo_epi8(color, zero),
            _mm256_unpacklo_epi8(alpha, zero),
        );
        let hi = scale(
            _mm256_unpackhi_epi8(color, zero),
            _mm256_unpackhi_epi8(alpha, zero),
        );
        unsafe { _mm256_storeu_si256(group.as_mut_ptr().cast(), _mm256_packus_epi16(lo, hi)) };
    }
    scalar(tail);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_preview_matches_on_both_sides_of_the_allowance() {
        use super::super::{ImageMode, decode};
        use folio_color::{BlendSpace, Colors};
        use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

        let row: Vec<u8> = (0..19u8)
            .flat_map(|x| {
                [
                    x * 8,
                    255 - x,
                    x * 11,
                    [0, 1, 127, 254, 255][usize::from(x) % 5],
                ]
            })
            .collect();
        let mut pixels = row.repeat(35);
        pixels[row.len() * 18 - 1] ^= 1;
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&pixels, 19, 35, ExtendedColorType::Rgba8)
            .unwrap();
        let rgb: Vec<_> = pixels.chunks_exact(4).flat_map(|p| &p[..3]).copied().collect();
        let mut opaque = Vec::new();
        PngEncoder::new(&mut opaque)
            .write_image(&rgb, 19, 35, ExtendedColorType::Rgb8)
            .unwrap();
        let mut keyed = opaque.clone();
        // Insert a tRNS chunk after IHDR. Its transparent RGB key is the first pixel, (0, 255, 0).
        keyed.splice(33..33, *b"\0\0\0\x06tRNS\0\0\0\xff\0\0\xd0\x3e\x33\x7c");
        let size = pixels.len() as u64;
        let colors = Colors::default();
        for blend in [BlendSpace::Rgb, BlendSpace::Cmyk] {
            for proxy in [false, true] {
                let mode = ImageMode { blend, proxy };
                for (image, first_alpha) in [(&png, 0), (&opaque, 255), (&keyed, 0)] {
                    let reference = decode(image, mode, &colors, None).unwrap();
                    assert_eq!(reference.data()[3], first_alpha);
                    for budget in [size - 1, size, size + 1] {
                        assert_eq!(
                            decode(image, mode, &colors, Some(budget)).unwrap().data(),
                            reference.data()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn all_colors_and_alpha_values_match_scalar() {
        let mut original = Vec::new();
        for color in 0..=255u8 {
            for alpha in 0..=255u8 {
                original.extend([color, color ^ alpha, 255 - color, alpha]);
            }
        }
        let mut expected = original.clone();
        apply(&mut expected, false);
        apply(&mut original, true);
        assert_eq!(original, expected);
    }

    #[test]
    fn unaligned_pixels_opaque_groups_and_short_tails_match_scalar() {
        for pixels in 0..=31 {
            let mut bytes = [0x79; 130];
            let end = 1 + pixels * 4;
            for (i, px) in bytes[1..end].chunks_exact_mut(4).enumerate() {
                px.copy_from_slice(&[19, i as u8, 235, if i < 8 { 255 } else { (i * 7) as u8 }]);
            }
            let mut expected = bytes;
            apply(&mut expected[1..end], false);
            apply(&mut bytes[1..end], true);
            assert_eq!(bytes, expected);
        }
    }
}
