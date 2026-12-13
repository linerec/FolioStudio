//! File ▸ Package: one folder a print house can work from, like InDesign's Package.
//!
//! ```text
//! <name>/
//!   <document>.indd       byte copy of the source (the source is only read)
//!   Links/                every found link original; same names, collisions get " (2)"
//!   Document fonts/       the font files the text uses, by InDesign's copy rules
//!   <document>.pdf        PDF/X-4, PDF/X-1a or PDF/X-3 of the export settings (optional; made by the caller's PDF writer)
//!   Instructions.txt      report for the print-house operator (Korean)
//!   package-report.json   the same facts, machine-readable
//! ```
//!
//! [`plan`] owns every decision — which files, under which names, which fonts and why not —
//! and [`run`] carries it out: it copies into a temporary sibling folder (bounded parallel
//! copies, largest first; the PDF is written at the same time), writes both reports from one
//! set of facts, and renames the folder into place without ever replacing an existing one.
//! A failed or cancelled package leaves nothing under the chosen name and removes its
//! temporary folder.

#![cfg_attr(not(test), warn(clippy::unwrap_used))]

mod copy_jobs;
pub mod fonts;
pub mod fsops;
pub mod names;
mod planning;
pub mod protect;
mod report;
pub mod time;

pub use planning::{FileCopy, FontFile, FontRow, LinkFile, LinkRow, PlacedFont, Plan, plan};

use copy_jobs::{CopyJobs, CopyResults};
use folio_links::LinkReport;
use folio_model::Document;
use folio_model::layout::DocumentLayout;
use folio_text::FontStore;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const LINKS_DIR: &str = "Links";
pub const FONTS_DIR: &str = "Document fonts";
pub const INSTRUCTIONS: &str = "Instructions.txt";
pub const REPORT_JSON: &str = "package-report.json";

/// The plates of the document (from the separations' ink list).
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InkFacts {
    pub plates: Vec<Plate>,
    /// Spot inks the Ink Manager converts to process.
    pub converted: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plate {
    pub name: String,
    pub spot: bool,
    pub ink_type: String,
    /// Document page indexes that use the plate.
    pub pages: Vec<usize>,
    /// Spot swatches printing on this plate through an alias.
    pub aliases: Vec<String>,
}

/// A colour profile of the document and whether this computer has it.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: Option<String>,
    pub file: Option<PathBuf>,
    /// used | display | notNamed | missing | unusable: …
    pub status: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProfileFacts {
    pub cmyk: Option<Profile>,
    pub rgb: Option<Profile>,
}

/// What the package is made from. Facts are read, never recomputed here: links from the
/// [`LinkReport`], effective resolution from the preflight report, pages from `locations`.
pub struct Inputs<'a> {
    pub doc: &'a Document,
    pub layout: &'a DocumentLayout,
    pub fonts: &'a FontStore,
    pub links: &'a LinkReport,
    pub preflight: &'a folio_preflight::Report,
    /// Item id → page and bounds (`folio_preflight::locate`).
    pub locations: &'a HashMap<String, folio_preflight::Location>,
    /// The document file that was opened (INDD / IDML).
    pub source: &'a Path,
    pub inks: InkFacts,
    pub profiles: ProfileFacts,
}

impl Inputs<'_> {
    fn source_bytes(&self) -> Result<u64, Error> {
        std::fs::metadata(self.source)
            .map(|meta| meta.len())
            .map_err(|e| Error::new("source", format!("원본 문서를 읽을 수 없습니다: {}: {e}", self.source.display())))
    }
}

/// How files are copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CopyMethod {
    /// The OS copy call (`CopyFileExW`). The document copy is hashed afterwards.
    #[default]
    Os,
    /// Large-buffer reads and writes, every file hashed on the way (SHA-256 manifest).
    Stream,
}

