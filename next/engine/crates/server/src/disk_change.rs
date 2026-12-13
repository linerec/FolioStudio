//! Content comparison shared by focus checks and the final step of a document save.
use folio_project::{hash, lock, paths, util};
use serde_json::{Value, json};
use std::{io, path::Path};
mod archive;
pub(crate) mod shared;

pub(super) fn resolve_request(context: &crate::requests::Context<'_>, request: crate::requests::Request) {
    let mut result = (|| -> Result<Value, String> {
        let mut session = context.session.lock().unwrap().clone().ok_or("열린 문서가 없습니다")?;
        if !crate::requests::settle_document(context, &request.id, &mut session) {
            return Ok(Value::Null);
        }
        let f = session.folio.as_deref().ok_or("열린 문서가 없습니다")?;
        let mut reply = shared::resolve(&session, f, &request.req).map_err(|e| e.to_string())?;
        if reply["reload"] == true {
            let path = f.opened.file.to_string_lossy();
            let document = reload_checked(context, &path, reply["diskHash"].as_str())?;
            shared::finish(f, &request.req["version"]).map_err(|e| e.to_string())?;
            crate::send(context.out, json!({"event":"collab.document.reloaded","path":path,"detail":{"document":document}}), &[]);
            reply["document"] = document;
        }
        Ok(json!({"ok":true,"result":reply}))
    })().unwrap_or_else(|e| crate::wire::error_reply(&request.id,e));
    if !result.is_null() {
        result["id"] = request.id;
        crate::send(context.out, result, &[]);
    }
}

pub(crate) fn inspect(path: &Path, expected: Option<&str>) -> io::Result<Option<Value>> {
    let Some(change) = hash::disk_change(path, expected)? else { return Ok(None) };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = paths::fix_name(&format!("{stem}-{}-{}", lock::machine_name(), &util::now_rfc3339()[..10]));
    let mut result = json!(change);
    result["code"] = json!("documentChangedOnDisk");
    result["error"] = json!("다른 곳에서 이 문서가 바뀌었습니다");
    result["ok"] = json!(false);
    result["suggestedPath"] = json!(path.with_file_name(format!("{name}.folio")));
    Ok(Some(result))
}

/// Keep the open edits and recovery generation until the replacement has been parsed.
pub(crate) fn reload(ctx: &crate::requests::Context<'_>, path: &str) -> Result<Value, String> {
    reload_checked(ctx, path, None)
}

fn reload_checked(ctx: &crate::requests::Context<'_>, path: &str, expected: Option<&str>) -> Result<Value, String> {
    use std::sync::Arc;
    let current = ctx.session.lock().unwrap().clone().ok_or("열린 문서가 없습니다")?;
    let old = current.folio.as_deref().filter(|f| f.opened.file == Path::new(path))
        .ok_or("열린 문서가 바뀌었습니다")?;
    let fresh = crate::project::open_folio(&old.opened.file, Some(old))?;
    if let Some(expected) = expected && fresh.recovery.lock().unwrap().hash.as_deref() != Some(expected) {
        return Err("문서가 다시 변경되었습니다.".into());
    }
    let root = fresh.opened.project.root.clone();
    let session = crate::load_with_folio(path, true, ctx.font_pool, ctx.profiles, &|_, _| {}, Some((fresh, false)))?;
    if crate::recovery::owns(old) {
        let prepared = crate::project::prepare_package(&current, old, &old.opened.file, None, None).map_err(|e| e.to_string())?;
        let checkpoint = crate::version_history::record(&current, old, &prepared, folio_history::VersionKind::Import, "", "");
        if checkpoint["ok"] != true { return Err(checkpoint["error"].to_string()); }
        crate::recovery::discard_current(&current, old)?;
    }
    let mut slot = ctx.session.lock().unwrap();
    if !slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &current)) {
        return Err("열린 문서가 바뀌었습니다".into());
    }
    let summary = session.summary.clone();
    *slot = Some(Arc::new(session));
    crate::asset_verification::start(Some(&root), ctx.out, true);
    Ok(summary)
}

#[cfg(test)]
mod tests;

// An explicit null confirms that the destination was missing when the user chose overwrite.
pub(crate) fn expected<'a>(req: &'a Value, original: Option<&'a str>) -> Result<Option<&'a str>, Value> {
    match req.get("expectedHash") {
        None => Ok(original),
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Some(s)),
        _ => Err(json!({"ok":false, "code":"invalid", "error":"expectedHash must be a SHA-256 digest or null"})),
    }
}
