use super::{
    field, missing, now, random,
    state::{Record, Storage},
};
use crate::{
    model::{
        catalog::Catalog,
        chat::{Action, Entry, Room},
    },
    store::blobs::verified,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Logged {
    pub entry: Entry,
    pub request: Option<String>,
}
impl Record {
    pub(super) fn assignment_post(&mut self, id: &str, event: &str, page: Option<&str>, note: Option<&str>) -> io::Result<()> {
        let assignment = self.state.space.assignments.get(id).ok_or_else(missing)?;
        let person = &assignment.person;
        let Some(room) = self.state.rooms.get_mut(person) else { return Ok(()); };
        if room.closed { return Ok(()); }
        let page = page.filter(|p| assignment.pages.contains(*p)).or_else(|| assignment.pages.first().map(String::as_str));
        let text = json!({"event":event,"assignment":id,"page":page,"note":note}).to_string();
        if text.len() > 32_768 { return Err(missing()); }
        let actor = if event == "submitted" {person} else {&self.state.space.host};
        let mut append = |entry: &Entry| {
            self.system_chat.push((person.clone(), Logged { entry: entry.clone(), request: None }));
            Ok(())
        };
        room.system_post(actor, now(), text, event == "collab.review.requestChanges", &mut append)
    }
    pub(super) fn flush_system_chat(&self, journal: &mut crate::store::journal::Journal) -> io::Result<()> {
        for (id, logged) in &self.system_chat {
            journal.append_chat(id, logged.entry.seq, logged)?;
        }
        Ok(())
    }
    pub(super) fn remember(&mut self, room: &str, logged: &Logged) {
        if let Some(key) = &logged.request {
            self.chat_receipts.insert(
                format!("{room}/{}/{key}", logged.entry.actor),
                logged.entry.seq,
            );
        }
    }
}
#[derive(Default)]
pub(super) struct Typing(BTreeMap<(String, String), Instant>);
impl Typing {
    pub fn active(&mut self, room: &str, who: &str, members: &BTreeSet<String>) -> Vec<&str> {
        let now = Instant::now();
        self.0
            .retain(|_, t| now.duration_since(*t) < Duration::from_secs(4));
        self.0
            .keys()
            .filter(|(r, p)| r == room && p != who && members.contains(p))
            .map(|(_, p)| p.as_str())
            .collect()
    }
}
pub(super) fn rooms(record: &Record, who: &str, typing: &mut Typing) -> Value {
    let cat = Catalog::default();
    let space = &record.state.space;
    let rooms: Vec<_> = record.state.rooms.iter().filter(|(_,r)|r.members.contains(who)).map(|(id,r)| {
        let names: BTreeMap<_,_> = r.members.iter().filter_map(|p| space.people.get(p).map(|person| (p, &person.name))).collect();
        let colors: BTreeMap<_,_> = r.members.iter().filter_map(|p| space.people.get(p).map(|person| (p, &person.color))).collect();
        json!({"room":id,"title":r.title,"members":r.members,"names":names,"colors":colors,"self":who,"host":space.host,"restricted":r.restricted,
            "readThrough":r.read_through(who),"closed":r.closed,"sequence":r.sequence(),"unread":r.unread(who,space,&cat),"typing":typing.active(id,who,&r.members)})
    }).collect();
    json!(rooms)
}
pub(super) fn command(
    store: &mut Storage,
    who: &str,
    name: &str,
    v: &Value,
    typing: &mut Typing,
) -> io::Result<Value> {
    if name == "collab.chat.rooms" {
        return Ok(rooms(&store.record, who, typing));
    }
    if name == "collab.chat.createRoom" {
        let members: BTreeSet<String> = serde_json::from_value(v["members"].clone())?;
        if members.is_empty() || members.len() > 128 {
            return Err(missing());
        }
        let room = folio_project::util::hex(&random::<16>()?);
        return store.update(|r| {
            let mut channel = Room::create(who, &r.state.space, members)?;
            if let Some(value) = v.get("title") {
                let title = value.as_str().ok_or_else(missing)?.trim();
                if title.is_empty() || title.chars().count() > 80 { return Err(missing()); }
                channel.title = title.to_owned();
            }
            r.state.rooms.insert(room.clone(), channel);
            Ok(json!({"room":room}))
        });
    }
    let id = field(v, "room")?;
    let room = store
        .record
        .state
        .rooms
        .get(id)
        .filter(|r| r.members.contains(who))
        .ok_or_else(missing)?;
    let catalog = Catalog::default();
    let space = &store.record.state.space;
    if name == "collab.chat.thumbnail" {
        let seq = v["post"].as_u64().ok_or_else(missing)?;
        let post = room.posts(who,space,&catalog).find(|(id,_)|**id==seq).ok_or_else(missing)?.1;
        let hash = field(v,"hash")?;
        let key = post.image.iter().chain(post.references.iter().map(|r| &r.thumbnail)).find(|key|key.as_str()==hash).ok_or_else(missing)?;
        let bytes = verified(&store.journal.blobs()?,key)?;
        return Ok(json!({"png":folio_project::idmlparts::base64_lines(&bytes).split_whitespace().collect::<String>()}));
    }
    if name == "collab.chat.list" {
        let after = v
            .get("after")
            .map(|v| v.as_u64().ok_or_else(missing))
            .transpose()?
            .unwrap_or(0);
        let pinned = v["pinned"].as_bool().unwrap_or(false);
        let posts:Vec<_>=room.posts(who,space,&catalog).filter(|(seq,p)|**seq>after && (!pinned || p.pinned && !p.resolved && p.text.is_some())).take(100).map(|(seq,p)|json!({"seq":seq,"post":p,"unreadBy":room.unread_by(*seq,who,space,&catalog)})).collect();
        return Ok(json!({"posts":posts,"sequence":room.sequence()}));
    }
    if name == "collab.chat.restrict" {
        let person = field(v, "person")?;
        let restricted = v["value"].as_bool().ok_or_else(missing)?;
        if who != space.host || person == who || !room.members.contains(person) || room.closed { return Err(missing()); }
        return store.update(|r| {
            let room = r.state.rooms.get_mut(id).ok_or_else(missing)?;
            if restricted { room.restricted.insert(person.into()); } else { room.restricted.remove(person); }
            Ok(json!({}))
        });
    }
    if name == "collab.chat.typing" {
        if room.closed {
            return Err(missing());
        }
        let key = (id.into(), who.into());
        if v["active"].as_bool().ok_or_else(missing)? {
            if room.restricted.contains(who) { return Err(missing()); }
            typing.0.insert(key, Instant::now());
        } else {
            typing.0.remove(&key);
        }
        return Ok(json!({}));
    }
    let request = v
        .get("request")
        .map(|v| {
            let s = v.as_str().ok_or_else(missing)?;
            super::hex_bytes::<16>(s)?;
            Ok::<_, io::Error>(s.to_string())
        })
        .transpose()?;
    if let Some(key) = &request {
        if let Some(seq) = store.record.chat_receipts.get(&format!("{id}/{who}/{key}")) {
            return Ok(json!({"sequence":seq}));
        }
    }
    let text = || v["text"].as_str().map(str::to_owned).ok_or_else(missing);
    let post = || v["post"].as_u64().ok_or_else(missing);
    let flag = || v["value"].as_bool().ok_or_else(missing);
    let action = match name {
        "collab.chat.shareImage" => Action::Image { text: text()?, thumbnail: serde_json::from_value(v["reference"]["thumbnail"].clone())? },
        "collab.chat.send" => Action::Post {
            text: text()?,
            references: serde_json::from_value(
                v.get("references").cloned().unwrap_or_else(|| json!([])),
            )?,
            system: false,
        },
        "collab.chat.edit" => Action::Edit {
            post: post()?,
            text: text()?,
        },
        "collab.chat.delete" => Action::Delete(post()?),
        "collab.chat.markRead" => Action::Read(post()?),
        "collab.chat.resolve" => Action::Resolve {
            post: post()?,
            value: flag()?,
        },
        "collab.chat.pin" => Action::Pin {
            post: post()?,
            value: flag()?,
        },
        _ => return Err(missing()),
    };
    let blobs = store.journal.blobs()?;
    store.update_journal(|r, j| {
        let room = r.state.rooms.get_mut(id).ok_or_else(missing)?;
        let mut published = None;
        let append = |entry:&Entry| {
                let logged = Logged {
                    entry: entry.clone(),
                    request,
                };
                j.append_chat(id, entry.seq, &logged)?;
                published = Some(logged);
                Ok(())
            };
        let seq = if let Action::Image{text,..}=action {
            room.share_image(who,&r.state.space,now(),text,&serde_json::from_value(v["reference"].clone())?,
                v["confirmed"]==true,&blobs,append)?
        } else {
            room.submit(who,now(),action,&r.state.space,&catalog,&blobs,append)?
        };
        r.remember(id, &published.ok_or_else(missing)?);
        Ok(json!({"sequence":seq}))
    })
}
