//! Downsample premultiplied RGBA, discarding an unmatched last row or column.
use super::box_mean;
use tiny_skia::Pixmap;

pub(super) fn halve(src: &Pixmap, allowance: Option<u64>) -> Option<Pixmap> {
    if allowance.is_some_and(|budget| src.data().len() as u64 > budget) {
        halve_row_pairs(src)
    } else {
        halve_reference(src)
    }
}

fn halve_row_pairs(src: &Pixmap) -> Option<Pixmap> {
    let w = src.width() as usize;
    let mut out = Pixmap::new(src.width() / 2, src.height() / 2)?;
    let input = src.data();
    let stride = w * 4;
    let dst = out.data_mut();
    let rows = dst.chunks_exact_mut((w / 2) * 4);
    for (pair, row) in input.chunks_exact(2 * stride).zip(rows) {
        let (top, bottom) = pair.split_at(stride);
        let (upper, _) = top.as_chunks::<8>();
        let (lower, _) = bottom.as_chunks::<8>();
        let (pixels, _) = row.as_chunks_mut::<4>();
        for ((a, b), pixel) in upper.iter().zip(lower).zip(pixels) {
            for c in 0..4 {
                pixel[c] = box_mean(a[c], a[c + 4], b[c], b[c + 4]);
            }
        }
    }
    Some(out)
}

fn halve_reference(src: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (src.width(), src.height());
    if w < 2 || h < 2 {
        return None;
    }
    let (nw, nh) = (w / 2, h / 2);
    let mut out = Pixmap::new(nw, nh)?;
    let s = src.data();
    let d = out.data_mut();
    let stride = (w * 4) as usize;
    for y in 0..nh as usize {
        for x in 0..nw as usize {
            let i = (2 * y) * stride + 2 * x * 4;
            for c in 0..4 {
                d[(y * nw as usize + x) * 4 + c] = box_mean(
                    s[i + c],
                    s[i + 4 + c],
                    s[i + stride + c],
                    s[i + stride + 4 + c],
                );
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_pairs_match_the_reference_at_every_level_and_budget_boundary() {
        for w in [1, 2, 3, 7, 8, 9, 16, 31, 32, 33, 129] {
            for h in [1, 2, 3, 8, 17] {
                let mut src = Pixmap::new(w, h).unwrap();
                let mut state = 123456789u32;
                for pixel in src.data_mut().chunks_exact_mut(4) {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let [r, g, b, a] = state.to_le_bytes();
                    pixel.copy_from_slice(&[r.min(a), g.min(a), b.min(a), a]);
                }
                loop {
                    let size = src.data().len() as u64;
                    let reference = halve(&src, None);
                    for budget in [0, size - 1, size, size + 1] {
                        assert_eq!(
                            halve(&src, Some(budget)),
                            reference,
                            "{w}×{h}, {budget} bytes"
                        );
                    }
                    let Some(next) = reference else { break };
                    src = next;
                }
            }
        }
    }
}
