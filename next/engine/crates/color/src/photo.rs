use super::{BlendSpace, Colors};

impl Colors {
    /// Convert a large RGB preview, reusing exact results for recently seen colours.
    pub fn large_photo_to_display(&self, pixels: &mut [u8], blend: BlendSpace) {
        match (blend, &self.rgb_cmyk_px, &self.rgb) {
            (BlendSpace::Cmyk, Some(grid), _) => map_cached(pixels, |rgb| grid.eval_pixel(rgb)),
            (_, _, Some(display)) => map_cached(pixels, |rgb| display.eval(rgb)),
            _ => {}
        }
    }
}

fn map_cached(pixels: &mut [u8], convert: impl Fn([u8; 3]) -> [u8; 3]) {
    let mut entries = [(0u32, [0u8; 3]); 4096];
    for block in pixels.chunks_mut(65536 * 4) {
        if !colours_repeat(block) {
            super::map_pixels(block, &convert);
            continue;
        }
        for pixel in block.chunks_exact_mut(4) {
            let rgb = [pixel[0], pixel[1], pixel[2]];
            let key = rgb_key(pixel);
            let slot = (key.wrapping_mul(0x9e37_79b1) >> 20) as usize;
            let entry = &mut entries[slot];
            if entry.0 != key {
                *entry = (key, convert(rgb));
            }
            pixel[..3].copy_from_slice(&entry.1);
        }
    }
}

fn rgb_key(pixel: &[u8]) -> u32 {
    // The sentinel distinguishes black from a vacant entry. Alpha is preserved separately.
    u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 1])
}

fn colours_repeat(block: &[u8]) -> bool {
    // A short sample avoids lookups throughout a block of photographic grain or noise.
    let mut sample = [0u32; 256];
    let mut repeats = 0;
    for pixel in block.chunks_exact(4).take(256) {
        let key = rgb_key(pixel);
        let entry = &mut sample[(key.wrapping_mul(0x9e37_79b1) >> 24) as usize];
        if *entry == key {
            repeats += 1;
            if repeats == 16 {
                return true;
            }
        }
        *entry = key;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_and_colliding_colours_keep_exact_rgb_and_alpha() {
        let mut pixels: Vec<u8> = (0..8192u32)
            .flat_map(|v| [v as u8, (v >> 8) as u8, (v >> 4) as u8, (v >> 3) as u8])
            .collect();
        // Exercise both choices and retain colliding keys in the cached block.
        pixels.splice(..0, [7; 256 * 4]);
        pixels.resize(65536 * 4, 17);
        let distinct: Vec<_> = (0..8192u32).flat_map(u32::to_le_bytes).collect();
        pixels.extend_from_slice(&distinct);
        assert!(colours_repeat(&pixels));
        assert!(!colours_repeat(&distinct));
        let convert = |[r, g, b]: [u8; 3]| [b ^ r, g ^ 137, r ^ 255];
        let mut expected = pixels.clone();
        super::super::map_pixels(&mut expected, convert);
        map_cached(&mut pixels, convert);
        assert_eq!(pixels, expected);
    }
}
