//! Time the first grayscale preview load and its first reduction on a benchmark PNG.
use folio_color::{BlendSpace, Colors};
use folio_render::{ImageCache, ImageMode};
use std::time::Instant;

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("expected a grayscale PNG path");
    let cache = ImageCache::new();
    cache.set_preview_image_allowance(0);
    let mode = ImageMode {
        blend: BlendSpace::Rgb,
        proxy: false,
    };
    let colors = Colors::unmanaged();
    let start = Instant::now();
    let image = cache.get(&path, mode, &colors).expect("could not load PNG");
    let loaded = Instant::now();
    let (half, factor) = image.level_for(0.25);
    let reduced = Instant::now();
    assert_eq!(factor, 2.0);
    let hash = half
        .data()
        .iter()
        .fold(0xcbf29ce484222325u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    println!(
        "{}",
        serde_json::json!({
            "width": image.width(), "height": image.height(),
            "halfRgbaFnv64": format!("{hash:016x}"),
            "loadMs": (loaded - start).as_secs_f64() * 1000.0,
            "firstHalfMs": (reduced - loaded).as_secs_f64() * 1000.0,
        })
    );
}
