use super::{DecodedImage, ImageKey};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub(super) struct PreviewImages {
    pub(super) allowance: u64,
    images: Mutex<HashMap<ImageKey, Arc<OnceLock<DecodedImage>>>>,
}

impl PreviewImages {
    pub(super) fn new(allowance: u64) -> Self {
        Self {
            allowance,
            images: Mutex::default(),
        }
    }

    pub(super) fn get_or_decode(
        &self,
        key: ImageKey,
        decode: impl FnOnce() -> DecodedImage,
    ) -> DecodedImage {
        let slot = {
            let mut images = self
                .images
                .lock()
                .expect("render cache lock is not poisoned");
            let slot = images.entry(key).or_default();
            if let Some(hit) = slot.get() {
                return hit.clone();
            }
            Arc::clone(slot)
        };
        // A thumbnail and a zoom can share a decode while other images load independently.
        slot.get_or_init(decode).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_decode::ImageMode;
    use folio_color::BlendSpace;
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn concurrent_failures_are_cached_per_conversion() {
        let cache = PreviewImages::new(1024);
        let start = Barrier::new(4);
        let loads = AtomicUsize::new(0);
        let mode = ImageMode {
            blend: BlendSpace::Rgb,
            proxy: false,
        };
        let load = |color| {
            cache.get_or_decode(("missing.png".into(), mode, color), || {
                loads.fetch_add(1, Ordering::Relaxed);
                None
            })
        };
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    assert!(load(1).is_none());
                });
            }
        });
        assert!(load(1).is_none());
        assert_eq!(loads.load(Ordering::Relaxed), 1);
        assert!(load(2).is_none());
        assert_eq!(loads.load(Ordering::Relaxed), 2);
    }
}
