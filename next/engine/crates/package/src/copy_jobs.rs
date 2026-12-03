//! Parallel file copies for a package and their results in planned copy order.

use super::{CopyMethod, Error, Failure, FileCopy, Plan, Written, fsops};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

enum Kind {
    Document,
    Link(usize),
    Font(usize),
}

struct Job<'p> {
    kind: Kind,
    copy: &'p FileCopy,
}

#[derive(Default)]
struct Copied {
    bytes: u64,
    sha256: Option<String>,
    failure: Option<String>,
}

pub(super) struct CopyJobs<'p> {
    plan: &'p Plan,
    jobs: Vec<Job<'p>>,
    results: Vec<Mutex<Option<Copied>>>,
    fatal: Mutex<Option<String>>,
    next: AtomicUsize,
    pub(super) done: AtomicU64,
    pub(super) finished: AtomicUsize,
    pub(super) stop: AtomicBool,
}

pub(super) struct CopyResults {
    pub(super) written: Vec<Written>,
    pub(super) failures: Vec<Failure>,
    pub(super) document_sha256: Option<String>,
    pub(super) copied_links: Vec<bool>,
    pub(super) copied_fonts: Vec<bool>,
}

impl<'p> CopyJobs<'p> {
    pub(super) fn new(plan: &'p Plan) -> Self {
        let mut jobs: Vec<Job> = Vec::with_capacity(1 + plan.links.len() + plan.fonts.len());
        jobs.push(Job { kind: Kind::Document, copy: &plan.document });
        jobs.extend(plan.links.iter().enumerate().map(|(i, l)| Job { kind: Kind::Link(i), copy: &l.copy }));
        jobs.extend(plan.fonts.iter().enumerate().map(|(i, f)| Job { kind: Kind::Font(i), copy: &f.copy }));
        // largest first: the parallel copies finish together
        jobs.sort_by_key(|j| std::cmp::Reverse(j.copy.bytes));
        let results: Vec<Mutex<Option<Copied>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
        Self {
            plan,
            jobs,
            results,
            fatal: Mutex::new(None),
            next: AtomicUsize::new(0),
            done: AtomicU64::new(0),
            finished: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.jobs.len()
    }

    pub(super) fn work(&self, staging: &Path, copy: CopyMethod) {
        fsops::lower_thread_priority();
        let mut buf: Vec<u8> = Vec::new();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = self.jobs.get(i) else { break };
            let dst = staging.join(&job.copy.dest);
            // the document is always hashed; with stream copies every file is
            let hash = matches!(job.kind, Kind::Document);
            match copy_one(job, &dst, copy, hash, &mut buf, &self.done, &self.stop) {
                Ok(c) => {
                    if c.failure.is_some() && matches!(job.kind, Kind::Document) {
                        *self.fatal.lock().expect("the fatal-error slot is only assigned while locked") = Some(format!("원본 문서를 복사할 수 없습니다: {}", c.failure.as_deref().unwrap_or("")));
                        self.stop.store(true, Ordering::Relaxed);
                    }
                    *self.results[i].lock().expect("each worker only assigns its own result slot") = Some(c);
                }
                Err(e) => {
                    if !fsops::is_cancelled(&e) {
                        let mut f = self.fatal.lock().expect("the fatal-error slot is only assigned while locked");
                        if f.is_none() {
                            *f = Some(e.to_string());
                        }
                    }
                    self.stop.store(true, Ordering::Relaxed);
                }
            }
            self.finished.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn collect(self) -> Result<CopyResults, Error> {
        if let Some(msg) = self.fatal.into_inner().expect("all workers finished without panicking while holding the fatal-error slot") {
            return Err(Error::new("io", msg));
        }

        // gather what was written
        let mut written: Vec<Written> = Vec::new();
        let mut failures: Vec<Failure> = Vec::new();
        let mut document_sha256 = None;
        let mut copied_links = vec![false; self.plan.links.len()];
        let mut copied_fonts = vec![false; self.plan.fonts.len()];
        for (job, r) in self.jobs.iter().zip(self.results) {
            let Some(c) = r.into_inner().expect("all workers finished without panicking while holding a result slot") else {
                return Err(Error::new("io", format!("{} 를 복사하지 못했습니다", job.copy.dest)));
            };
            if let Some(err) = c.failure {
                failures.push(Failure { dest: job.copy.dest.clone(), source: job.copy.source.clone(), error: err });
                continue;
            }
            match job.kind {
                Kind::Document => document_sha256 = c.sha256.clone(),
                Kind::Link(i) => copied_links[i] = true,
                Kind::Font(i) => copied_fonts[i] = true,
            }
            written.push(Written { path: job.copy.dest.clone(), bytes: c.bytes, sha256: c.sha256 });
        }
        written.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(CopyResults { written, failures, document_sha256, copied_links, copied_fonts })
    }
}

fn source_stamp(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()))
}

/// Copies one file and checks it: the destination has the source's size, and the source did
/// not change while it was copied (else one retry). `Err` = stop the package (destination
/// trouble or cancel); `Ok` with `failure` = the source could not be read.
fn copy_one(job: &Job, dst: &Path, method: CopyMethod, hash: bool, buf: &mut Vec<u8>, done: &AtomicU64, stop: &AtomicBool) -> Result<Copied, std::io::Error> {
    let src = &job.copy.source;
    for attempt in 0..2 {
        let before = source_stamp(src);
        if let Err(e) = std::fs::File::open(src) {
            return Ok(Copied { failure: Some(format!("원본을 열 수 없음: {e}")), ..Default::default() });
        }
        let r = match method {
            CopyMethod::Os => fsops::copy_os(src, dst, done, stop).map(|n| (n, None)),
            CopyMethod::Stream => {
                if buf.is_empty() {
                    buf.resize(fsops::STREAM_BUFFER, 0);
                }
                fsops::copy_stream(src, dst, buf, done, stop).map(|(n, h)| (n, Some(h)))
            }
        };
        let (n, mut sha) = match r {
            Ok(v) => v,
            Err(e) if fsops::is_cancelled(&e) => return Err(e),
            Err(e) => {
                // the source went away or became unreadable: list it; anything else is ours
                if std::fs::File::open(src).is_err() {
                    let _ = std::fs::remove_file(dst);
                    return Ok(Copied { failure: Some(format!("원본을 읽는 중 오류: {e}")), ..Default::default() });
                }
                return Err(std::io::Error::new(e.kind(), format!("{} 복사 실패: {e}", job.copy.dest)));
            }
        };
        let after = source_stamp(src);
        let written = std::fs::metadata(dst)?.len();
        if before == after && after.is_some_and(|a| a.0 == n) && written == n {
            fsops::make_writable(dst);
            if hash && sha.is_none() {
                sha = Some(fsops::sha256_file(dst, buf_or_alloc(buf), stop)?);
            }
            return Ok(Copied { bytes: n, sha256: sha, failure: None });
        }
        // changed while copying (or a short copy): drop it and try once more
        done.fetch_sub(n, Ordering::Relaxed);
        let _ = std::fs::remove_file(dst);
        if attempt == 1 {
            return Ok(Copied { failure: Some("복사하는 동안 원본이 바뀌었거나 크기가 맞지 않음".into()), ..Default::default() });
        }
    }
    // Both attempts return on success, error, or the final source-change check.
    unreachable!()
}

fn buf_or_alloc(buf: &mut Vec<u8>) -> &mut [u8] {
    if buf.is_empty() {
        buf.resize(fsops::STREAM_BUFFER, 0);
    }
    buf
}