/// Printing instructions for the report (InDesign's "Printing Instructions").
#[derive(Clone, Debug, Default, Serialize)]
pub struct Instructions {
    pub contact: String,
    pub company: String,
    pub phone: String,
    pub email: String,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub links: bool,
    pub fonts: bool,
    pub pdf: bool,
    /// Also copy non-Adobe CJK fonts (InDesign never does; licences often forbid it).
    pub cjk_fonts: bool,
    /// Parallel copies.
    pub jobs: usize,
    pub copy: CopyMethod,
    /// Roots whose folders may not receive a package (see [`protect`]).
    pub protected_roots: Vec<PathBuf>,
    pub instructions: Instructions,
    pub app_version: String,
    pub engine_version: String,
    /// The window's UTC offset, for the report's date.
    pub utc_offset_minutes: Option<i32>,
    /// Fixed creation time for reports that belong to an immutable release.
    pub release_time: Option<i64>,
    /// PDF settings as chosen (for the report).
    pub pdf_settings: Option<Value>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            links: true,
            fonts: true,
            pdf: false,
            cjk_fonts: false,
            jobs: 4,
            copy: CopyMethod::Os,
            protected_roots: protect::default_protected_roots(),
            instructions: Instructions::default(),
            app_version: String::new(),
            engine_version: String::new(),
            utc_offset_minutes: None,
            release_time: None,
            pdf_settings: None,
        }
    }
}

/// Effective resolution below which images are listed (preflight's warning threshold).
pub const LOW_PPI: f64 = 300.0;

/// A package that could not be made. `code`: exists, protected, noParent, space, cancelled,
/// source, io.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub message_id: Option<&'static str>,
    pub message_args: Value,
    /// `exists`: a free folder name next to the requested one.
    pub suggestion: Option<String>,
    /// A temporary folder that could not be removed.
    pub leftover: Option<PathBuf>,
}

impl Error {
    fn new(code: &'static str, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), message_id: None, message_args: serde_json::json!({}), suggestion: None, leftover: None }
    }

    fn localized(mut self, id: &'static str, args: Value) -> Self {
        self.message_id = Some(id);
        self.message_args = args;
        self
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Document page index → page name.
pub fn page_names(doc: &Document) -> HashMap<usize, String> {
    doc.spreads.iter().flat_map(|s| s.pages.iter()).map(|p| (p.index, p.name.clone())).collect()
}

/// A PDF made into the package by the caller.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfOutcome {
    pub bytes: u64,
    pub pages: usize,
    pub ms: f64,
    pub standard: String,
    /// InDesign's preset of the same settings, e.g. "[PDF/X-1a:2001]".
    pub preset: String,
    pub output_intent: String,
    pub fonts_embedded: usize,
    /// "Family Style → substitute" of fonts drawn with a substitute.
    pub fonts_substituted: Vec<String>,
    pub warnings: Vec<PdfWarning>,
    /// Transparency flattening (PDF/X-1a, PDF/X-3): pages flattened and resolutions.
    pub flatten: Option<PdfFlatten>,
}

/// What the flattener did to the package's PDF.
#[derive(Clone, Debug, Default, Serialize)]
pub struct PdfFlatten {
    pub pages: usize,
    pub line_art_ppi: f64,
    pub smooth_ppi: f64,
    /// Placed PDFs flattened from their low-resolution preview.
    pub preview_graphics: usize,
}

/// A warning of the PDF writer: `kind` font, link, image, colour, effect, text, document
/// (what reading the document could not model).
#[derive(Clone, Debug, Default, Serialize)]
pub struct PdfWarning {
    pub kind: String,
    pub message: String,
}

/// Writes the PDF to the given path (inside the temporary folder).
pub type PdfMaker<'a> = &'a (dyn Fn(&Path) -> Result<PdfOutcome, String> + Sync);

/// Progress of [`run`]: bytes and files copied, and the PDF's state.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// copy | pdf | report | finish
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
    pub files: usize,
    pub files_total: usize,
    /// running | done | failed; absent without a PDF.
    pub pdf: Option<&'static str>,
}

/// A copy that failed because its source could not be read (the package is still made and
/// the report lists it).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub dest: String,
    pub source: PathBuf,
    pub error: String,
}

