//! Traversal and cross-part checks on the assembled document.

use crate::warn::Warnings;
use folio_model::{Document, PageItem, Paint};
use std::collections::{BTreeSet, HashSet};

/// Every item of the document: master and spread items (nested), then items anchored in text.
pub fn for_each_item<'a>(doc: &'a Document, f: &mut dyn FnMut(&'a PageItem)) {
    for s in doc.master_spreads.iter().chain(&doc.spreads) {
        for i in &s.items {
            i.walk(f);
        }
    }
    for st in doc.stories.values() {
        for r in st.all_runs() {
            for i in &r.inline {
                i.walk(f);
            }
        }
    }
}

pub(crate) fn fonts_used(doc: &Document) -> Vec<(String, String)> {
    let mut set = BTreeSet::new();
    for st in doc.stories.values() {
        for r in st.all_runs() {
            if r.text.chars().any(|c| c != '\u{FFFC}' && c != '\u{16}') {
                set.insert((r.attrs.font_family.clone(), r.attrs.font_style.clone()));
                // a nested line style may set the text in another font
                for a in &r.line_attrs {
                    set.insert((a.font_family.clone(), a.font_style.clone()));
                }
            }
        }
        // Bullets and numbers are set in their own font.
        for p in &st.paragraphs {
            if let Some(l) = &p.attrs.list {
                set.insert((l.marker.font_family.clone(), l.marker.font_style.clone()));
            }
        }
    }
    set.into_iter().collect()
}

/// Missing stories, frames, masters and swatches (aggregated into warnings).
pub(super) fn check_references(doc: &Document, w: &mut Warnings) {
    let mut frames = HashSet::new();
    for_each_item(doc, &mut |i| {
        if i.text_frame().is_some() {
            frames.insert(i.id.as_str());
        }
    });
    let paint_ok = |p: &Paint, w: &mut Warnings| match p {
        Paint::Swatch { id, .. } if !doc.swatches.contains_key(id) => w.add(format!("paint references missing swatch {id}")),
        Paint::Gradient { id, .. } if !doc.gradients.contains_key(id) => {
            w.add(format!("paint references missing gradient {id}"))
        }
        _ => {}
    };
    let mut items: Vec<&PageItem> = Vec::new();
    for_each_item(doc, &mut |i| items.push(i));
    for i in items {
        paint_ok(&i.fill, w);
        paint_ok(&i.stroke.paint, w);
        if let Some(tf) = i.text_frame() {
            if !doc.stories.contains_key(&tf.story) {
                w.add(format!("text frame {} references missing story {}", i.id, tf.story));
            }
            for link in [&tf.previous, &tf.next].into_iter().flatten() {
                if !frames.contains(link.as_str()) {
                    w.add(format!("text frame {} threads to missing frame {link}", i.id));
                }
            }
        }
    }
    let masters: HashSet<&str> = doc.master_spreads.iter().map(|s| s.id.as_str()).collect();
    for p in doc.spreads.iter().chain(&doc.master_spreads).flat_map(|s| &s.pages) {
        if let Some(m) = &p.master
            && !masters.contains(m.as_str())
        {
            w.add(format!("page {} uses missing master {m}", p.name));
        }
    }
    let layers: HashSet<&str> = doc.layers.iter().map(|l| l.id.as_str()).collect();
    let mut bad_layer = 0;
    for_each_item(doc, &mut |i| {
        if i.layer.as_deref().is_some_and(|l| !layers.contains(l)) {
            bad_layer += 1;
        }
    });
    w.add_n("item on a missing layer", bad_layer);
    for r in doc.stories.values().flat_map(|s| s.all_runs()) {
        paint_ok(&r.attrs.fill, w);
        paint_ok(&r.attrs.stroke, w);
    }
}
