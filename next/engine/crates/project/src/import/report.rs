//! Serializable summaries of the plan and completed project import.

use super::Plan;
use super::files::Placed;
use crate::format::RefKind;
use crate::paths::RelPath;
use folio_model::Document;
use serde::Serialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Count {
    pub count: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkCounts {
    /// Placed links (graphics, movies, sounds).
    pub placements: usize,
    pub reconnected: usize,
    /// Distinct linked files found.
    pub files: usize,
    /// Found inside the project: kept where they are.
    pub inside: Count,
    /// Found outside the project: copied in.
    pub outside: Count,
    /// Not found: the original URI is kept as a hint, the preview is kept.
    pub missing: usize,
    /// Several equally good candidates: treated as missing (nothing is guessed).
    pub ambiguous: usize,
    /// Embedded in the document.
    pub embedded: usize,
    /// Found, but not the file InDesign placed: its size differs from the recorded one
    /// (copied and marked modified, as InDesign would show it).
    pub modified: usize,
    pub modified_names: Vec<String>,
    pub missing_names: Vec<String>,
    pub ambiguous_rows: Vec<Value>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontRow {
    pub family: String,
    pub style: String,
    /// `copy`, `record` (name + version + hash only), `missing` or `substituted`.
    pub action: &'static str,
    pub code: Option<&'static str>,
    pub reason: Option<String>,
    pub file: Option<String>,
    pub version: Option<String>,
}

/// Name reserved during planning. Content deduplication can give the manifest a different path.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

/// Progress of a running import.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
    pub files: usize,
    pub files_total: usize,
}

/// What an import made.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub document: RelPath,
    pub path: PathBuf,
    pub id: String,
    pub folio_bytes: u64,
    pub references: usize,
    /// Files written into the project (after content de-duplication) and their bytes.
    pub files_written: usize,
    pub bytes_written: u64,
    /// Items whose content was already in the project (or earlier in this import).
    pub deduplicated: usize,
    pub links: Value,
    pub timings: Value,
    pub report: Value,
}

/// Several faces can share one planned font file. After deduplication all their
/// report rows must point to the file actually used for the manifest reference.
fn completed_fonts<'a>(plan: &'a Plan, placed: &[Placed]) -> Cow<'a, [FontRow]> {
    let mut reused = HashMap::new();
    for (item, file) in plan.items.iter().zip(placed) {
        if item.kind == RefKind::Font
            && let (Some(planned), Some(actual)) = (&item.dest, &file.path)
            && planned != actual
        {
            reused.insert(planned.as_str(), actual);
        }
    }
    if reused.is_empty() {
        return Cow::Borrowed(&plan.fonts);
    }
    let mut rows = plan.fonts.clone();
    for row in &mut rows {
        if row.action == "copy"
            && let Some(path) = row.file.as_deref().and_then(|file| reused.get(file))
        {
            row.file = Some(path.to_string());
        }
    }
    Cow::Owned(rows)
}

pub(super) fn import_report(plan: &Plan, placed: &[Placed], doc: &Document, now: &str, dedup: usize, report_extra: Value) -> Value {
    let unsupported: Vec<&String> = doc.warnings.iter().collect();
    json!({
        "format": "folio-import-report", "version": 1,
        "source": plan.source, "document": plan.document, "time": now,
        "links": plan.links, "previews": plan.previews, "embedded": plan.embedded,
        "fonts": completed_fonts(plan, placed), "fontCounts": plan.font_counts, "otherFiles": plan.other_files,
        "renamed": plan.renamed, "longPaths": plan.long_paths, "warnings": plan.warnings,
        "warningMessages": plan.warning_messages,
        "deduplicated": dedup,
        // principle 2: what Folio does not support or approximates (from the IDML reading)
        "unsupported": unsupported,
        "limits": crate::limits::report(&plan.differences),
        "extra": report_extra,
    })
}
