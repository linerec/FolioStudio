//! Deliver registered query replies and pass any resulting edit to the command registry.

use super::dialog_jobs;
use crate::{
    ai_runtime, attach, attached, dialog_state, dock_action, project, registered_queries,
    requests::{Context, Request},
    send,
};
use serde_json::{Value, json};
use std::sync::mpsc::Sender;

pub(super) fn dispatch(
    context: &Context<'_>,
    requests: &Sender<attach::Incoming>,
    ai: &mut ai_runtime::Runtime,
    mut input: Request,
) -> Option<Request> {
    let req = &input.req;
    let out = context.out;
    // New Document lists the fonts held by the engine.
    if req["cmd"] == "openDialog" && req["dialog"] == "newDocument" {
        dialog_state::set_fonts(project::new_document_fonts(context.font_pool));
    }
    let response = registered_queries::dispatch(
        req,
        context.session.lock().expect("shared state must remain unpoisoned after each operation").as_deref(),
        context.profiles,
    );
    let Some(mut response) = response else { return Some(input) };
    if let Some(request) = response.as_object_mut().and_then(|o| o.remove("_appRequest")) {
        dialog_jobs::app_request(context, requests, ai, input.id, input.mcp, request);
        return None;
    }
    if let Some(job) = response.as_object_mut().and_then(|o| o.remove("_documentRequest")) {
        dialog_jobs::document_request(context, input.id, job, response);
        return None;
    }
    // an attached client's Place of a library item: the edit the screen sends with the item (its parts and the library's
    // folder never travel over MCP) runs here in the app session, as the screen's would (mcp-c6)
    if input.mcp
        && req["cmd"] == "library"
        && req["action"] == "place"
        && response["ok"] == true
        && response["command"].is_object()
    {
        let command = response["command"].take();
        response["_editRequest"] =
            json!({"cmd": "edit", "label": "placeLibraryAsset", "commands": [command], "selectionChanged": true});
    }
    // a dock action (dock_action.rs): the screen applies it and answers later; this request waits for that, not this loop
    if let Some(mut event) = response.as_object_mut().and_then(|o| o.remove("_screenRequest")) {
        event["request"] = input.id.clone();
        let id = input.id;
        dock_action::wait(&id);
        send(out, event, &[]);
        let out2 = out.clone();
        std::thread::spawn(move || {
            std::thread::sleep(dock_action::SCREEN_WAIT);
            if dock_action::give_up(&id) {
                send(&out2, dock_action::no_screen(&id), &[]);
            }
        });
        return None;
    }
    // the screen's answer to a dock action: the reply to the request that waits for it (the screen's own reply follows)
    if let Some(reply) = response.as_object_mut().and_then(|o| o.remove("_screenReply")) {
        send(out, reply, &[]);
    }
    if let Some(edit) = response.as_object_mut().and_then(|o| o.remove("_editRequest")) {
        input.dialog_values = response.as_object_mut().and_then(|o| o.remove("_dialogValues"));
        input.dialog_then = response.as_object_mut().and_then(|o| o.remove("_dialogThen"));
        input.req = edit;
        Some(input)
    } else {
        for key in ["_viewEvent", "_settingsEvent", "_dialogEvent"] {
            if let Some(event) = response.as_object_mut().and_then(|o| o.remove(key)) {
                send(out, event, &[]);
            }
        }
        response["id"] = input.id;
        // a book or library an attached client made appears in the screen's project tree
        let made = input.mcp
            && matches!(req["cmd"].as_str(), Some("book" | "library"))
            && response["ok"] == true
            && attached::file_actions(req["cmd"].as_str().unwrap_or(""))
                .1
                .contains(&req["action"].as_str().unwrap_or(""));
        if made {
            // (a book exported to PDF: the PDF; else the book or library file it changed)
            let written = if req["action"] == "exportPdf" { req["output"].as_str() } else { response["path"].as_str() };
            let file = std::path::Path::new(req["root"].as_str().unwrap_or("")).join(written.unwrap_or(""));
            send(
                out,
                json!({"event": "external-file", "path": Value::Null, "detail": {"kind": req["cmd"], "file": file, "source": "mcp"}}),
                &[],
            );
        }
        send(out, response, &[]);
        // Preferences ▸ General ▸ Allow LLM connection (MCP) opens or closes the endpoint at once
        if req["cmd"] == "userSettings" {
            attach::sync(requests);
        }
        None
    }
}
