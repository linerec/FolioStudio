//! Keep large opaque grayscale PNG previews in their native one-byte representation until zoomed.
use crate::ImageMode;
use folio_color::{BlendSpace, Colors};
use image::{DynamicImage, GrayImage, ImageDecoder};
use tiny_skia::Pixmap;

pub(crate) struct GrayPreview {
    pixels: GrayImage,
    colors: Box<[[u8; 4]; 256]>,
}

impl GrayPreview {
    pub fn decode(bytes: &[u8], allowance: u64, mode: ImageMode, colors: &Colors) -> Option<Self> {
        // Only attempt the compact path for an 8-bit grayscale IHDR over the worker's allowance.
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") || bytes.get(24..26)? != [8, 0] {
            return None;
        }
        let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
        let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
        let rgba_bytes = u64::from(width)
            .checked_mul(u64::from(height))?
            .checked_mul(4)?;
        if rgba_bytes <= allowance
            || width > i32::MAX as u32 / 4
            || usize::try_from(rgba_bytes).is_err()
        {
            return None;
        }
        // A grayscale PNG with a transparency key expands to gray+alpha and uses the usual decoder.
        let mut limits = image::Limits::default();
        let mut decoder = image::codecs::png::PngDecoder::with_limits(
            std::io::Cursor::new(bytes),
            limits.clone(),
        )
        .ok()?;
        if decoder.color_type() != image::ColorType::L8 {
            return None;
        }
        limits.reserve(decoder.total_bytes()).ok()?;
        decoder.set_limits(limits).ok()?;
        let DynamicImage::ImageLuma8(pixels) = DynamicImage::from_decoder(decoder).ok()? else {
            return None;
        };
        let mut ramp = GrayImage::from_fn(256, 1, |x, _| image::Luma([x as u8]));
        ramp.set_color_space(pixels.color_space()).ok()?;
        let rgba = DynamicImage::ImageLuma8(ramp).to_rgba8();
        let colors = Box::new(std::array::from_fn(|i| {
            let p = rgba.get_pixel(i as u32, 0).0;
            if mode.blend == BlendSpace::Cmyk {
                let [r, g, b] = colors.gray_through_cmyk(p[0]);
                [r, g, b, 255]
            } else {
                p
            }
        }));
        Some(Self { pixels, colors })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.pixels.dimensions()
    }

    pub(super) fn resample(&self, transform: &folio_model::Affine, area: (i64, i64, i64, i64)) -> Option<(Pixmap, i64, i64)> {
        crate::sampling::resample_pixels(self.pixels.as_raw(), self.dimensions(),
            |sample| self.colors[usize::from(*sample)], transform, area)
    }

    pub fn original(&self) -> Pixmap {
        let (w, h) = self.dimensions();
        let mut out = Pixmap::new(w, h).expect("validated grayscale preview dimensions");
        for (dst, &sample) in out.data_mut().chunks_exact_mut(4).zip(self.pixels.as_raw()) {
            dst.copy_from_slice(&self.colors[usize::from(sample)]);
        }
        out
    }

    pub fn half(&self) -> Option<Pixmap> {
        let (w, h) = self.dimensions();
        let mut out = Pixmap::new(w / 2, h / 2)?;
        let stride = w as usize;
        let row_bytes = out.width() as usize * 4;
        let rows = out.data_mut().chunks_exact_mut(row_bytes);
        let identity = self.colors.iter().enumerate().all(|(i, &color)| {
            let gray = i as u8;
            color == [gray, gray, gray, 255]
        });
        let mut previous: Option<(&[u8], &[u8])> = None;
        let mut misses = 0;
        for (index, (pair, row)) in self
            .pixels
            .as_raw()
            .chunks_exact(stride * 2)
            .zip(rows)
            .enumerate()
        {
            if let Some((prev_pair, prev_row)) = previous
                // Photos rarely repeat. Sample occasionally until a repeat starts.
                && (misses < 4 || index % 16 == 0)
                && pair == prev_pair
            {
                row.copy_from_slice(prev_row);
                misses = 0;
            } else {
                misses += 1;
                let (top, bottom) = pair.split_at(stride);
                let blocks = top
                    .chunks_exact(2)
                    .zip(bottom.chunks_exact(2))
                    .zip(row.chunks_exact_mut(4));
                if identity {
                    for ((a, b), pixel) in blocks {
                        let gray = super::box_mean(a[0], a[1], b[0], b[1]);
                        pixel.copy_from_slice(&[gray, gray, gray, 255]);
                    }
                } else {
                    for ((a, b), pixel) in blocks {
                        let [p, q, r, s] =
                            [a[0], a[1], b[0], b[1]].map(|i| self.colors[usize::from(i)]);
                        for c in 0..3 {
                            pixel[c] = super::box_mean(p[c], q[c], r[c], s[c]);
                        }
                        pixel[3] = 255;
                    }
                }
            }
            previous = Some((pair, row));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CachedImage, Original};
    use super::*;
    use image::{ImageEncoder, codecs::png::PngEncoder};

    fn png(w: u32, h: u32, gray_alpha: bool) -> Vec<u8> {
        let (channels, ty) = if gray_alpha {
            (2, image::ExtendedColorType::La8)
        } else {
            (1, image::ExtendedColorType::L8)
        };
        let samples = (0..w * h * channels)
            .map(|i| i.wrapping_mul(113) as u8)
            .collect::<Vec<_>>();
        let mut encoded = Vec::new();
        PngEncoder::new(&mut encoded)
            .write_image(&samples, w, h, ty)
            .unwrap();
        encoded
    }

    #[test]
    fn identity_and_single_mapped_shade_match_the_full_color_filter() {
        let mut gray = GrayPreview {
            pixels: GrayImage::from_fn(513, 9, |x, y| image::Luma([(x + 17 * y) as u8])),
            colors: Box::new(std::array::from_fn(|i| [i as u8, i as u8, i as u8, 255])),
        };
        for last in [[255, 255, 255, 255], [255, 191, 255, 255]] {
            gray.colors[255] = last;
            let expected = super::super::halve(&gray.original(), None).unwrap();
            assert_eq!(gray.half().unwrap().data(), expected.data());
        }
    }

    #[test]
    fn repeated_pairs_and_single_row_changes_match_the_full_color_filter() {
        let pattern = [0u8, 1, 0, 1, 0, 2, 0, 2, 3, 2, 3, 2, 4];
        let gray = GrayPreview {
            pixels: GrayImage::from_fn(33, pattern.len() as u32, |x, y| {
                image::Luma([(x as u8).wrapping_mul(13) ^ pattern[y as usize]])
            }),
            colors: Box::new(std::array::from_fn(|i| {
                let v = i as u8;
                [v.wrapping_mul(5), v.rotate_left(3), 255 - v, 255]
            })),
        };
        let expected = super::super::halve(&gray.original(), None).unwrap();
        assert_eq!(gray.half().unwrap().data(), expected.data());
    }

    #[test]
    fn compact_levels_match_reference_in_both_zoom_directions() {
        for (w, h) in [(61, 31), (1, 17), (28, 2), (32, 32)] {
            let bytes = png(w, h, false);
            for blend in [BlendSpace::Rgb, BlendSpace::Cmyk] {
                let mode = ImageMode {
                    blend,
                    proxy: false,
                };
                let colors = Colors::unmanaged();
                for initial in [0.01, 1.0] {
                    let compact = CachedImage::decode(&bytes, mode, &colors, Some(0)).unwrap();
                    let reference = CachedImage::decode(&bytes, mode, &colors, None).unwrap();
                    assert!(matches!(
                        compact.source(),
                        Original::Gray(_)
                    ));
                    for scale in [initial, 0.25, 0.03125, 0.75, 0.5, 0.499, 0.25] {
                        let (got, k) = compact.level_for(scale);
                        let (want, m) = reference.level_for(scale);
                        assert_eq!(
                            (k, got.width(), got.height(), got.data()),
                            (m, want.width(), want.height(), want.data())
                        );
                    }
                    assert_eq!(compact.original().data(), reference.original().data());
                }
            }
        }
    }

    #[test]
    fn cropped_original_samples_match_full_rgba_without_expanding() {
        use folio_model::Affine;
        let bytes = png(61, 47, false);
        for blend in [BlendSpace::Rgb, BlendSpace::Cmyk] {
            let mode = ImageMode { blend, proxy: false };
            let colors = Colors::unmanaged();
            let compact = CachedImage::decode(&bytes, mode, &colors, Some(0)).unwrap();
            let reference = CachedImage::decode(&bytes, mode, &colors, None).unwrap();
            for (sx, sy) in [(0.5, 0.75), (-1.25, 1.5), (2.75, -1.25)] {
                let transform = Affine::translate(17.3, 19.9).then_inner(&Affine::scale(sx, sy));
                let (source, factor) = compact.drawing_level((sx * sy).abs().sqrt(), true);
                assert!(matches!(source, Original::Gray(_)));
                assert_eq!(factor, 1.0);
                for area in [(4, 3, 29, 33), (25, 31, 70, 65), (105, 106, 108, 109)] {
                    let got = source.resample(&transform, area);
                    let want = crate::sampling::resample_box(&reference.original(), &transform, area);
                    assert_eq!(got.map(|(p, x, y)| (p.take(), x, y)), want.map(|(p, x, y)| (p.take(), x, y)));
                }
            }
            assert!(matches!(compact.source(), Original::Gray(_)));
            assert!(matches!(compact.drawing_level(0.499, true).0, Original::Rgba(_)));
            assert!(matches!(compact.drawing_level(1.0, false).0, Original::Rgba(_)));
        }
    }

    #[test]
    fn respects_allowance_and_uses_fallback_for_alpha_and_invalid_data() {
        let mode = ImageMode {
            blend: BlendSpace::Rgb,
            proxy: true,
        };
        let colors = Colors::unmanaged();
        let opaque = png(19, 17, false);
        let threshold = 19 * 17 * 4;
        assert!(GrayPreview::decode(&opaque, threshold - 1, mode, &colors).is_some());
        assert!(GrayPreview::decode(&opaque, threshold, mode, &colors).is_none());
        let mut keyed = opaque.clone();
        // tRNS before the first IDAT, with a transparency key of zero and its CRC.
        keyed.splice(
            33..33,
            [
                0, 0, 0, 2, b't', b'R', b'N', b'S', 0, 0, 0x76, 0x93, 0xcd, 0x38,
            ],
        );
        for data in [png(19, 17, true), keyed] {
            let got = CachedImage::decode(&data, mode, &colors, Some(0)).unwrap();
            assert!(matches!(
                got.source(),
                Original::Rgba(_)
            ));
            assert_eq!(
                got.original().data(),
                CachedImage::decode(&data, mode, &colors, None)
                    .unwrap()
                    .original()
                    .data()
            );
        }
        assert!(CachedImage::decode(&opaque[..28], mode, &colors, Some(0)).is_none());
    }
}
