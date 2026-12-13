//! A release report travels with the package. Paths identify the input within
//! its project and timing measurements remain in the live operation result.
use serde_json::Value;
use std::path::Path;

fn path_field(value: &mut Value, root: &Path) {
    match value {
        Value::String(s) => {
            let link = s.starts_with("file:").then(|| folio_links::parse_uri(s)).flatten();
            let path = Path::new(link.as_ref().map_or(s.as_str(), |p| p.path.as_str()));
            let relative = if let Ok(p) = path.strip_prefix(root) {
                p
            } else if path.is_absolute() {
                Path::new(path.file_name().unwrap_or_default())
            } else {
                path
            };
            let portable = relative.to_string_lossy().replace('\\', "/");
            *s = if portable.is_empty() { ".".into() } else { portable };
        }
        Value::Array(rows) => rows.iter_mut().for_each(|v| path_field(v, root)),
        _ => {}
    }
}

fn paths(section: &mut Value, root: &Path) {
    match section {
        Value::Array(rows) => rows.iter_mut().for_each(|v| paths(v, root)),
        Value::Object(fields) => {
            for (name, value) in fields {
                match name.as_str() {
                    "source" | "file" | "recorded" | "candidates" | "searchFolders" | "sameAs" => path_field(value, root),
                    _ => paths(value, root),
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn release(report: &mut Value, root: &Path) {
    if let Some(fields) = report.as_object_mut() { fields.remove("timings"); }
    if let Some(pdf) = report["pdf"].as_object_mut() { pdf.remove("ms"); }
    report["package"]["folder"] = ".".into();
    for name in ["document", "links", "fonts"] {
        paths(&mut report[name], root);
    }
}
