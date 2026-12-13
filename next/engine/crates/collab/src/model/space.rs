use super::catalog::Catalog;
use super::thread::{Kept, KeptThread};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    pub color: String,
    pub note: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub person: String,
    pub name: String,
    pub os: String,
    pub first_seen: u64,
    pub last_seen: u64,
    pub allowed: bool,
    slot: u64,
}
impl Device {
    pub fn configure_editor<'a>(
        &self,
        editor: &mut folio_edit::Editor,
        refs: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        editor
            .set_id_ranges(self.ids(), self.ids(), refs)
            .map_err(|e| e.to_string())
    }
    pub fn ids(&self) -> RangeInclusive<u64> {
        let start = self.slot << 40;
        start..=(start | ((1 << 40) - 1))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Permission {
    Text,
    TextImages,
    Layout,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Phase {
    #[default]
    Ready,
    Editing,
    Submitted,
    Locked,
    Complete,
    Revoked,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Edit,
    Submit,
    Approve,
    RequestChanges,
    Unlock,
    Finish,
    Revoke,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Assignment {
    pub person: String,
    pub document: String,
    pub pages: BTreeSet<String>,
    pub reference_pages: BTreeSet<String>,
    pub permission: Permission,
    pub deadline: Option<u64>,
    pub phase: Phase,
    pub edited_since_submission: bool,
}
impl Assignment {
    pub fn active(&self) -> bool {
        !matches!(self.phase, Phase::Complete | Phase::Revoked)
    }
    pub fn transition(&mut self, event: Event) -> Result<(), &'static str> {
        use Phase::*;
        self.phase = match (self.phase, event) {
            (Ready | Editing, Event::Edit)
            | (Submitted, Event::RequestChanges)
            | (Locked, Event::Unlock) => Editing,
            (Editing | Submitted, Event::Submit) => {
                self.edited_since_submission = false;
                Submitted
            }
            (Submitted, Event::Edit) => {
                self.edited_since_submission = true;
                Submitted
            }
            (Submitted, Event::Approve) if !self.edited_since_submission => Locked,
            (Locked, Event::Finish) => Complete,
            (_, Event::Revoke) if self.active() => Revoked,
            _ => return Err("invalidAssignmentTransition"),
        };
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Lock {
    Assignment(String),
    Page { document: String, page: String },
    Object { document: String, id: String },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub host: String,
    pub people: BTreeMap<String, Person>,
    pub devices: BTreeMap<String, Device>,
    pub assignments: BTreeMap<String, Assignment>,
    /// Document id → object id → assignment id. Repositioning never transfers ownership.
    pub owners: BTreeMap<String, BTreeMap<String, String>>,
    /// Original host-issued scope for delayed changes after revocation or page loss.
    #[serde(default)]
    pub granted: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    pub locks: BTreeSet<Lock>,
    next_slot: u64,
    /// Kept threads (design 16-23): document → story → the paragraph ranges of the
    /// assignments that edit it. Host-only: a participant receives only its range's text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept: BTreeMap<String, BTreeMap<String, KeptThread>>,
}
impl Space {
    pub fn register_device(
        &mut self,
        id: &str,
        person: &str,
        name: String,
        os: String,
        now: u64,
        allowed: bool,
    ) -> Result<&Device, &'static str> {
        if !self.people.contains_key(person) || self.devices.contains_key(id) {
            return Err("unknownPersonOrExistingDevice");
        }
        let slot = self
            .next_slot
            .checked_add(1)
            .filter(|s| *s < (1 << 24))
            .ok_or("idRangeExhausted")?;
        self.devices.insert(
            id.into(),
            Device {
                person: person.into(),
                name,
                os,
                first_seen: now,
                last_seen: now,
                allowed,
                slot,
            },
        );
        self.next_slot = slot;
        Ok(&self.devices[id])
    }
    /// Catalog is rebuilt from the host document when granting pages.
    pub fn assign(
        &mut self,
        key: &str,
        assignment: Assignment,
        catalog: &Catalog,
    ) -> Result<(), &'static str> {
        if assignment.document != catalog.document
            || !self.people.contains_key(&assignment.person)
            || assignment.pages.is_empty()
            || !assignment.pages.is_subset(&catalog.pages)
            || !assignment.reference_pages.is_subset(&catalog.pages)
            || assignment.phase != Phase::Ready
            || self.assignments.contains_key(key)
        {
            return Err("invalidAssignment");
        }
        if self.assignments.values().any(|a| {
            a.document == assignment.document
                && a.active()
                && !a.pages.is_disjoint(&assignment.pages)
        }) {
            return Err("pagesAlreadyAssigned");
        }
        let table = self.owners.entry(assignment.document.clone()).or_default();
        for (id, pages) in &catalog.objects {
            if !pages.is_empty() && pages.is_subset(&assignment.pages) {
                table.insert(id.clone(), key.into());
                self.granted
                    .entry(key.into())
                    .or_default()
                    .insert(id.clone(), pages.clone());
            }
        }
        self.assignments.insert(key.into(), assignment);
        Ok(())
    }
    pub fn transition(&mut self, key: &str, event: Event) -> Result<(), &'static str> {
        let a = self.assignments.get_mut(key).ok_or("unknownAssignment")?;
        a.transition(event)?;
        if !a.active() {
            if let Some(rows) = self.owners.get_mut(&a.document) {
                rows.retain(|_, owner| owner != key);
            }
        }
        Ok(())
    }
    /// Gives assignment `key` paragraph ranges of stories that continue outside its pages.
    /// `rows` are (story, range and frames, the story's paragraph fingerprints now).
    pub fn keep_threads(&mut self, key: &str, rows: Vec<(String, Kept, Vec<String>)>) -> Result<(), &'static str> {
        let a = self.assignments.get(key).filter(|a| a.active()).ok_or("unknownAssignment")?;
        let (document, pages) = (a.document.clone(), a.pages.clone());
        for (story, range, paragraphs) in self.fit_kept(&document, rows)? {
            let thread = self.kept.entry(document.clone()).or_default().entry(story.clone()).or_default();
            thread.advance(paragraphs);
            thread.ranges.insert(key.to_owned(), range);
            self.granted.entry(key.to_owned()).or_default().insert(story, pages.clone());
        }
        Ok(())
    }
    /// The ranges `rows` take next to the active ranges of their stories (16-23: ranges never
    /// overlap). A paragraph that already belongs to another range stays there, so a new range
    /// gives up the paragraphs at its ends that another range holds; one inside it, or a shared
    /// frame, refuses. Ranges of ended assignments stay for their late changes but do not count.
    pub fn fit_kept(&self, document: &str, rows: Vec<(String, Kept, Vec<String>)>) -> Result<Vec<(String, Kept, Vec<String>)>, &'static str> {
        let active: BTreeSet<&String> = self.assignments.iter().filter(|(_, a)| a.active()).map(|(k, _)| k).collect();
        rows.into_iter()
            .map(|(story, mut range, paragraphs)| {
                let mut sections = range.sections();
                if sections.iter().any(|r| r.end > paragraphs.len() || r.start > r.end)
                    || sections.windows(2).any(|w| w[0].end > w[1].start) || range.frames.is_empty() {
                    return Err("invalidKeptRange");
                }
                if let Some(thread) = self.kept.get(document).and_then(|m| m.get(&story)) {
                    let mut occupied = Vec::new();
                    for (_, other) in thread.current(&paragraphs).into_iter().filter(|(k, _)| active.contains(k)) {
                        if other.frames.iter().any(|f| range.frames.contains(f)) {
                            return Err("keptThreadOverlap");
                        }
                        occupied.extend(other.sections());
                    }
                    occupied.sort_by_key(|r| r.start);
                    for part in &mut sections {
                        for r in &occupied {
                            if part.start < r.start && r.end < part.end {
                                return Err("keptThreadOverlap");
                            }
                            if r.contains(&part.start) {
                                part.start = r.end.min(part.end);
                            }
                            if r.start < part.end && part.end <= r.end {
                                part.end = r.start.max(part.start);
                            }
                        }
                    }
                }
                range.set_sections(sections);
                Ok((story, range, paragraphs))
            })
            .collect()
    }
    /// A reassigned assignment keeps the same story ranges under its new id.
    pub fn move_kept(&mut self, from: &str, to: &str) {
        let pages = self.assignments.get(to).map(|a| a.pages.clone()).unwrap_or_default();
        for (story, thread) in self.kept.values_mut().flat_map(|m| m.iter_mut()) {
            if let Some(range) = thread.ranges.get(from).cloned() {
                thread.ranges.insert(to.to_owned(), range);
                self.granted.entry(to.to_owned()).or_default().insert(story.clone(), pages.clone());
            }
        }
    }
    /// The active assignment of `person` that edits story `id` as a kept thread.
    pub fn kept_assignment(&self, document: &str, person: &str, id: &str) -> Option<&str> {
        self.kept.get(document)?.get(id)?.ranges.keys()
            .find(|k| self.assignments.get(*k).is_some_and(|a| a.person == person && a.active()))
            .map(String::as_str)
    }
    /// The story and the thread neighbours a kept-thread frame has in `person`'s working
    /// copy: only the assigned frames are linked, in thread order.
    pub fn kept_frame(&self, document: &str, person: &str, frame: &str) -> Option<(&str, Option<&str>, Option<&str>)> {
        for (story, thread) in self.kept.get(document)? {
            for (key, range) in &thread.ranges {
                if !self.assignments.get(key).is_some_and(|a| a.person == person && a.active()) {
                    continue;
                }
                if let Some(i) = range.frames.iter().position(|f| f == frame) {
                    let previous = i.checked_sub(1).map(|p| range.frames[p].as_str());
                    return Some((story, previous, range.frames.get(i + 1).map(String::as_str)));
                }
            }
        }
        None
    }
    pub fn visible(&self, person: &str, document: &str) -> BTreeSet<String> {
        self.assignments
            .values()
            .filter(|a| a.active() && a.person == person && a.document == document)
            .flat_map(|a| a.pages.iter().chain(&a.reference_pages).cloned())
            .collect()
    }
    pub fn locked(&self, key: &str, document: &str, id: &str, pages: &BTreeSet<String>) -> bool {
        self.assignments
            .get(key)
            .is_some_and(|a| a.phase == Phase::Locked)
            || self.locks.contains(&Lock::Assignment(key.into()))
            || self.locks.contains(&Lock::Object {
                document: document.into(),
                id: id.into(),
            })
            || pages.iter().any(|page| {
                self.locks.contains(&Lock::Page {
                    document: document.into(),
                    page: page.clone(),
                })
            })
    }
}
