//! Execute application and document requests submitted by a dialog.

use crate::{
    ai_runtime, attach, attach_paths, dialog_state, edit, package, print_command, project, registered_queries,
    requests::Context, send, wire,
};
use serde_json::{Value, json};
use std::sync::{Arc, mpsc::Sender};

pub(super) fn app_request(
    context: &Context<'_>,
    requests: &Sender<attach::Incoming>,
    ai: &mut ai_runtime::Runtime,
    id: Value,
    mcp: bool,
    request: Value,
) {
    if request["cmd"] != "documentNew" {
        let reply = if !mcp && matches!(request["cmd"].as_str(), Some("aiSaveConnection" | "aiSetSettings")) {
            ai.handle(&request, context, requests)
        } else {
            registered_queries::dispatch(
                &request,
                context.session.lock().expect("shared state must remain unpoisoned after each operation").as_deref(),
                context.profiles,
            )
        }
        .unwrap_or_else(|| json!({"ok": false, "error": format!("unknown cmd {}", request["cmd"])}));
        let (mut header, event) = dialog_state::app_finished(&request, &reply);
        if let Some(event) = event {
            send(context.out, event, &[]);
        }
        header["id"] = id;
        send(context.out, header, &[]);
        return;
    }
    let out2 = context.out.clone();
    let pool = context.font_pool.clone();
    std::thread::spawn(move || {
        let reply =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project::new_document(&request, &out2, &pool)))
                .unwrap_or_else(
                    |_| json!({"ok": false, "code": "io", "error": "engine panicked while creating the document"}),
                );
        let (mut header, event) = dialog_state::app_finished(&request, &reply);
        if let Some(event) = event {
            send(&out2, event, &[]);
        }
        header["id"] = id;
        send(&out2, header, &[]);
    });
}

pub(super) fn document_request(context: &Context<'_>, id: Value, job: Value, mut response: Value) {
    let Some(mut s) = context.session.lock().expect("shared state must remain unpoisoned after each operation").clone()
    else {
        send(context.out, wire::error_reply(&id, "no document open"), &[]);
        return;
    };
    if let Some(n) = edit::settle(&s) {
        s = Arc::new(n);
        *context.session.lock().expect("shared state must remain unpoisoned after each operation") = Some(s.clone());
    }
    // (File ▸ Package's running stage is shown before the thread starts)
    if let Some(event) = response.as_object_mut().and_then(|o| o.remove("_dialogEvent")) {
        send(context.out, event, &[]);
    }
    let out2 = context.out.clone();
    std::thread::spawn(move || {
        let request = job["requests"][0].clone();
        let header = if request["cmd"] == "package" {
            // (each progress event of the package also goes into the dialog's values, which the screen is told of)
            let progress = |p: &Value| {
                if let Some(event) = dialog_state::document_progress(&s, p) {
                    send(&out2, event, &[]);
                }
            };
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                package::package_with(&request, &s, Some(&out2), &progress)
            }))
            .unwrap_or_else(|_| json!({"ok": false, "code": "io", "error": "engine panicked while packaging"}))
        } else {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| print_command(&request, &s, &id, &out2))) {
                Ok(Ok(mut v)) => {
                    v["ok"] = json!(true);
                    v
                }
                Ok(Err(e)) => json!({"ok": false, "error": e}),
                Err(_) => json!({"ok": false, "error": "engine panicked"}),
            }
        };
        if request["cmd"] == "export" && header["ok"] == true {
            attach_paths::person_exported(header["result"]["path"].as_str().unwrap_or(""));
        }
        let (mut answer, event) = dialog_state::document_finished(&s, &job, &header);
        if let Some(event) = event {
            send(&out2, event, &[]);
        }
        answer["id"] = id;
        send(&out2, answer, &[]);
    });
}
