//! Reader sidecars and the preview and embedded references for each graphic.

use super::files::PlannedFiles;
use crate::format::RefKind;
use crate::import::{GraphicPlan, Item, Prepared, Src, messages::Warnings, names::recorded_name};
use crate::paths::RelPath;
use folio_model::LinkInfo;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(super) struct ReaderFiles {
    previews: HashMap<String, (PathBuf, Option<PathBuf>)>,
    embedded: HashMap<String, PathBuf>,
    previews_dir: RelPath,
    embedded_dir: RelPath,
}

impl ReaderFiles {
    pub(super) fn new(p: &Prepared<'_>, assets: &RelPath, warnings: &mut Warnings) -> Self {
        let (previews, embedded) = match (p.reader_dir, p.reader_result) {
            (Some(dir), Some(result)) => (reader_previews(dir, result), reader_embedded(dir, result, warnings)),
            _ => (HashMap::new(), HashMap::new()),
        };
        Self {
            previews, embedded,
            previews_dir: assets.join("previews").expect("previews is a valid fixed child name"),
            embedded_dir: assets.join("embedded").expect("embedded is a valid fixed child name"),
        }
    }

    pub(super) fn attach(&self, gp: &mut GraphicPlan, link: Option<&LinkInfo>, files: &mut PlannedFiles<'_>) {
        if let Some((file, _raw)) = self.previews.get(&gp.self_id) {
            let (idx, _) = files.source(format!("preview:{}", file.display()), |_| {
                let bytes = std::fs::metadata(file).map_or(0, |m| m.len());
                Item {
                    kind: RefKind::Preview, src: Src::Move(file.clone()), dest: Some(self.previews_dir.clone()),
                    hash_named: true, bytes, original_name: None, status: None, hint: None, font: None, hash_only: None,
                }
            });
            gp.preview = Some(idx);
        }
        if let Some(file) = self.embedded.get(&gp.self_id) {
            let (idx, _) = files.source(format!("embedded:{}", file.display()), |files| {
                let bytes = std::fs::metadata(file).map_or(0, |m| m.len());
                let hint = link.filter(|l| l.embedded()).map(|l| l.uri.clone());
                let named = hint.as_ref().and_then(|uri| folio_links::parse_uri(uri)).and_then(|uri| uri.file_name().map(str::to_owned));
                // Embedded links keep a portable name. Pasted graphics are named by content.
                let (dest, hash_named, original_name) = match named {
                    Some(name) => {
                        let fixed = files.unique_name(&self.embedded_dir, &name);
                        (self.embedded_dir.join(&fixed).unwrap(), false, (fixed != name).then(|| recorded_name(&name)))
                    }
                    None => (self.embedded_dir.clone(), true, None),
                };
                Item {
                    kind: RefKind::Embedded, src: Src::Move(file.clone()), dest: Some(dest), hash_named, bytes,
                    original_name, status: Some("embedded"), hint, font: None, hash_only: None,
                }
            });
            gp.embedded = Some(idx);
        }
    }
}

/// Previews of the reader's `result.json`: graphic Self → display file, raw file.
fn reader_previews(dir: &Path, result: &Value) -> HashMap<String, (PathBuf, Option<PathBuf>)> {
    let mut out = HashMap::new();
    for p in result.get("previews").and_then(Value::as_array).into_iter().flatten() {
        let plain = |k: &str| p.get(k).and_then(Value::as_str).filter(|f| !f.contains(['/', '\\']) && !f.contains("..")).map(|f| dir.join(f));
        let Some(file) = plain("file").or_else(|| plain("rawFile")).filter(|f| f.is_file()) else { continue };
        let raw = plain("rawFile").filter(|f| f.is_file());
        for g in p.get("graphics").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            out.insert(g.to_string(), (file.clone(), raw.clone()));
        }
    }
    out
}

/// Extracted embedded files (`embedded.json`, folio-embedded 1): graphic Self → file.
fn reader_embedded(dir: &Path, result: &Value, warnings: &mut Warnings) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let Some(entry) = result.get("embedded").filter(|v| !v.is_null()) else { return out };
    let Some(name) = entry.get("file").and_then(Value::as_str).filter(|f| !f.contains(['/', '\\']) && !f.contains("..")) else { return out };
    let sidecar: Value = match std::fs::read_to_string(dir.join(name)).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(v) => v,
        None => {
            warnings.push("import.embedded.unreadable", "embedded.json를 읽을 수 없어 내장 파일을 가져오지 못했습니다".into(), json!({}));
            return out;
        }
    };
    if sidecar.get("format").and_then(Value::as_str) != Some("folio-embedded") || sidecar.get("version").and_then(Value::as_u64) != Some(1) {
        warnings.push("import.embedded.unsupported", "embedded.json 형식을 모릅니다; 내장 파일을 가져오지 않았습니다".into(), json!({}));
        return out;
    }
    for it in sidecar.get("items").and_then(Value::as_array).into_iter().flatten() {
        let f = it.get("file").or_else(|| it.get("previewFile")).and_then(Value::as_str).filter(|f| !f.contains(['/', '\\']) && !f.contains(".."));
        let Some(path) = f.map(|f| dir.join(f)).filter(|p| p.is_file()) else { continue };
        for g in it.get("graphics").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            out.insert(g.to_string(), path.clone());
        }
    }
    out
}
