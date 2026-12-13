//! IDML package → `folio_model::Document`.
//!
//! ```no_run
//! let doc = folio_idml::read_package(
//!     std::path::Path::new("document.idml"),
//!     Some(std::path::Path::new("result.json")),
//! )?;
//! # Ok::<(), folio_idml::Error>(())
//! ```
//!
//! The reader keeps IDML semantics (points, `ItemTransform`s, inner-coordinate paths) and
//! resolves styles fully: every paragraph and run carries final attributes. Anything not
//! modelled becomes an aggregated entry in `Document::warnings`. Input is never modified and
//! nothing outside the package and the reader's preview folder is opened.

#![cfg_attr(not(test), warn(clippy::unwrap_used))]

mod color;
mod document;
mod incremental;
pub mod grep;
mod grep_engine;
pub mod nested;
pub mod docprefs;
pub mod chapter;
pub mod script_labels;
pub mod editorial;
pub mod footnotes;
pub mod endnotes;
pub mod fitting;
pub mod toc;
pub mod hyperlinks;
pub mod conditions;
pub mod pdfcomments;
mod indexes;
mod traps;
mod clipping;
mod graphic_layers;
mod items;
mod mathml;
mod package;
mod par;
mod props;
pub mod saved;
mod strokes;
pub mod preflight;
mod styles;
pub mod style_identity;
pub mod style_values;
pub mod opentype;
pub mod listprops;
pub mod paragraph_decorations;
pub mod character_lines;
pub mod parcomp;
pub mod tabstops;
pub mod paragraph_options;
pub mod paragraph_columns;
pub mod optical_margin;
pub mod datamerge;
pub mod datamerge_expr;
mod tables;
mod text;
mod text_grep;
pub mod textpath;
mod warn;
mod xml;

pub use document::references::for_each_item;
pub use incremental::ReadBase;
pub use text::story_chars;

use document::{build, build_with_facts};
use folio_model::Document;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use std::sync::mpsc::SyncSender;
use warn::Warnings;

/// Why a package could not be read at all.
#[derive(Debug)]
pub enum Error {
    /// The file (or the reader's result.json) could not be read.
    Io(String),
    /// Not a usable IDML ZIP package (bad archive, missing designmap, wrong mimetype).
    Package(String),
    /// A package part is not well-formed XML.
    Xml(String),
    /// A part exceeds a safety limit.
    Limit(String),
    /// The reader's result.json is not valid JSON.
    ReaderResult(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) => write!(f, "I/O error: {m}"),
            Error::Package(m) => write!(f, "invalid IDML package: {m}"),
            Error::Xml(m) => write!(f, "invalid XML: {m}"),
            Error::Limit(m) => write!(f, "limit exceeded: {m}"),
            Error::ReaderResult(m) => write!(f, "invalid reader result: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// Reads an IDML package; `reader_result` is the INDD reader's `result.json` (graphic
/// previews and reader warnings), whose preview files must sit next to it.
pub fn read_package(idml: &Path, reader_result: Option<&Path>) -> Result<Document, Error> {
    let data = match reader_result {
        Some(rp) => ReaderData::from_result(rp)?,
        None => ReaderData::default(),
    };
    read_package_with(idml, data)
}

/// A placed file's location to use instead of the package's `LinkResourceURI` (a `.folio`
/// resolves its project references on this machine). `stamp`, when set, replaces the
/// recorded size and time the link panel compares with the file: a `.folio` decides
/// sameness by content hash and states the outcome this way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkOverride {
    pub uri: String,
    pub stamp: Option<(Option<u64>, Option<f64>)>,
}

/// What comes with a package from outside it: the INDD reader's output, or what a `.folio`'s
/// manifest resolves on this machine.
#[derive(Clone, Debug, Default)]
pub struct ReaderData {
    /// The reader that wrote the package (`result.json` `parser`).
    pub parser: Option<String>,
    /// Graphic `Self` → preview file (absolute).
    pub previews: HashMap<String, String>,
    /// The saved composition sidecar (`folio-saved-lines`) as JSON.
    pub saved_lines: Option<serde_json::Value>,
    /// `Link` `Self` → where the file is on this machine.
    pub links: HashMap<String, LinkOverride>,
    /// Graphic `Self` → its embedded file, extracted (`.folio` assets).
    pub embedded: HashMap<String, std::path::PathBuf>,
    /// Reader warnings to carry into the document.
    pub warnings: Vec<String>,
}

impl ReaderData {
    /// The INDD reader's `result.json` and the files next to it.
    pub fn from_result(rp: &Path) -> Result<ReaderData, Error> {
        let text = std::fs::read_to_string(rp).map_err(|e| Error::Io(format!("{}: {e}", rp.display())))?;
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| Error::ReaderResult(format!("{}: {e}", rp.display())))?;
        let dir = rp.parent().unwrap_or(Path::new("."));
        let mut w = Warnings::default();
        let previews = items::load_previews(&json, dir, &mut w);
        let saved_lines = saved::load_value(&json, dir, &mut w);
        let mut warnings = w.into_strings();
        for m in json.get("warnings").and_then(|v| v.as_array()).into_iter().flatten() {
            if let Some(s) = m.as_str() {
                warnings.push(format!("reader: {s}"));
            }
        }
        Ok(ReaderData {
            parser: json.get("parser").and_then(|p| p.as_str()).map(str::to_owned),
            previews,
            saved_lines,
            links: HashMap::new(),
            embedded: HashMap::new(),
            warnings,
        })
    }
}

