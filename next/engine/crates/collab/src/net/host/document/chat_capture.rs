use super::{Catalog, Digest, Job, Value, field, io, json, missing};
use crate::model::chat::Target;
use std::collections::BTreeSet;

impl Job {
    pub fn is_chat_capture(&self) -> bool { self.request["cmd"] == "collab.chat.capture" }

    pub fn capture_chat(&self, catalog: &Catalog,
        render: impl FnOnce(&str, &Value) -> io::Result<([f64; 4], Digest, Vec<u8>)>) -> io::Result<Value> {
        let mut store = self.shared.storage()?;
        store.usable()?;
        let req = &self.request;
        let state = &store.record.state;
        let space = &state.space;
        let who = if self.device == space.host { &space.host } else {
            &space.devices.get(&self.device).filter(|d| d.allowed && space.people.contains_key(&d.person)).ok_or_else(missing)?.person
        };
        let id = field(req, "room")?;
        let room = state.rooms.get(id).filter(|r| !r.closed && r.members.contains(who) && !r.restricted.contains(who)).ok_or_else(missing)?;
        let page = field(req,"page")?;
        if store.record.closing || field(req,"document")? != catalog.document || !catalog.pages.contains(page) { return Err(missing()); }
        let spec = &req["spec"];
        let target = match field(spec,"kind")? {
            "page" => Target::Page,
            "region" => Target::Area,
            "objects" => {
                let ids: BTreeSet<String> = serde_json::from_value(spec["ids"].clone())?;
                if ids.is_empty() || ids.len()>128 { return Err(missing()); }
                Target::Objects(ids)
            }
            "text" => {
                let offset = |k: &str| spec[k].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(missing);
                let (start,end)=(offset("start")?,offset("end")?);
                if start>=end { return Err(missing()); }
                Target::Text{story:field(spec,"story")?.into(),start,end}
            }
            _ => return Err(missing()),
        };
        let mut scope = BTreeSet::from([page.to_owned()]);
        let mut include = |id: &str| -> io::Result<()> {
            scope.extend(catalog.objects.get(id).filter(|p| p.contains(page)).ok_or_else(missing)?.iter().cloned());
            Ok(())
        };
        match &target {
            Target::Objects(ids) => for id in ids { include(id)?; },
            Target::Text{story,..} => include(story)?,
            _ => {}
        }
        let allowed = |p:&str| p == space.host || scope.is_subset(&space.visible(p,&catalog.document));
        if !allowed(who) { return Err(missing()); }
        let blocked: Vec<_> = room.members.iter().filter(|p| !allowed(p)).filter_map(|p| space.people.get(p).map(|m|m.name.clone())).collect();
        let shareable = room.members.iter().all(|p| allowed(p));
        if !shareable && who != &space.host { return Err(missing()); }
        let (bounds, fingerprint, png) = render(page,spec)?;
        let mut blobs = store.journal.blobs()?;
        store.update(|r| {
            let room=r.state.rooms.get_mut(id).ok_or_else(missing)?;
            let reference=room.bind_png(catalog.document.clone(),page.into(),target,bounds,fingerprint,&png,Some(scope),&mut blobs)?;
            Ok(json!({"reference":reference,"shareable":shareable,"blocked":blocked,"png":folio_project::idmlparts::base64_lines(&png).split_whitespace().collect::<String>()}))
        })
    }
}
