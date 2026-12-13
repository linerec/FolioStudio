pub mod draft;
use super::{catalog::Catalog, space::Space};
use crate::store::blobs::{BlobStore, Digest, verified};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Target {
    Page,
    Area,
    Objects(BTreeSet<String>),
    Text { story: String, start: u32, end: u32 },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reference {
    pub document: String,
    pub page: String,
    pub target: Target,
    pub bounds: [f64; 4],
    pub fingerprint: Digest,
    pub thumbnail: Digest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<BTreeSet<String>>,
    /// UTF-16 positions in the message body and the original selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<(u32, u32, String)>,
}
impl Reference {
    fn proof(&self) -> io::Result<Digest> {
        let mut target = self.clone();
        target.anchor = None;
        Ok(Digest::of(&serde_json::to_vec(&target)?))
    }
    pub fn visible(&self, who: &str, space: &Space, catalog: &Catalog) -> bool {
        if let Some(scope) = &self.scope {
            return scope.contains(&self.page) && (who == space.host || scope.is_subset(&space.visible(who, &self.document)));
        }
        let pages = if who == space.host {
            catalog.pages.clone()
        } else {
            space.visible(who, &self.document)
        };
        if self.document != catalog.document
            || !catalog.pages.contains(&self.page)
            || !pages.contains(&self.page)
            || !self.bounds.iter().all(|f| f.is_finite())
            || self.bounds[0] > self.bounds[2]
            || self.bounds[1] > self.bounds[3]
        {
            return false;
        }
        let can_see =
            |id: &str| catalog.visible(id, &pages) && catalog.objects[id].contains(&self.page);
        match &self.target {
            Target::Page | Target::Area => true,
            Target::Objects(ids) => !ids.is_empty() && ids.iter().all(|id| can_see(id)),
            Target::Text { story, start, end } => start < end && can_see(story),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Action {
    Post {
        text: String,
        references: Vec<Reference>,
        system: bool,
    },
    Edit {
        post: u64,
        text: String,
    },
    /// Only the host's confirmed image-sharing operation may append this event.
    Image {
        text: String,
        thumbnail: Digest,
    },
    Delete(u64),
    Pin {
        post: u64,
        value: bool,
    },
    Resolve {
        post: u64,
        value: bool,
    },
    Read(u64),
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub time: u64,
    pub actor: String,
    pub action: Action,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Post {
    pub actor: String,
    pub time: u64,
    pub text: Option<String>,
    pub references: Vec<Reference>,
    #[serde(default)]
    pub image: Option<Digest>,
    pub system: bool,
    pub edited: bool,
    pub pinned: bool,
    pub resolved: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Room {
    pub members: BTreeSet<String>,
    pub closed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub restricted: BTreeSet<String>,
    seq: u64,
    posts: BTreeMap<u64, Post>,
    read: BTreeMap<String, u64>,
    #[serde(default)]
    captures: BTreeSet<Digest>,
    #[serde(default)]
    deleted_scope: BTreeMap<u64, Vec<Reference>>,
}
fn reject(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
impl Room {
    pub fn read_through(&self, person: &str) -> u64 {
        self.read.get(person).copied().unwrap_or(0)
    }
    pub fn sequence(&self) -> u64 {
        self.seq
    }
    pub fn create(actor: &str, space: &Space, mut members: BTreeSet<String>) -> io::Result<Self> {
        if actor != space.host
            || members
                .iter()
                .any(|p| p != actor && !space.people.contains_key(p))
        {
            return Err(reject("roomMembership"));
        }
        members.insert(actor.into());
        Ok(Self {
            members,
            closed: false,
            title: String::new(),
            restricted: BTreeSet::new(),
            seq: 0,
            posts: Default::default(),
            read: Default::default(),
            captures: Default::default(),
            deleted_scope: Default::default(),
        })
    }
    pub fn posts<'a>(
        &'a self,
        who: &'a str,
        space: &'a Space,
        catalog: &'a Catalog,
    ) -> impl Iterator<Item = (&'a u64, &'a Post)> {
        self.posts.iter().filter(move |(id, p)| {
            self.members.contains(who)
                && p.references
                    .iter()
                    .chain(self.deleted_scope.get(id).into_iter().flatten())
                    .all(|r| r.visible(who, space, catalog))
        })
    }
    pub fn unread(&self, who: &str, space: &Space, catalog: &Catalog) -> usize {
        self.posts(who, space, catalog)
            .filter(|(seq, p)| {
                p.text.is_some() && p.actor != who && **seq > *self.read.get(who).unwrap_or(&0)
            })
            .count()
    }
    pub fn unread_by(
        &self,
        seq: u64,
        who: &str,
        space: &Space,
        catalog: &Catalog,
    ) -> Option<BTreeSet<String>> {
        let post = self
            .posts(who, space, catalog)
            .find(|(id, _)| **id == seq)?
            .1;
        Some(
            self.members
                .iter()
                .filter(|p| {
                    **p != post.actor
                        && self.read.get(*p).copied().unwrap_or(0) < seq
                        && post.references.iter().all(|r| r.visible(p, space, catalog))
                })
                .cloned()
                .collect(),
        )
    }
    /// The host constructs the target from its document and renders the corresponding crop.
    /// Bind its complete coordinates and fingerprint to those image bytes.
    pub fn capture(
        &mut self,
        document: String,
        page: String,
        target: Target,
        bounds: [f64; 4],
        fingerprint: Digest,
        crop: folio_render::Raster,
        blobs: &mut dyn BlobStore,
    ) -> io::Result<Reference> {
        let (png, _, _) = folio_render::bounded_png(crop, 256 * 1024).map_err(io::Error::other)?;
        self.bind_png(document, page, target, bounds, fingerprint, &png, None, blobs)
    }
    pub(crate) fn bind_png(&mut self, document: String, page: String, target: Target, bounds: [f64;4],
        fingerprint: Digest, png: &[u8], scope: Option<BTreeSet<String>>, blobs: &mut dyn BlobStore) -> io::Result<Reference> {
        if png.len() > 256 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n") { return Err(reject("invalidThumbnail")); }
        let reference = Reference {
            document,
            page,
            target,
            bounds,
            fingerprint,
            thumbnail: blobs.put(png)?, scope, anchor: None,
        };
        self.captures
            .insert(reference.proof()?);
        Ok(reference)
    }

    /// Host deliberately shares just the rendered crop with all room members.
    pub fn share_image(
        &mut self,
        who: &str,
        space: &Space,
        time: u64,
        text: String,
        reference: &Reference,
        confirmed: bool,
        blobs: &dyn BlobStore,
        append: impl FnOnce(&Entry) -> io::Result<()>,
    ) -> io::Result<u64> {
        if self.closed
            || !self.members.contains(who)
            || who != space.host
            || !confirmed
            || text.trim().is_empty()
            || text.len() > 32_768
            || !self
                .captures
                .contains(&reference.proof()?)
        {
            return Err(reject("imageSharingConfirmation"));
        }
        verified(blobs, &reference.thumbnail)?;
        self.publish(
            who,
            time,
            Action::Image {
                text,
                thumbnail: reference.thumbnail.clone(),
            },
            append,
        )
    }

    /// The host assigns order and timestamp. Publish only after durable append succeeds.
    pub fn submit(
        &mut self,
        who: &str,
        time: u64,
        action: Action,
        space: &Space,
        catalog: &Catalog,
        blobs: &dyn BlobStore,
        append: impl FnOnce(&Entry) -> io::Result<()>,
    ) -> io::Result<u64> {
        if !self.members.contains(who) || self.closed {
            return Err(reject("roomUnavailable"));
        }
        if self.restricted.contains(who) && matches!(&action, Action::Post { .. } | Action::Edit { .. }) {
            return Err(reject("chatRestricted"));
        }
        let valid_text = |s: &str| !s.trim().is_empty() && s.len() <= 32_768;
        match &action {
            Action::Post {
                text,
                references,
                system,
            } => {
                if !valid_text(text) || (*system && who != space.host) || references.len() > 16 {
                    return Err(reject("invalidPost"));
                }
                let units: Vec<_> = text.encode_utf16().collect();
                for r in references {
                    if let Some((start,end,word)) = &r.anchor {
                        if word.is_empty() || units.get(*start as usize..*end as usize)
                            .is_none_or(|s| !s.iter().copied().eq(word.encode_utf16())) { return Err(reject("invalidAnchor")); }
                    }
                    if !self.captures.contains(&r.proof()?)
                        || !self.members.iter().all(|p| r.visible(p, space, catalog))
                    {
                        return Err(reject("referenceOutsideRoomScope"));
                    }
                    let png = verified(blobs, &r.thumbnail)?;
                    if png.len() > 256 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                        return Err(reject("invalidThumbnail"));
                    }
                }
            }
            Action::Image { .. } => return Err(reject("imageSharingConfirmation")),
            Action::Read(seq) => {
                if *seq > self.seq {
                    return Err(reject("unknownPost"));
                }
            }
            a => {
                let id = match a {
                    Action::Edit { post, .. }
                    | Action::Pin { post, .. }
                    | Action::Resolve { post, .. }
                    | Action::Delete(post) => *post,
                    _ => unreachable!(),
                };
                let p = self
                    .posts(who, space, catalog)
                    .find(|(n, _)| **n == id)
                    .map(|(_, p)| p)
                    .ok_or_else(|| reject("unknownPost"))?;
                if p.text.is_none()
                    || match a {
                        Action::Edit { text, .. } => {
                            p.actor != who || p.system || !valid_text(text)
                        }
                        Action::Delete(_) => p.actor != who && who != space.host,
                        _ => false,
                    }
                {
                    return Err(reject("postPermission"));
                }
            }
        }
        self.publish(who, time, action, append)
    }
    /// Stage a host-generated workflow notice in the same checkpoint as the assignment.
    pub(crate) fn system_post(&mut self, actor: &str, time: u64, text: String, pinned: bool,
        mut append: impl FnMut(&Entry) -> io::Result<()>) -> io::Result<()> {
        let post = self.publish(actor, time, Action::Post { text, references: vec![], system: true }, &mut append)?;
        if pinned { self.publish(actor, time, Action::Pin {post, value: true}, append)?; }
        Ok(())
    }
    fn publish(
        &mut self,
        who: &str,
        time: u64,
        action: Action,
        append: impl FnOnce(&Entry) -> io::Result<()>,
    ) -> io::Result<u64> {
        let event = Entry {
            seq: self
                .seq
                .checked_add(1)
                .ok_or_else(|| reject("sequenceExhausted"))?,
            time,
            actor: who.into(),
            action,
        };
        append(&event)?;
        self.fold(event)?;
        Ok(self.seq)
    }
    /// Rebuild from the host's verified append-only records in sequence order.
    pub fn fold(&mut self, event: Entry) -> io::Result<()> {
        if self.seq.checked_add(1) != Some(event.seq) || !self.members.contains(&event.actor) {
            return Err(reject("chatSequence"));
        }
        let missing = || reject("unknownPost");
        let image = match &event.action {
            Action::Image { thumbnail, .. } => Some(thumbnail.clone()),
            _ => None,
        };
        let action = match event.action {
            Action::Image { text, .. } => Action::Post {
                text,
                references: Vec::new(),
                system: false,
            },
            action => action,
        };
        match action {
            Action::Image { .. } => unreachable!(),
            Action::Post {
                text,
                references,
                system,
            } => {
                self.posts.insert(
                    event.seq,
                    Post {
                        actor: event.actor,
                        time: event.time,
                        text: Some(text),
                        references,
                        image,
                        system,
                        edited: false,
                        pinned: false,
                        resolved: false,
                    },
                );
            }
            Action::Edit { post, text } => {
                let p = self.posts.get_mut(&post).ok_or_else(missing)?;
                p.text = Some(text);
                p.edited = true;
            }
            Action::Delete(post) => {
                let p = self.posts.get_mut(&post).ok_or_else(missing)?;
                p.text = None;
                self.deleted_scope
                    .insert(post, std::mem::take(&mut p.references));
                p.image = None;
                p.pinned = false;
            }
            Action::Pin { post, value } => {
                self.posts.get_mut(&post).ok_or_else(missing)?.pinned = value
            }
            Action::Resolve { post, value } => {
                self.posts.get_mut(&post).ok_or_else(missing)?.resolved = value
            }
            Action::Read(seq) => {
                let mark = self.read.entry(event.actor).or_default();
                *mark = (*mark).max(seq);
            }
        }
        self.seq = event.seq;
        Ok(())
    }
}
