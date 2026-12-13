//! Inspect the exact bytes a participant authorized, including deferred uploads.
use folio_links::probe::{self, PdfPage};
use serde_json::{Value, json};
use std::path::Path;

fn page_bleed(page: &PdfPage) -> [f64; 4] {
    let crop = page.crop.unwrap_or(page.media);
    let trim = page.trim.unwrap_or(crop);
    let bleed = page.bleed.unwrap_or(crop);
    // Left, bottom, right and top in the PDF page's unrotated coordinate system.
    [
        trim[0] - bleed[0].max(page.media[0]),
        trim[1] - bleed[1].max(page.media[1]),
        bleed[2].min(page.media[2]) - trim[2],
        bleed[3].min(page.media[3]) - trim[3],
    ]
    .map(|points| points.max(0.) * 25.4 / 72.)
}

pub(super) fn inspect(path: &Path, required: Option<f64>) -> Value {
    let Ok(info) = probe::probe(path) else {
        return json!({"warnings":[{"code":"unreadableAsset"}]});
    };
    let mut warnings = Vec::new();
    let mut pages = Vec::new();
    for (index, page) in info.page_boxes.iter().enumerate() {
        let bleed = page_bleed(page);
        if let Some(minimum) = required
            && bleed.iter().any(|mm| *mm + 0.0001 < minimum)
        {
            warnings.push(json!({"code":"insufficientBleed","page":index+1,"requiredBleedMm":minimum,"bleedMm":bleed}));
        }
        pages.push(json!({"page":index+1,"bleedMm":bleed,"boxes":page}));
    }
    json!({"format":info.format,"width":info.width,"height":info.height,"ppi":info.ppi,
        "colorSpace":info.color_space,"vectorColors":info.vector_colors,"fonts":info.fonts,
        "pages":pages,"requiredBleedMm":required,"warnings":warnings})
}