/// Reads an IDML package (or a `.folio`, which holds one) with data from outside it.
pub fn read_package_with(idml: &Path, data: ReaderData) -> Result<Document, Error> {
    let bytes = std::fs::read(idml).map_err(|e| Error::Io(format!("{}: {e}", idml.display())))?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let path = idml.to_path_buf();
    // The reading thread hands the document over first and frees its parse trees (≈10⁵
    // small allocations) afterwards, off the caller's time. A panic there becomes an error.
    let spawned = std::thread::Builder::new()
        .name("folio-idml".into())
        .spawn(move || read_and_send(bytes, &path, &data, &tx));
    match spawned {
        Ok(_) => rx.recv().unwrap_or_else(|_| Err(Error::Package("reader thread stopped unexpectedly".into()))),
        Err(e) => Err(Error::Io(format!("cannot start reader thread: {e}"))),
    }
}

/// Package data for an editable session. Preserve every editable part while sharing the
/// initial model read with the incremental reader.
pub struct EditablePackage {
    pub document: Document,
    pub parts: BTreeMap<String, String>,
    pub base: Option<ReadBase>,
}

pub fn read_editable_package(idml: &Path, edit_path: &Path, data: &ReaderData, incremental: bool) -> Result<EditablePackage, Error> {
    let bytes = std::fs::read(idml).map_err(|e| Error::Io(format!("{}: {e}", idml.display())))?;
    let texts = package::decompress(&bytes)?;
    let (document, facts) = {
        let pkg = package::parse(&texts)?;
        build_with_facts(&pkg, idml, bytes.len() as u64, data)?
    };
    let (parts, same_parts) = texts.into_editor_parts(&bytes)?;
    let base = if !incremental {
        None
    } else if same_parts {
        let mut for_edit = document.clone();
        for_edit.source.path = std::path::absolute(edit_path).unwrap_or_else(|_| edit_path.to_path_buf()).to_string_lossy().into_owned();
        for_edit.source.bytes = parts.values().map(|text| text.len() as u64).sum();
        Some(ReadBase::from_document(for_edit, facts, edit_path, data))
    } else {
        Some(ReadBase::read(&parts, edit_path, data)?)
    };
    Ok(EditablePackage { document, parts, base })
}

/// All parts the editor preserves, excluding the private `.folio` data.
pub fn read_editor_parts(file: &Path) -> Result<BTreeMap<String, String>, Error> {
    let file = std::fs::File::open(file).map_err(|e| Error::Io(format!("{}: {e}", file.display())))?;
    package::read_editor_parts(std::io::BufReader::new(file))
}

/// Reads a package whose parts are in memory (an editor's), by path; `idml` names the
/// document (its folder is where relative things are looked for).
pub fn read_parts(parts: &BTreeMap<String, String>, idml: &Path, data: &ReaderData) -> Result<Document, Error> {
    let texts = package::from_parts(parts)?;
    let bytes = parts.values().map(|t| t.len() as u64).sum();
    let pkg = package::parse(&texts)?;
    build(&pkg, idml, bytes, data)
}

fn read_and_send(bytes: Vec<u8>, idml: &Path, data: &ReaderData, tx: &SyncSender<Result<Document, Error>>) {
    let texts = match package::decompress(&bytes) {
        Ok(t) => t,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    let byte_len = bytes.len() as u64;
    drop(bytes);
    let pkg = match package::parse(&texts) {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    let _ = tx.send(build(&pkg, idml, byte_len, data));
    // `pkg` and `texts` are dropped here, after the caller has its document.
}


pub mod numbering;

pub mod anchored;
pub mod style_shortcut;
pub mod inks;
pub mod default_resources;