/// One file written into the package.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    pub path: String,
    pub bytes: u64,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timings {
    pub plan_ms: f64,
    pub copy_ms: f64,
    pub pdf_ms: f64,
    pub report_ms: f64,
    pub finish_ms: f64,
    pub total_ms: f64,
    /// Copy throughput, MB/s.
    pub mb_per_s: f64,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub dir: PathBuf,
    pub files: Vec<Written>,
    pub bytes: u64,
    pub failures: Vec<Failure>,
    pub pdf: Option<Result<PdfOutcome, String>>,
    pub document_sha256: Option<String>,
    pub timings: Timings,
    /// The JSON report as written.
    pub report: Value,
}

/// A free folder name next to `dest`: "<name> 2", "<name> 3", …
pub fn suggest_name(dest: &Path) -> Option<String> {
    let parent = dest.parent()?;
    let name = file_name(dest);
    (2..1000).map(|n| format!("{name} {n}")).find(|c| std::fs::symlink_metadata(parent.join(c)).is_err())
}

/// Checks a destination before anything is written: it must not exist, its folder must,
/// and it must not be inside a guarded folder ([`protect::check`]).
pub fn check_destination(dest: &Path, inp: &Inputs, opts: &Options) -> Result<(), Error> {
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).ok_or_else(|| Error::new("noParent", "패키지 폴더 위치가 올바르지 않습니다").localized("package.destination.invalid", serde_json::json!({})))?;
    if dest.file_name().is_none_or(|n| n.to_string_lossy().trim().is_empty()) {
        return Err(Error::new("noParent", "패키지 폴더 이름이 없습니다").localized("package.destination.unnamed", serde_json::json!({})));
    }
    if !parent.is_dir() {
        return Err(Error::new("noParent", format!("저장할 폴더가 없습니다: {}", parent.display())).localized("package.destination.missingParent", serde_json::json!({"path": parent.display().to_string()})));
    }
    if std::fs::symlink_metadata(dest).is_ok() {
        let mut e = Error::new("exists", format!("같은 이름의 폴더(또는 파일)가 이미 있습니다: {}. 다른 이름을 입력하세요.", dest.display())).localized("package.destination.exists", serde_json::json!({"path": dest.display().to_string()}));
        e.suggestion = suggest_name(dest);
        return Err(e);
    }
    match protect::check(dest, inp.source, &inp.links.search.roots, &opts.protected_roots) {
        Ok(_) => Ok(()),
        Err(protect::Refusal::SourceDocument(p)) => Err(Error::new("source", format!("원본 문서 파일({})에는 쓸 수 없습니다. 다른 위치를 고르세요.", p.display())).localized("package.destination.source", serde_json::json!({"path": p.display().to_string()}))),
        Err(protect::Refusal::Protected { root }) => {
            Err(Error::new("protected", format!("보호된 위치({}) 안에는 패키지를 만들 수 없습니다(설정에서 지정한 보호 폴더). 다른 위치를 고르세요.", root.display())).localized("package.destination.protected", serde_json::json!({"path": root.display().to_string()})))
        }
    }
}

/// Warnings for a destination that is allowed: inside the source document's folder or a
/// link search folder that lies in a Synology Drive sync folder ([`protect::Caution`]).
pub fn destination_cautions(dest: &Path, inp: &Inputs, opts: &Options) -> Vec<String> {
    protect::check(dest, inp.source, &inp.links.search.roots, &opts.protected_roots)
        .unwrap_or_default()
        .into_iter()
        .map(|c| {
            format!(
                "원본이 있는 폴더({}) 안입니다. 이 폴더는 Synology Drive 동기화 폴더({}) 안이라 패키지 전체가 NAS로 동기화되고 원본과 사본이 섞일 수 있습니다.",
                c.guarded.display(),
                c.sync_root.display()
            )
        })
        .collect()
}

