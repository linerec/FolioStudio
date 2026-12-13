//! Receive stdin, attached clients and AI events on the same session queue.

mod collaboration;
mod dialog_jobs;
mod registered;

use crate::{
    REQUESTS, RequestRoute, ai_runtime, attach, attach_paths, pdf_presets, requests, send, source_queries, wire,
};
use serde_json::{Value, json};
use std::io::BufRead;
use std::sync::mpsc;

fn read_stdin(requests: mpsc::Sender<attach::Incoming>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(text) = line else { break };
            if requests.send(attach::Incoming::Line { text, mcp: false }).is_err() {
                break;
            }
        }
        let _ = requests.send(attach::Incoming::Quit);
    });
}

pub(super) fn run(context: requests::Context<'_>) {
    let (requests, incoming) = mpsc::channel();
    read_stdin(requests.clone());
    attach::sync(&requests);
    let mut ai = ai_runtime::Runtime::default();
    let mut collaboration = None;
    for request in incoming.iter() {
        let (mut req, mcp, ai_files): (Value, bool, Option<bool>) = match request {
            attach::Incoming::Quit => break,
            attach::Incoming::CollabReplica(job) => {
                job.finish(|job|collaboration::replica(job,&context));
                continue;
            }
            attach::Incoming::CollabDocument(job) => {
                job.finish(|job| collaboration::document(job, &context));
                continue;
            }
            attach::Incoming::Collaboration(message) => {
                send(context.out, message, &[]);
                continue;
            }
            attach::Incoming::AiModelList { request, result } => {
                let answer = ai.model_list_result(&request, result);
                send(context.out, answer, &[]);
                continue;
            }
            attach::Incoming::AiPump => {
                ai.tick(&context, &requests);
                continue;
            }
            attach::Incoming::AiResult { call, reply } => {
                ai.result(&call, reply, &requests);
                continue;
            }
            attach::Incoming::AiTool { request, files } => (request, true, Some(files)),
            attach::Incoming::Line { text, mcp } => {
                if text.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str(&text) {
                    Ok(v) => (v, mcp, None),
                    Err(e) => {
                        send(context.out, json!({"ok":false,"error":format!("bad request: {e}")}), &[]);
                        continue;
                    }
                }
            }
        };
        let id = req["id"].clone();
        let cmd = req["cmd"].as_str().unwrap_or("");
        if !mcp && folio_ai::COMMANDS.contains(&cmd) {
            let answer = ai.handle(&req, &context, &requests);
            if let Some(answer) = answer {
                send(context.out, answer, &[]);
            }
            continue;
        }
        if ai_files.is_none() && ai.blocks(cmd, &req) {
            send(context.out, json!({"id":id,"ok":false,"code":"aiTurnRunning","error":"aiTurnRunning"}), &[]);
            continue;
        }
        // an attached client's paths: relative to the project open in the app, checked, then this machine's (attach_paths.rs)
        if mcp {
            let current =
                context.session.lock().expect("shared state must remain unpoisoned after each operation").clone();
            match attach_paths::resolve_for(&mut req, current.as_deref(), ai_files) {
                Ok(Some(resolved)) => attach::reply_relative_to(&id, resolved),
                Ok(None) => {}
                Err(refused) => {
                    let mut reply = json!({"id": id, "ok": false, "code": "refused", "error": refused.error});
                    // what the client can do about it (a setting a person turns on, and where)
                    for (key, value) in refused.detail.as_object().into_iter().flatten() {
                        reply[key] = value.clone();
                    }
                    send(context.out, reply, &[]);
                    continue;
                }
            }
        }
        if crate::version_history::COMMANDS.contains(&req["cmd"].as_str().unwrap_or("")) || req.get("previewSession").is_some() || req["createRelease"] == true {
            if crate::version_history::dispatch_preview(&req, mcp, &context) { continue; }
            if crate::version_history::dispatch_release(&req, mcp, &context) { continue; }
            if crate::version_history::dispatch_restore(&req, &context, collaboration.as_ref()) { continue; }
            if crate::version_history::dispatch(&req, mcp, &context) { continue; }
        }
        if collaboration::dispatch(&mut collaboration, &req, mcp, &requests, &context) { continue; }
        let request = requests::Request { id, req, mcp, dialog_values: None, dialog_then: None };
        let Some(request) = registered::dispatch(&context, &requests, &mut ai, request) else {
            continue;
        };
        let req = &request.req;
        if source_queries::dispatch(req, context.out) {
            continue;
        }
        if let Some(reply) = pdf_presets::handle(req) {
            send(context.out, reply, &[]);
            continue;
        }
        let cmd = req["cmd"].as_str().unwrap_or("");
        let Some((_, route)) = REQUESTS.iter().find(|(name, _)| *name == cmd) else {
            send(context.out, wire::error_reply(&request.id, format!("unknown cmd {cmd}")), &[]);
            continue;
        };
        match route {
            RequestRoute::Handle(handle) => {
                handle(&context, request);
            }
            RequestRoute::Quit => break,
        }
    }
    ai.shutdown(&context);
    attach::shutdown();
}
