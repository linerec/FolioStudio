use super::{
    Catalog, Digest, Editor, InboxEntry, Job, Path, Resources, SavedPart, Value, field, io,
    json, missing, now,
};
use crate::store::state::IncomingLayout;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::net::host) fn entry(device: &str, req: &Value) -> io::Result<InboxEntry> {
    match (req.get("change"), req.get("layout")) {
        (Some(_), None) => Ok(InboxEntry::Object(super::incoming(device, req)?)),
        (None, Some(data)) => Ok(InboxEntry::Layout(IncomingLayout {
            device: device.into(),
            request: field(req, "request")?.into(),
            layout: serde_json::from_value(data.clone())?,
        })),
        _ => Err(missing()),
    }
}
pub(in crate::net::host) fn identity(entry: &InboxEntry) -> (&str, &str) {
    match entry {
        InboxEntry::Object(m) => (&m.device, &m.request),
        InboxEntry::Layout(m) => (&m.device, &m.request),
    }
}
pub(in crate::net::host) fn assignment(entry: &InboxEntry) -> &str {
    match entry {
        InboxEntry::Object(m) => &m.change.assignment,
        InboxEntry::Layout(m) => &m.layout.assignment,
    }
}
pub(super) fn wire(entry: InboxEntry) -> (String, Value) {
    match entry {
        InboxEntry::Layout(m) => (
            m.device,
            json!({"cmd":"collab.changes.send","request":m.request,"layout":m.layout}),
        ),
        InboxEntry::Object(m) => (
            m.device,
            json!({"cmd":"collab.changes.send","request":m.request,"change":m.change,"reviewOverlap":m.review_overlap}),
        ),
    }
}
impl Job {
    pub(super) fn apply_layout(
        &self,
        store: &mut super::super::state::Storage,
        editor: &mut Editor,
        catalog: &Catalog,
        file: &Path,
        resources: &Resources,
        measure: impl FnOnce(&Editor) -> io::Result<Catalog>,
        publish: impl FnOnce(&Editor) -> io::Result<()>,
    ) -> io::Result<Value> {
        let InboxEntry::Layout(msg) = entry(&self.device, &self.request)? else {
            return Err(missing());
        };
        let mut next = store.record.for_update()?;
        if !next
            .state
            .space
            .assignments
            .get(&msg.layout.assignment)
            .is_some_and(|a| a.document == catalog.document)
        {
            return Err(missing());
        }
        let seq = self.seq.ok_or_else(missing)?;
        let before: BTreeMap<_, _> = editor
            .parts()
            .iter()
            .map(|(n, s)| (n.clone(), Digest::of(s.as_bytes())))
            .collect();
        let version = editor.version();
        let mut blobs = store.journal.blobs()?;
        let receipt = next.state.receive_layout(
            &mut store.journal,
            seq,
            &msg,
            now(),
            editor,
            catalog,
            resources,
            &mut blobs,
            measure,
        )?;
        next.advance(seq)?;
        store.recovery.received(&mut next, &msg.device, &msg.request, &catalog.document, msg.layout.operation.id(), &receipt, true)?;
        let detail = (version != editor.version()).then(|| super::super::history::Accepted {
            document: &catalog.document, actor: &self.device, object: msg.layout.operation.id(),
            kind: "PageLayout", pages: vec![msg.layout.page.clone()], before: &msg.layout.base,
            category: match &msg.layout.operation {
                crate::model::layout::Operation::Create { .. } => folio_history::Category::Added,
                crate::model::layout::Operation::Delete { .. } => folio_history::Category::Removed,
                crate::model::layout::Operation::Arrange { .. } => folio_history::Category::Geometry,
            }, receipt: &receipt,
        });
        next.stage_history(&store.vault().device(None)?, detail)?;
        if version == editor.version() {
            store.healthy = false;
            store
                .journal
                .finish_entry(&next.state.space.host, next.revision, seq, &next)?;
        } else {
            // A new story may change the spread, designmap and story part in one document save.
            let names = before
                .keys()
                .chain(editor.parts().keys())
                .collect::<BTreeSet<_>>();
            let after = names
                .into_iter()
                .filter_map(|n| {
                    let digest = editor.part(n).map(|s| Digest::of(s.as_bytes()));
                    (before.get(n) != digest.as_ref()).then_some((n.clone(), digest))
                })
                .collect::<Vec<_>>();
            if after.is_empty() {
                return Err(missing());
            }
            let digest = Digest::of(&serde_json::to_vec(&after)?);
            next.saved_part = Some(SavedPart {
                file: folio_project::paths::relative_to_root(self.root(), file)
                    .map_err(io::Error::other)?
                    .as_str()
                    .into(),
                document: catalog.document.clone(),
                part: String::new(),
                related: after.into_iter().map(|(name, _)| name).collect(),
            });
            store.healthy = false;
            store.journal.commit_entry(
                &next.state.space.host,
                next.revision,
                seq,
                &digest,
                &next,
                || publish(editor),
            )?;
        }
        store.install(next)?;
        if let Some(send) = self.shared.notify.lock().map_err(|_| missing())?.as_ref() {
            send(
                json!({"event":"collab.document.changed","document":catalog.document,"receipt":receipt}),
            );
        }
        Ok(json!({"receipt":receipt}))
    }
}
