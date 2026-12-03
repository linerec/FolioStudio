//! Background workers for page and separation previews.

use crate::{Out, Profiles, preview_profile, proof_setup, requests::RenderJob, send, wire};
use folio_render::{Scene, render_page_display};
use serde_json::json;
use std::sync::{Arc, Mutex, mpsc};

pub(super) fn start(out: &Out, profiles: &Arc<Profiles>) -> mpsc::Sender<RenderJob> {
    let (tx, rx) = mpsc::channel::<RenderJob>();
    let rx = Arc::new(Mutex::new(rx));
    let workers = preview_profile::workers();
    for _ in 0..workers {
        let rx = rx.clone();
        let out = out.clone();
        let profiles = profiles.clone();
        std::thread::spawn(move || {
            loop {
                let job = rx.lock().expect("shared state must remain unpoisoned after each operation").recv();
                let Ok((id, s, page, scale, region, view, display)) = job else { break };
                if let Some(view) = view {
                    // an ink view (separations, overprint, ink limit); View ▸ Proof Colors changes the colours of the first two (see render_view)
                    let proof = proof_setup::colors_for_ink_views(&s, &profiles.get());
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        s.render_view(page, scale, region, &view, proof.as_deref())
                    })) {
                        Ok(Ok((mut header, rgba))) => {
                            header["id"] = id;
                            send(&out, header, &rgba);
                        }
                        Ok(Err(e)) => send(&out, wire::error_reply(&id, e), &[]),
                        Err(_) => send(&out, wire::error_reply(&id, "engine panicked while drawing inks"), &[]),
                    }
                    continue;
                }
                // View ▸ Proof Colors: pages are drawn through the proof setup while it is on (proof_setup.rs)
                let (proof, proof_error) = proof_setup::colors_for(&s, &profiles.get());
                let scene = Scene {
                    doc: &s.doc,
                    colors: proof.as_deref().unwrap_or(&s.colors),
                    layout: &s.layout,
                    glyphs: &*s.fonts,
                    glyph_cache: &s.glyph_cache,
                    images: &s.images,
                };
                match render_page_display(&scene, page, scale, region, display) {
                    Some(r) => send(
                        &out,
                        json!({"id": id, "ok": true, "type": "page", "page": page, "width": r.width, "height": r.height, "region": region.map(|r| [r.left, r.top, r.right, r.bottom]),
                           "proofed": proof.is_some(), "proofError": proof_error,
                           "stats": {"ms": r.stats.elapsed_ms, "items": r.stats.items, "glyphs": r.stats.glyphs,
                                     "images": r.stats.images, "missingImages": r.stats.missing_images}}),
                        &r.rgba,
                    ),
                    None => send(&out, wire::error_reply(&id, format!("no page {page}")), &[]),
                }
            }
        });
    }
    tx
}
