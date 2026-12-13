//! Optional measurement at the real Editor::apply boundary of the existing fixture scenarios.
use folio_edit::{Command, EditError, Editor as Engine, Outcome, xml::Index};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    ops::{Deref, DerefMut},
    path::PathBuf,
    sync::OnceLock,
};

pub struct Editor(Engine);
impl Deref for Editor {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.0
    }
}
impl DerefMut for Editor {
    fn deref_mut(&mut self) -> &mut Engine {
        &mut self.0
    }
}

fn destination() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("FOLIO_COMMAND_TRACE").map(PathBuf::from))
        .as_ref()
}

type Changes = BTreeMap<String, BTreeSet<String>>;
struct Element<'a> {
    tag: &'a str,
    attrs: BTreeMap<&'a str, &'a str>,
    children: Vec<String>,
    text: Vec<&'a str>,
}
fn elements(xml: &str) -> Option<BTreeMap<String, Element<'_>>> {
    let ix = Index::scan(xml).ok()?;
    let mut elements = BTreeMap::new();
    let mut keys: Vec<String> = Vec::new();
    let mut counts = BTreeMap::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        let tag = &xml[n.name.clone()];
        let count = counts.entry((n.parent, tag)).or_insert(0usize);
        *count += 1;
        let key = match ix.attr(xml, i, "Self") {
            Some(id) => format!("{tag}={id}"),
            None => format!(
                "{}/{tag}[{count}]",
                n.parent.map(|p| keys[p].as_str()).unwrap_or("")
            ),
        };
        let attrs = ix
            .attrs(xml, i)
            .into_iter()
            .map(|a| (&xml[a.name.0..a.name.1], &xml[a.value.0..a.value.1]))
            .collect();
        let mut text = Vec::new();
        let mut pos = n.open_end;
        for &child in ix.children(i) {
            let gap = &xml[pos..ix.nodes[child].start];
            if !gap.is_empty() {
                text.push(gap);
            }
            pos = ix.nodes[child].end;
        }
        if pos < n.close_start {
            text.push(&xml[pos..n.close_start]);
        }
        let element = Element {
            tag,
            attrs,
            text,
            children: Vec::new(),
        };
        if elements.insert(key.clone(), element).is_some() {
            return None;
        }
        if let Some(p) = n.parent {
            elements
                .get_mut(&keys[p])
                .unwrap()
                .children
                .push(key.clone());
        }
        keys.push(key);
    }
    Some(elements)
}
fn difference(before: Option<&str>, after: Option<&str>) -> Changes {
    let mut delta = Changes::new();
    if let (Some(a), Some(b)) = (
        elements(before.unwrap_or("")),
        elements(after.unwrap_or("")),
    ) {
        for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
            let old = a.get(key);
            let new = b.get(key);
            let row = old.or(new).unwrap();
            let mut attrs = BTreeSet::new();
            match (old, new) {
                (Some(x), Some(y)) => {
                    for attr in x.attrs.keys().chain(y.attrs.keys()) {
                        if x.attrs.get(attr) != y.attrs.get(attr) {
                            attrs.insert((*attr).to_owned());
                        }
                    }
                    if x.children != y.children {
                        attrs.insert("#children".into());
                    }
                    if x.text != y.text {
                        attrs.insert("#text".into());
                    }
                }
                _ => {
                    attrs.insert(if old.is_some() { "#remove" } else { "#add" }.into());
                    attrs.extend(row.attrs.keys().map(|s| (*s).to_owned()));
                }
            }
            if !attrs.is_empty() {
                delta.entry(row.tag.into()).or_default().extend(attrs);
            }
        }
    }
    if delta.is_empty() && before != after {
        delta.entry("*".into()).or_default().insert("#bytes".into());
    }
    delta
}

fn emit(op: &str, status: &str, parts: BTreeMap<String, Changes>) {
    let mut bytes = serde_json::to_vec(&json!({"op":op,"status":status,"parts":parts})).unwrap();
    bytes.push(b'\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(destination().unwrap())
        .unwrap()
        .write_all(&bytes)
        .unwrap();
}

#[test]
fn registered_examples() {
    let Ok(path) = std::env::var("FOLIO_COMMAND_EXAMPLES") else {
        return;
    };
    let wires: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let parts = super::read_zip(&super::oracle().join("fixtures/basic.idml"));
    for wire in wires {
        let name = wire["op"].as_str().unwrap();
        match serde_json::from_value::<Command>(wire.clone()) {
            Ok(command) => {
                let mut ed = Editor::new(parts.clone());
                if let Err(error) = ed.apply("registered example", &[command]) {
                    emit(
                        name,
                        &format!("기본 문서/{}: {}", error.code, error.message),
                        BTreeMap::new(),
                    );
                }
            }
            Err(error) => emit(name, &format!("시험 인수: {error}"), BTreeMap::new()),
        }
    }
}

fn measured_parts(
    before: &BTreeMap<String, String>,
    after: &Engine,
    out: &Outcome,
) -> BTreeMap<String, Changes> {
    out.parts
        .iter()
        .filter_map(|p| {
            let a = before.get(p).map(String::as_str);
            let b = after.part(p);
            (a != b).then(|| (p.clone(), difference(a, b)))
        })
        .collect()
}

impl Editor {
    pub fn new(parts: BTreeMap<String, String>) -> Self {
        Self(Engine::new(parts))
    }
    pub fn apply(&mut self, label: &str, commands: &[Command]) -> Result<Outcome, EditError> {
        if destination().is_none() {
            return self.0.apply(label, commands);
        }
        let original = self.0.clone();
        let mut before = original.parts();
        let mut preceding;
        let result = self.0.apply(label, commands);
        for (position, command) in commands.iter().enumerate() {
            let wire = serde_json::to_value(command).unwrap();
            let op = wire["op"].as_str().unwrap();
            if let Err(e) = &result {
                emit(op, &format!("batch/{}", e.code), BTreeMap::new());
                continue;
            }
            // Each prefix shares the real batch's Work, including IDs created by earlier commands.
            // The final prefix is the result already produced by the actual editor.
            if position + 1 == commands.len() {
                emit(
                    op,
                    "ok",
                    measured_parts(before, &self.0, result.as_ref().unwrap()),
                );
                continue;
            }
            let mut replay = original.clone();
            match replay.apply(label, &commands[..=position]) {
                Ok(out) => {
                    emit(op, "ok", measured_parts(before, &replay, &out));
                    preceding = replay;
                    before = preceding.parts();
                }
                Err(e) => {
                    emit(op, &format!("replay/{}", e.code), BTreeMap::new());
                    break;
                }
            }
        }
        result
    }
}
