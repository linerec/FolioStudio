use crate::Session;
use folio_collab::net::participant::batch::{Read, Sample};
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex, Weak},
};

pub(super) fn new(sessions: Arc<Mutex<Option<Arc<Session>>>>) -> Read {
    let mut previous = Weak::new();
    let mut revs = BTreeMap::new();
    Box::new(move |space, person| {
        let current = sessions
            .try_lock()
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?
            .clone();
        let Some(s) = current else { return Ok(None) };
        let (Some(f), Some(edit)) = (&s.folio, &s.edit) else {
            return Ok(None);
        };
        let Some(id) = f.opened.project.file.extra.get("collab") else {
            return Ok(None);
        };
        if f.read_only()
            || id["role"] != "participant"
            || id["space"] != space
            || id["person"] != person
        {
            return Ok(None);
        }
        let state = match edit.try_lock() {
            Ok(s) => s,
            Err(_) => return Err(io::ErrorKind::WouldBlock.into()),
        };
        let editor = &state.editor;
        if editor.preview_label().is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let fresh = !Weak::ptr_eq(&previous, &Arc::downgrade(edit));
        if !fresh && &revs == editor.part_revs() {
            return Ok(None);
        }
        let parts = editor
            .parts()
            .iter()
            .filter(|(part, _)| {
                (part.starts_with("Stories/") || part.starts_with("Spreads/"))
                    && (fresh || revs.get(*part) != editor.part_revs().get(*part))
            })
            .map(|(p, s)| (p.clone(), s.clone()))
            .collect();
        previous = Arc::downgrade(edit);
        revs.clone_from(editor.part_revs());
        Ok(Some(Sample {
            root: f.opened.project.root.clone(),
            document: f.opened.manifest.id.clone(),
            parts,
        }))
    })
}

/// The opaque session ID prevents an old sequence from matching a reopened file.
pub(super) fn version(
    sessions: Arc<Mutex<Option<Arc<Session>>>>,
    root: std::path::PathBuf,
    participant: bool,
) -> folio_collab::net::host::Version {
    let cache = Mutex::new((Weak::new(), String::new()));
    Arc::new(move || {
        use folio_collab::net::host::ActiveDocument;
        let current = sessions.try_lock().ok()?.clone();
        let Some(f) = current.as_ref().and_then(|s| s.folio.as_ref()) else {
            return Some(ActiveDocument::Closed);
        };
        if participant {
            if f.opened.project.file.extra.get("collab")?["role"] != "participant" {
                return None;
            }
        } else if f.opened.project.root != root {
            return Some(ActiveDocument::Closed);
        }
        let edit = current.as_ref()?.edit.as_ref()?;
        let state = edit.try_lock().ok()?;
        if state.editor.preview_label().is_some() {
            return None;
        }
        let now = Arc::downgrade(edit);
        let mut old = cache.lock().ok()?;
        if !Weak::ptr_eq(&old.0, &now) {
            *old = (now, folio_project::util::uuid_v4());
        }
        Some(ActiveDocument::Open(
            f.opened.manifest.id.clone(),
            format!("{}-{}", old.1, state.editor.version()),
        ))
    })
}
