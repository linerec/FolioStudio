//! Debounce ordinary edits in an installed working copy. Receipts advance the
//! stored base separately, so changes made during a transfer remain eligible.
mod watch;
use super::{Outgoing, Request, Route, missing};
use crate::{model::receive::Change, store::participant::ParticipantStore};
use folio_collab_proto::device::DeviceKeys;
use folio_edit::{Editor, object_index::ObjectIndex};
use serde_json::{Value,json};
use std::{collections::BTreeMap, io, path::{Path,PathBuf},sync::{Arc,Mutex},time::Duration};
use tokio::{sync::{mpsc,oneshot},time::Instant};

pub struct Sample {
    pub root: PathBuf,
    pub document: String,
    pub parts: BTreeMap<String,String>,
}
/// The engine returns only committed, changed parts of the active working copy.
pub type Read = Box<dyn FnMut(&str,&str)->io::Result<Option<Sample>> + Send>;
struct Dirty {
    sample: Sample,
    first: Instant,
    last: Instant,
    changed_objects: Option<Vec<String>>,
}
pub(super) struct Worker {
    pub root: PathBuf,
    pub route: Arc<Route>,
    pub keys: Arc<DeviceKeys>,
    pub queue: Arc<Mutex<Outgoing>>,
    pub snapshot: Arc<Mutex<Value>>,
    pub sender: mpsc::Sender<Request>,
    pub read: Read,
    pub notify: super::Notify,
}
impl Worker {
    pub async fn run(mut self) {
        let space=super::super::host::space_name(&self.route.invite.space);
        let person=folio_project::util::hex(&self.route.invite.person);
        let mut dirty=BTreeMap::<PathBuf,Dirty>::new();
        let mut last_error=None;
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now=Instant::now();
            let result=(|| -> io::Result<()> {
                // Projection changes the editor and advances the base under this lock.
                // Never compare an earlier editor sample to a later projected base:
                // that would send the host's previous text back as a local edit.
                let mut queue=self.queue.lock().map_err(|_|missing())?;
                let sample=match (self.read)(&space,&person) {
                    Err(e) if e.kind()==io::ErrorKind::WouldBlock => return Ok(()),
                    result => result?,
                };
                if let Some(sample)=sample {
                    if let Some(d)=dirty.get_mut(&sample.root) {
                        d.sample.parts.extend(sample.parts);
                        d.last=now;
                        d.changed_objects=None;
                    } else if super::super::working_copy::installed(&self.root,&sample.root,&space,&person) {
                        dirty.insert(sample.root.clone(),Dirty{sample,first:now,last:now,changed_objects:None});
                    }
                }
                if dirty.is_empty(){return Ok(())}
                let Ok(state)=self.snapshot.try_lock().map(|s|s.clone()) else {return Ok(())};
                if state["closed"]==true {dirty.clear(); return Ok(())}
                let mut finished=Vec::new();
                for (root,d) in &mut dirty {
                    let waiting = now.duration_since(d.first);
                    if now.duration_since(d.last) < Duration::from_millis(500)
                        && (waiting < Duration::from_millis(500) ||
                            waiting < Duration::from_secs(3) && !d.watched(&state,&person)?) {
                        continue;
                    }
                    if self.flush(&d.sample,&state,&mut queue)? {finished.push(root.clone())}
                    else {d.first=now;d.last=now}
                }
                for root in finished {dirty.remove(&root);}
                Ok(())
            })();
            match result {
                Ok(())=>last_error=None,
                Err(e) if last_error.as_ref()!=Some(&e.to_string())=>{
                    last_error=Some(e.to_string());
                    (self.notify)(json!({"event":"collab.outgoing.changed","error":e.to_string()}));
                }
                _=>{}
            }
        }
    }
    fn flush(&self,sample:&Sample,state:&Value,q:&mut Outgoing)->io::Result<bool>{
        let mut store=ParticipantStore::open(&sample.root)?;
        let mut replica=store.load()?;
        let editor=Editor::new(sample.parts.clone());
        let index=ObjectIndex::new(&editor,folio_project::hash::sha256_bytes).map_err(|e|io::Error::other(e.to_string()))?;
        let owned=&state["ownership"][&sample.document];
        let mut in_flight=false;
        for row in index.entries() {
            let Some(assignment)=owned[&row.id].as_str() else {continue};
            let Some(base)=replica.replica.base.get(&row.id) else {continue};
            if replica.replica.waiting.contains(&row.id){continue}
            let pending=replica.pending().find(|(_,c)| c.object==row.id).map(|(id,c)|(id.clone(),c.clone()));
            let (id,change)=if let Some(pending)=pending {
                pending
            }else{
                if base.as_str()==row.sha256 {continue}
                let xml=editor.part(&row.part).and_then(|s|s.get(row.bytes.clone())).ok_or_else(missing)?;
                let change=Change{document:sample.document.clone(),assignment:assignment.to_owned(),object:row.id.clone(),base:base.clone(),xml:xml.into()};
                let id=folio_project::util::hex(&super::random::<16>()?);
                replica.queue(&id,change.clone())?;
                store.save(&replica)?;
                (id,change)
            };
            let body=json!({"cmd":"collab.changes.send","request":id,"change":change});
            let exists=q.has(super::hex_bytes(&id)?);
            let entry=q.add_copy(&self.route,&self.keys,body)?;
            if !entry.blocked { in_flight=true; }
            if !exists && state["connected"]==true {
                let (answer,_)=oneshot::channel();
                let _=self.sender.try_send(Request::Command{delivery:Some(entry.id),body:entry.body,answer});
            }
        }
        Ok(!in_flight)
    }
}
pub(super) fn acknowledge(root:&Path,body:&Value,receipt:&Value)->io::Result<()>{
    use crate::store::blobs::BlobStore;
    let change:Change=serde_json::from_value(body["change"].clone())?;
    let mut store=ParticipantStore::open(root)?;
    let mut state=store.load()?;
    let id=super::field(body,"request")?;
    if state.pending().any(|(k,_)|k==id) {
        let hash=store.put(change.xml.as_bytes())?;
        if !state.confirm(id,&hash,&serde_json::from_value(receipt.clone())?) { return Err(missing()) }
        store.save(&state)?;
    }
    Ok(())
}
