//! Shared glyph paths, decoded previews, and lazily downsampled image levels.

mod gray;
mod rgba;
mod shared;
use gray::GrayPreview;
use rgba::halve;
use shared::PreviewImages;

use crate::geometry::outline_path;
use crate::image_decode::{ImageMode, decode, header_has_alpha};
use crate::svg;
use folio_color::Colors;
use folio_model::layout::{FontId, GlyphSource};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use tiny_skia::Pixmap;

/// Outline path per (font, glyph); `None` for empty glyphs.
type GlyphPaths = HashMap<(FontId, u16), Option<Arc<tiny_skia::Path>>>;

/// Glyph outlines converted to tiny-skia paths, shared by all renders and threads.
#[derive(Default)]
pub struct GlyphCache {
    paths: RwLock<GlyphPaths>,
}

impl GlyphCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn get(&self, glyphs: &dyn GlyphSource, font: FontId, glyph: u16) -> Option<Arc<tiny_skia::Path>> {
        if let Some(hit) = self.paths.read().expect("render cache lock is not poisoned").get(&(font, glyph)) {
            return hit.clone();
        }
        let path = glyphs.outline(font, glyph).and_then(|cmds| outline_path(&cmds)).map(Arc::new);
        self.paths.write().expect("render cache lock is not poisoned").insert((font, glyph), path.clone());
        path
    }

    pub fn len(&self) -> usize {
        self.paths.read().expect("render cache lock is not poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A decoded image and its halved copies (level k = 1/2^k size), built on demand.
/// Drawing a strongly reduced image from a smaller level is faster and avoids aliasing.
pub struct CachedImage {
    size: (u32, u32),
    allowance: Option<u64>,
    original: Mutex<Original>,
    smaller: Mutex<Vec<Arc<Pixmap>>>,
}

#[derive(Clone)]
pub(crate) enum Original {
    Rgba(Arc<Pixmap>),
    Gray(Arc<GrayPreview>),
}

impl Original {
    pub(crate) fn pixmap(&self) -> Arc<Pixmap> {
        match self {
            Self::Rgba(pixmap) => Arc::clone(pixmap),
            Self::Gray(gray) => Arc::new(gray.original()),
        }
    }

    pub(crate) fn resample(&self, transform: &folio_model::Affine, area: (i64, i64, i64, i64)) -> Option<(Pixmap, i64, i64)> {
        match self {
            Self::Rgba(pixmap) => crate::sampling::resample_box(pixmap, transform, area),
            Self::Gray(gray) => gray.resample(transform, area),
        }
    }
}

impl Original {
    fn full(&mut self) -> Arc<Pixmap> {
        match self {
            Original::Rgba(pixmap) => Arc::clone(pixmap),
            Original::Gray(gray) => {
                let full = Arc::new(gray.original());
                *self = Original::Rgba(Arc::clone(&full));
                full
            }
        }
    }
}

impl CachedImage {
    fn decode(bytes: &[u8], mode: ImageMode, colors: &Colors, allowance: Option<u64>) -> Option<Self> {
        let (size, original) = if let Some(gray) = allowance.and_then(|n| GrayPreview::decode(bytes, n, mode, colors)) {
            (gray.dimensions(), Original::Gray(Arc::new(gray)))
        } else {
            let pixmap = decode(bytes, mode, colors, allowance)?;
            ((pixmap.width(), pixmap.height()), Original::Rgba(Arc::new(pixmap)))
        };
        Some(Self { size, allowance, original: Mutex::new(original), smaller: Mutex::default() })
    }

    pub fn width(&self) -> u32 { self.size.0 }
    pub fn height(&self) -> u32 { self.size.1 }

    pub fn original(&self) -> Arc<Pixmap> {
        self.original.lock().expect("render cache lock is not poisoned").full()
    }

    fn source(&self) -> Original {
        self.original.lock().expect("render cache lock is not poisoned").clone()
    }

    pub(crate) fn drawing_level(&self, device_scale: f64, cropped_axis_aligned: bool) -> (Original, f64) {
        if cropped_axis_aligned && device_scale >= 0.5 {
            return (self.source(), 1.0);
        }
        let (level, factor) = self.level_for(device_scale);
        (Original::Rgba(level), factor)
    }

    /// The level to draw at `device_scale` device pixels per original pixel, and its size factor.
    pub fn level_for(&self, mut device_scale: f64) -> (Arc<Pixmap>, f64) {
        let mut k = 0;
        while device_scale < 0.5 && k < 8 {
            device_scale *= 2.0;
            k += 1;
        }
        if k == 0 {
            return (self.original(), 1.0);
        }
        let mut smaller = self.smaller.lock().expect("render cache lock is not poisoned");
        while smaller.len() < k {
            let next = match smaller.last() {
                Some(last) => halve(last, self.allowance),
                None => match self.source() {
                    Original::Gray(gray) => gray.half(),
                    Original::Rgba(pixmap) => halve(&pixmap, self.allowance),
                },
            };
            let Some(next) = next else { break };
            smaller.push(Arc::new(next));
        }
        let used = k.min(smaller.len());
        if used == 0 { (self.original(), 1.0) }
        else { (Arc::clone(&smaller[used - 1]), (1u32 << used) as f64) }
    }
}


fn box_mean(a: u8, b: u8, c: u8, d: u8) -> u8 {
    ((u16::from(a) + u16::from(b) + u16::from(c) + u16::from(d) + 2) / 4) as u8
}

/// Decoded image per (file, drawing mode, colour conversion key); `None` when it could not
/// be decoded.
type ImageKey = (String, ImageMode, u64);
type DecodedImage = Option<Arc<CachedImage>>;
type DecodedImages = HashMap<ImageKey, DecodedImage>;

/// Decoded preview images, shared across renders, per drawing mode.
#[derive(Default)]
pub struct ImageCache {
    images: Mutex<DecodedImages>,
    preview: std::sync::OnceLock<PreviewImages>,
    svg: Mutex<HashMap<String, Option<Arc<svg::Scene>>>>,
    /// New placements may use their original raster as the preview. Its embedded RGB
    /// profile differs from the document profile already applied to InDesign previews.
    source_colors: Mutex<HashMap<String, Colors>>,
    /// Whether a preview file has an alpha channel (read from its header).
    alpha: Mutex<HashMap<String, bool>>,
}

impl ImageCache {
    pub fn set_preview_image_allowance(&self, bytes: u64) {
        self.preview.get_or_init(|| PreviewImages::new(bytes));
    }

    pub fn svg(&self, path: &str) -> Option<Arc<svg::Scene>> {
        let mut cache = self.svg.lock().expect("render cache lock is not poisoned");
        cache.entry(path.to_owned()).or_insert_with(|| svg::read(std::path::Path::new(path)).ok().map(Arc::new)).clone()
    }

    pub fn register_source_colors(&self, path: String, colors: Colors) {
        self.source_colors.lock().expect("render cache lock is not poisoned").insert(path, colors);
    }
    pub fn new() -> Self {
        Self::default()
    }

    /// The image at `path` decoded for `mode`, its colours converted with `colors`.
    pub fn get(&self, path: &str, mode: ImageMode, colors: &Colors) -> Option<Arc<CachedImage>> {
        let source = self.source_colors.lock().expect("render cache lock is not poisoned").get(path).cloned();
        let colors = source.as_ref().unwrap_or(colors);
        let key = (path.to_string(), mode, colors.key());
        let preview = self.preview.get();
        let decode = || std::fs::read(path).ok()
            .and_then(|bytes| CachedImage::decode(&bytes, mode, colors, preview.map(|p| p.allowance)))
            .map(Arc::new);
        if let Some(preview) = preview {
            return preview.get_or_decode(key, decode);
        }
        if let Some(hit) = self.images.lock().expect("render cache lock is not poisoned").get(&key) {
            return hit.clone();
        }
        let decoded = decode();
        self.images.lock().expect("render cache lock is not poisoned").insert(key, decoded.clone());
        decoded
    }

    /// Whether the image file has an alpha channel, from its header only.
    pub fn has_alpha(&self, path: &str) -> bool {
        if let Some(&hit) = self.alpha.lock().expect("render cache lock is not poisoned").get(path) {
            return hit;
        }
        let a = header_has_alpha(path).unwrap_or(false);
        self.alpha.lock().expect("render cache lock is not poisoned").insert(path.to_string(), a);
        a
    }
}
