use crate::{Credential, Hash, Part, Snapshot, Store, VersionKind};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Error, ErrorKind, Result},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

#[derive(Debug)]
pub enum WriteStatus {
    Saved(Hash),
    Deferred,
    EvictedAuto,
    Failed(Error),
}
struct Job {
    snapshot: Snapshot,
    key: Option<Credential>,
    follow: bool,
    reply: Sender<WriteStatus>,
    size: usize,
}
enum Command {
    Save(Job),
    Retry,
    Stop,
}
pub struct WriteQueue {
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}
impl WriteQueue {
    pub fn start(store: Store, byte_limit: usize) -> Result<Self> {
        Self::with_writer(byte_limit, move |s, k| store.save(s, k))
    }
    fn with_writer(
        byte_limit: usize,
        mut save: impl FnMut(&Snapshot, Option<&Credential>) -> Result<Hash> + Send + 'static,
    ) -> Result<Self> {
        let (commands, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("folio-history".into())
            .spawn(move || {
                let mut jobs = VecDeque::<Job>::new();
                let mut latest = BTreeMap::new();
                let mut blocked = false;
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Command::Save(mut job) => {
                            // Size accounting and automatic-save eviction run off the editor thread.
                            job.size = job
                                .snapshot
                                .parts
                                .iter()
                                .map(|(n, p)| {
                                    n.len()
                                        + match p {
                                            Part::Bytes(b) => b.len(),
                                            Part::Stored(_) => 64,
                                        }
                                })
                                .sum::<usize>()
                                .max(1);
                            if blocked {
                                let _ = job.reply.send(WriteStatus::Deferred);
                            }
                            jobs.push_back(job);
                        }
                        Command::Retry => blocked = false,
                        Command::Stop => break,
                    }
                    while !blocked && let Some(job) = jobs.front_mut() {
                        let doc = job.snapshot.meta.document.clone();
                        if job.follow
                            && let Some(h) = latest.get(&doc)
                        {
                            job.snapshot.parents = vec![Hash::clone(h)];
                        }
                        let status = match save(&job.snapshot, job.key.as_ref()) {
                            Ok(h) => {
                                latest.insert(doc, h.clone());
                                WriteStatus::Saved(h)
                            }
                            Err(e) if e.kind() == ErrorKind::StorageFull => {
                                let _ = job.reply.send(WriteStatus::Deferred);
                                blocked = true;
                                break;
                            }
                            Err(e) => WriteStatus::Failed(e),
                        };
                        let _ = job.reply.send(status);
                        jobs.pop_front();
                    }
                    let mut bytes = jobs.iter().fold(0usize, |n, j| n.saturating_add(j.size));
                    while bytes > byte_limit {
                        let Some(i) = jobs.iter().position(|j| {
                            j.snapshot.meta.kind == VersionKind::Auto
                                && j.snapshot.meta.name.is_empty()
                        }) else {
                            break;
                        };
                        let job = jobs.remove(i).unwrap();
                        bytes -= job.size;
                        let _ = job.reply.send(WriteStatus::EvictedAuto);
                    }
                }
                for job in jobs {
                    let _ = job.reply.send(WriteStatus::Failed(Error::other(
                        "저장 공간 부족으로 버전을 기록하기 전에 작업이 종료되었습니다.",
                    )));
                }
            })?;
        Ok(Self {
            commands,
            worker: Some(worker),
        })
    }
    /// When follow is true, successive jobs for this document extend the last successful
    /// queued version. Explicit parents are used on the first job and for branch saves.
    pub fn submit(
        &self,
        snapshot: Snapshot,
        key: Option<Credential>,
        follow: bool,
    ) -> Result<Receiver<WriteStatus>> {
        let (reply, rx) = mpsc::channel();
        self.commands
            .send(Command::Save(Job {
                snapshot,
                key,
                follow,
                reply,
                size: 0,
            }))
            .map_err(|_| Error::other("버전 저장 작업이 종료되었습니다."))?;
        Ok(rx)
    }
    pub fn retry(&self) -> Result<()> {
        self.commands
            .send(Command::Retry)
            .map_err(|_| Error::other("버전 저장 작업이 종료되었습니다."))
    }
}
impl Drop for WriteQueue {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Metadata;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    #[test]
    fn full_disk_evicts_only_oldest_auto_then_retries_in_order() {
        let full = Arc::new(AtomicBool::new(true));
        let state = full.clone();
        let q = WriteQueue::with_writer(2, move |s, _| {
            if state.load(Ordering::SeqCst) {
                Err(ErrorKind::StorageFull.into())
            } else {
                Ok(Hash::of(&[s.meta.utc_seconds as u8]))
            }
        })
        .unwrap();
        let job = |kind, time| Snapshot {
            parts: BTreeMap::new(),
            assets: BTreeMap::new(),
            fonts: vec![],
            parents: vec![],
            meta: Metadata {
                release: None,
                document: "d".into(),
                utc_seconds: time,
                offset_minutes: 0,
                authors: vec![],
                kind,
                name: String::new(),
                note: String::new(),
                changes: vec![],
            },
        };
        let a = q.submit(job(VersionKind::Auto, 1), None, true).unwrap();
        assert!(matches!(a.recv().unwrap(), WriteStatus::Deferred));
        let b = q.submit(job(VersionKind::Release, 2), None, true).unwrap();
        let c = q.submit(job(VersionKind::Auto, 3), None, true).unwrap();
        assert!(matches!(a.recv().unwrap(), WriteStatus::EvictedAuto));
        full.store(false, Ordering::SeqCst);
        q.retry().unwrap();
        for (r, n) in [(b, 2), (c, 3)] {
            assert!(matches!(r.recv().unwrap(), WriteStatus::Deferred));
            assert!(matches!(r.recv().unwrap(),WriteStatus::Saved(h) if h==Hash::of(&[n])));
        }
    }
}
