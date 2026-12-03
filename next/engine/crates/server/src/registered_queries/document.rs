//! Additional document response fields from the model and the active editor.
use serde_json::{Value, json};

use super::lock_edit;

pub(crate) fn document_fields(s: &crate::Session, info: &mut Value) {
    info["strokeStyles"] = json!(s.doc.stroke_styles);
    info["preflightProfiles"] = json!(s.doc.preflight_profiles);
    info["preflightSettings"] = json!(s.doc.preflight_settings);
    info["mixedInkGroups"] = json!(s.doc.print.mixed_ink_groups);
    info["tocStyles"] = json!(s.doc.toc_styles);
    info["hyperlinks"] = json!(s.doc.hyperlinks);
    info["tocStories"] = json!(s.doc.toc_stories);
    if let Some(edit) = &s.edit {
        for (kind, field) in [
            ("paragraph", "paragraphStyles"),
            ("character", "characterStyles"),
            ("table", "tableStyles"),
            ("cell", "cellStyles"),
        ] {
            if let Ok(used) = lock_edit(edit).editor.used_text_styles(kind)
                && let Some(rows) = info[field].as_array_mut()
            {
                for row in rows {
                    row["used"] = json!(row["id"].as_str().is_some_and(|id| used.contains(id)));
                }
            }
        }
        // Styles with keyboard shortcuts, in the order a key press selects them.
        if let Ok(rows) = lock_edit(edit).editor.style_shortcuts() {
            info["styleShortcuts"] = json!(rows);
        }
        if let Ok(options) = lock_edit(edit).editor.footnote_options() {
            info["footnoteOptions"] = json!(options);
        }
        if let Ok(options) = lock_edit(edit).editor.endnote_options() {
            info["endnoteOptions"] = json!(options);
        }
        if let Ok(prefs) = lock_edit(edit).editor.document_preferences() {
            info["documentPreferences"] = json!(prefs);
        }
        if let Ok(metadata) = lock_edit(edit).editor.file_info() {
            info["fileInfo"] = json!(metadata);
        }
        if let Ok(colors) = lock_edit(edit).editor.color_preferences() {
            info["colorPreferences"] = json!(colors);
        }
        if let Ok(languages) = lock_edit(edit).editor.language_quotes() {
            info["languageQuotes"] = json!(languages);
        }
        info["languageChoices"] = json!(folio_edit::text::languages::choices());
        info["colorGroups"] = json!(folio_edit::color_groups(lock_edit(edit).editor.parts()));
        // Index panel ▸ Sort Options: the language groups in priority order (setIndexSortOptions changes them)
        info["indexSortOptions"] = json!(folio_edit::index_sort_options(
            lock_edit(edit).editor.parts()
        ));
        // the content links of the Content Placer (Create Link) with their status; the commands updateContentLink / unlinkContentLink take `link`
        info["contentLinks"] = json!(crate::xlink::content_links(s, &lock_edit(edit)));
        // Data Merge: the data source the document remembers (its project reference; the panel reads the file by the data merge query)
        info["dataMergeSource"] = json!(
            lock_edit(edit)
                .editor
                .data_source()
                .map(|(file, kind)| json!({"file": file, "fileType": kind}))
        );
        // Data Merge computed fields (the panel reads them again when they change: set, undo, redo)
        info["dataMergeComputed"] = json!(lock_edit(edit).editor.data_merge_computed());
        // a merged document (build-c2): its template and data source, the last update and how many log entries (Update Content in Data Fields)
        info["dataMergeMerged"] = json!(lock_edit(edit).editor.merged_document().map(|m| json!({
            "template": m["template"]["path"], "source": m["source"]["path"], "sha256": m["source"]["sha256"], "updatedAt": m["updatedAt"],
            "log": m["log"].as_array().map_or(0, Vec::len)})));
        let (primary, empty) = lock_edit(edit).editor.parent_text_frames();
        info["parentTextFrames"] = json!({"primary": primary, "empty": empty});
        if let Ok(setup) = lock_edit(edit).editor.caption_setup() {
            info["captionSetup"] = setup;
        }
        // the fill and stroke the next object drawn gets (the toolbox chips show them when nothing is selected; setDefaultFillStroke sets them)
        if let (Some(d), Some(index)) = (
            lock_edit(edit).editor.default_fill_stroke(),
            s.inspect.get(),
        ) {
            info["defaultFillStroke"] = json!({
                "fill": crate::inspect::paint_value(&s.doc, &s.colors, index, &d.fill, d.fill_tint),
                "stroke": crate::inspect::paint_value(&s.doc, &s.colors, index, &d.stroke, d.stroke_tint),
            });
        }
    }
}