/// Removes the temporary folder if the run panics or returns early.
struct StagingGuard(Option<PathBuf>);

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Makes the package at `dest` (which must not exist). See the crate documentation.
pub fn run(
    plan: &Plan,
    inp: &Inputs,
    opts: &Options,
    dest: &Path,
    pdf: Option<PdfMaker>,
    progress: &(dyn Fn(&Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<Outcome, Error> {
    let started = Instant::now();
    check_destination(dest, inp, opts)?;
    let parent = dest.parent().unwrap_or(Path::new("."));
    const MARGIN: u64 = 64 << 20;
    if let Some(avail) = fsops::free_space(parent)
        && avail < plan.bytes + MARGIN
    {
        return Err(Error::new(
            "space",
            format!("디스크 공간이 부족합니다: 필요 약 {:.0} MB, 남은 공간 {:.0} MB", (plan.bytes + MARGIN) as f64 / 1e6, avail as f64 / 1e6),
        ));
    }
    let staging = fsops::create_staging(dest).map_err(|e| Error::new("io", format!("임시 폴더를 만들 수 없습니다: {e}")))?;
    let mut guard = StagingGuard(Some(staging.clone()));
    let built = build(plan, inp, opts, dest, &staging, pdf, progress, cancel);
    let result = built.and_then(|mut out| {
        let t = Instant::now();
        progress(&Progress { stage: "finish", done: plan.bytes, total: plan.bytes, files: out.files.len(), files_total: out.files.len(), pdf: None });
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::new("cancelled", "취소했습니다"));
        }
        fsops::rename_no_replace(&staging, dest).map_err(|e| {
            if fsops::is_exists(&e) || std::fs::symlink_metadata(dest).is_ok() {
                let mut err = Error::new("exists", format!("같은 이름의 폴더가 그사이 생겼습니다: {}. 다른 이름을 입력하세요.", dest.display()));
                err.suggestion = suggest_name(dest);
                err
            } else {
                Error::new("io", format!("패키지 폴더 이름을 바꿀 수 없습니다: {e}"))
            }
        })?;
        out.timings.finish_ms = t.elapsed().as_secs_f64() * 1000.0;
        out.timings.total_ms = started.elapsed().as_secs_f64() * 1000.0 + plan.ms;
        Ok(out)
    });
    match result {
        Ok(out) => {
            guard.0 = None;
            Ok(out)
        }
        Err(mut e) => {
            guard.0 = None;
            if std::fs::remove_dir_all(&staging).is_err() && staging.exists() {
                e.leftover = Some(staging.clone());
                e.message = format!("{} (임시 폴더를 지우지 못했습니다: {})", e.message, staging.display());
            }
            Err(e)
        }
    }
}

// This internal phase keeps the public run inputs plus its separate staging path.
#[allow(clippy::too_many_arguments)]
fn build(
    plan: &Plan,
    inp: &Inputs,
    opts: &Options,
    dest: &Path,
    staging: &Path,
    pdf: Option<PdfMaker>,
    progress: &(dyn Fn(&Progress) + Sync),
    cancel: &AtomicBool,
) -> Result<Outcome, Error> {
    let io = |what: &str, e: std::io::Error| Error::new("io", format!("{what}: {e}"));
    if !plan.links.is_empty() {
        std::fs::create_dir(staging.join(LINKS_DIR)).map_err(|e| io("Links 폴더를 만들 수 없습니다", e))?;
    }
    if !plan.fonts.is_empty() {
        std::fs::create_dir(staging.join(FONTS_DIR)).map_err(|e| io("Document fonts 폴더를 만들 수 없습니다", e))?;
    }
    let jobs = CopyJobs::new(plan);
    let workers = opts.jobs.clamp(1, 16).min(jobs.len().max(1));
    let total = plan.bytes;
    let files_total = jobs.len();
    let copy_started = Instant::now();
    let mut copy_ms: Option<f64> = None;
    let pdf_path = staging.join(&plan.pdf_name);
    let mut pdf_result: Option<(Result<PdfOutcome, String>, f64)> = None;

    std::thread::scope(|s| {
        let pdf_handle = pdf.filter(|_| opts.pdf).map(|make| {
            let pdf_path = &pdf_path;
            s.spawn(move || {
                let t = Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(pdf_path))).unwrap_or_else(|_| Err("PDF 작성 중 엔진 오류".into()));
                (r, t.elapsed().as_secs_f64() * 1000.0)
            })
        });
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        for _ in 0..workers {
            let tx = tx.clone();
            let jobs = &jobs;
            let copy = opts.copy;
            s.spawn(move || {
                jobs.work(staging, copy);
                let _ = tx.send(());
            });
        }
        drop(tx);
        // the window hears about progress about ten times a second
        let mut running = workers;
        let mut pdf_state = pdf_handle.as_ref().map(|_| "running");
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => running -= 1,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => running = 0,
            }
            if cancel.load(Ordering::Relaxed) {
                jobs.stop.store(true, Ordering::Relaxed);
            }
            if running == 0 && copy_ms.is_none() {
                copy_ms = Some(copy_started.elapsed().as_secs_f64() * 1000.0);
            }
            if let Some(h) = &pdf_handle
                && h.is_finished()
                && pdf_state == Some("running")
            {
                pdf_state = Some("done");
            }
            let stage = if running > 0 { "copy" } else { "pdf" };
            progress(&Progress { stage, done: jobs.done.load(Ordering::Relaxed), total, files: jobs.finished.load(Ordering::Relaxed), files_total, pdf: pdf_state });
            if running == 0 && pdf_handle.as_ref().is_none_or(|h| h.is_finished()) {
                break;
            }
        }
        if let Some(h) = pdf_handle {
            pdf_result = Some(h.join().unwrap_or_else(|_| (Err("PDF 작성 중 엔진 오류".into()), 0.0)));
        }
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::new("cancelled", "취소했습니다"));
    }
    let CopyResults { mut written, failures, document_sha256, copied_links, copied_fonts } = jobs.collect()?;
    let (pdf_outcome, pdf_ms) = match pdf_result {
        Some((r, ms)) => (Some(r), ms),
        None => (None, 0.0),
    };
    if let Some(Ok(p)) = &pdf_outcome {
        written.push(Written { path: plan.pdf_name.clone(), bytes: p.bytes, sha256: None });
    } else if pdf_path.exists() {
        let _ = std::fs::remove_file(&pdf_path);
    }

    // reports, from one set of facts
    progress(&Progress { stage: "report", done: total, total, files: files_total, files_total, pdf: None });
    let t = Instant::now();
    let copied_bytes: u64 = written.iter().map(|w| w.bytes).sum();
    let copy_ms = copy_ms.unwrap_or_default();
    let mut timings = Timings {
        plan_ms: plan.ms,
        copy_ms,
        pdf_ms,
        mb_per_s: if copy_ms > 0.0 { (copied_bytes as f64 / 1e6) / (copy_ms / 1000.0) } else { 0.0 },
        ..Default::default()
    };
    let facts = report::Facts {
        plan,
        inp,
        opts,
        dest,
        written: &written,
        failures: &failures,
        copied_links: &copied_links,
        copied_fonts: &copied_fonts,
        pdf: pdf_outcome.as_ref(),
        document_sha256: document_sha256.as_deref(),
        created: opts.release_time.map_or_else(|| time::now(opts.utc_offset_minutes), |s| time::stamp(s, opts.utc_offset_minutes)),
        timings: &timings,
    };
    let mut json = report::json(&facts);
    if opts.release_time.is_some() {
        report::release(&mut json, inp.source.parent().unwrap_or(Path::new(".")));
    }
    let text = report::text(&json);
    let json_bytes = serde_json::to_vec_pretty(&json).map_err(|e| Error::new("io", e.to_string()))?;
    std::fs::write(staging.join(REPORT_JSON), &json_bytes).map_err(|e| io("보고서를 쓸 수 없습니다", e))?;
    let text_bytes = report::text_file_bytes(&text);
    std::fs::write(staging.join(INSTRUCTIONS), &text_bytes).map_err(|e| io("보고서를 쓸 수 없습니다", e))?;
    written.push(Written { path: REPORT_JSON.into(), bytes: json_bytes.len() as u64, sha256: None });
    written.push(Written { path: INSTRUCTIONS.into(), bytes: text_bytes.len() as u64, sha256: None });
    timings.report_ms = t.elapsed().as_secs_f64() * 1000.0;
    let bytes = written.iter().map(|w| w.bytes).sum();
    Ok(Outcome { dir: dest.to_path_buf(), files: written, bytes, failures, pdf: pdf_outcome, document_sha256, timings, report: json })
}

#[cfg(test)]
mod tests;
