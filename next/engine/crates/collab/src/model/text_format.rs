//! The direct formatting the engine's text format command writes (`folio_edit`), read once.
//! Both the vocabulary (a participant may write these names) and the text permission (a
//! participant may change their values) use this one list.
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub(crate) fn names() -> &'static BTreeSet<String> {
    static NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();
    NAMES.get_or_init(folio_edit::text::direct_format_names)
}
