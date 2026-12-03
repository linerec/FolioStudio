//! Decode large YCbCr previews directly into their final four-channel buffer.

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

pub(super) fn decode(bytes: &[u8], allowance: u64) -> Option<(u32, u32, Vec<u8>)> {
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    if decoder.input_colorspace()? != ColorSpace::YCbCr {
        return None;
    }
    let (w, h) = decoder.dimensions()?;
    let size = w.checked_mul(h)?.checked_mul(4)?;
    if size as u64 <= allowance || decoder.output_buffer_size()? != size {
        return None;
    }
    let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    image::Limits::default()
        .reserve_buffer(w, h, image::ColorType::Rgba8)
        .ok()?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(size).ok()?;
    rgba.resize(size, 0);
    decoder.decode_into(&mut rgba).ok()?;
    Some((w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::decode;
    use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};

    #[test]
    fn odd_edges_and_single_pixels_match_the_rgb_decoder() {
        for (w, h) in [(1, 17), (16, 15), (51, 37)] {
            let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 53 + i / 7) as u8).collect();
            let mut jpeg = Vec::new();
            JpegEncoder::new(&mut jpeg)
                .encode(&rgb, w, h, ExtendedColorType::Rgb8)
                .unwrap();
            let expected = image::load_from_memory(&jpeg).unwrap().into_rgba8();
            let size = expected.as_raw().len() as u64;
            assert!(decode(&jpeg, size).is_none());
            assert_eq!(
                decode(&jpeg, size - 1).unwrap(),
                (w, h, expected.into_raw())
            );
        }
    }

    #[test]
    fn progressive_subsampled_pixels_match_the_rgb_decoder() {
        let jpeg = include_bytes!("progressive-420.jpg");
        let expected = image::load_from_memory(jpeg).unwrap().into_rgba8();
        assert_eq!(decode(jpeg, 0).unwrap(), (35, 19, expected.into_raw()));
    }

    #[test]
    fn opaque_preview_matches_the_premultiplied_pixmap_for_page_and_proxy_modes() {
        use super::super::{ImageMode, decode as pixmap};
        use folio_color::{BlendSpace, Colors};

        let jpeg = include_bytes!("progressive-420.jpg");
        let colors = Colors::default();
        for blend in [BlendSpace::Rgb, BlendSpace::Cmyk] {
            for proxy in [false, true] {
                let mode = ImageMode { blend, proxy };
                let reference = pixmap(jpeg, mode, &colors, None).unwrap();
                let direct = pixmap(jpeg, mode, &colors, Some(0)).unwrap();
                assert_eq!((direct.width(), direct.height()), (reference.width(), reference.height()));
                assert_eq!(direct.data(), reference.data());
                assert!(direct.data().chunks_exact(4).all(|px| px[3] == 255));
            }
        }
    }

    #[test]
    fn leaves_grayscale_and_invalid_jpegs_to_the_normal_decoder() {
        let mut gray = Vec::new();
        JpegEncoder::new(&mut gray)
            .encode(&[0, 123, 255], 3, 1, ExtendedColorType::L8)
            .unwrap();
        assert!(decode(&gray, 0).is_none());
        assert!(decode(&[0xff, 0xd8, 1], 0).is_none());
    }
}
