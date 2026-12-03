use folio_model::{FontInfo, layout::FontId};
use folio_text::{FontSource, FontStore};

#[path = "../../../../test_support.rs"]
mod test_support;

pub fn system_fonts() -> FontStore {
    let mut dirs = FontStore::system_dirs();
    dirs.retain(|(_, source)| *source == FontSource::System);
    FontStore::from_dirs(&dirs)
}

/// An installed face can still check the general rule when its measurement does not apply.
pub fn regular(store: &FontStore, table: &[FontInfo], family: &str, measured: &str) -> Option<(FontId, bool)> {
    let face = store.resolve(family, "Regular", table);
    if !face.exact {
        test_support::skip(&format!("{family}/Regular not installed (measured {measured})"));
        return None;
    }
    let installed = &store.face_info(face.font).expect("resolved face metadata").version;
    let same = installed == measured;
    if !same {
        test_support::skip(&format!("{family}/Regular exact measurement: installed {installed:?}, measured {measured:?}"));
    }
    Some((face.font, same))
}
