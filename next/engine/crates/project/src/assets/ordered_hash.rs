use super::{Files, Rows};
use crate::hash::sha256_reader_with_buffer;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Mutex, atomic::AtomicBool};

type FileHash = io::Result<(String, u64)>;
const MIB: u64 = 1024 * 1024;

// Keep path selection and named locations in the normal inventory walk. Use this
// batch only when every row has a verified local path, in the same row order.
pub(super) fn local<'a>(
    rows: &Rows,
    files: &'a Files,
    workers: usize,
    flag: &'a AtomicBool,
) -> Option<impl Iterator<Item = FileHash> + 'a + use<'a>> {
    if workers < 2 || rows.len() < 2 {
        return None;
    }
    let mut paths = Vec::new();
    paths.try_reserve_exact(rows.len()).ok()?;
    let mut large_files = 0;
    let mut all_medium = true;
    let mut medium_bytes = 0u64;
    for row in rows.values() {
        if row.uses.iter().any(|usage| usage.named) {
            return None;
        }
        let (path, size) = files.disk.get(row.path.as_deref()?)?;
        large_files += usize::from(*size >= MIB);
        if (MIB / 4..MIB).contains(size) {
            medium_bytes = medium_bytes.saturating_add(*size);
        } else {
            all_medium = false;
        }
        paths.push(path.as_path());
    }
    let workers = if all_medium {
        (medium_bytes / MIB).min(workers as u64) as usize
    } else {
        workers.min(large_files)
    };
    if workers < 2 {
        return None;
    }
    let mut offset = 0;
    Some(
        std::iter::from_fn(move || {
            let batch = paths[offset..].chunks(workers * 16).next()?;
            offset += batch.len();
            Some(read_batch(batch, workers, flag))
        })
        .flatten(),
    )
}

fn read_batch(paths: &[&Path], workers: usize, flag: &AtomicBool) -> Vec<FileHash> {
    let mut results: Vec<_> = paths.iter().map(|_| None).collect();
    let jobs = Mutex::new(paths.iter().zip(&mut results));
    let read = || {
        let mut buffer = None;
        loop {
            let (file, slot) = {
                let mut jobs = jobs.lock().unwrap();
                let Some((path, slot)) = jobs.next() else {
                    return;
                };
                (File::open(path), slot)
            };
            *slot =
                Some(file.and_then(|mut f| sha256_reader_with_buffer(&mut f, flag, &mut buffer)));
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers.min(paths.len()) {
            if std::thread::Builder::new()
                .spawn_scoped(scope, &read)
                .is_err()
            {
                break;
            }
        }
        read();
    });
    results
        .into_iter()
        .map(|slot| slot.expect("each file has a reader"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_stay_in_input_order() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let existing = dir.join("Cargo.toml");
        let missing = existing.join("missing");
        let paths = [missing.as_path(), existing.as_path(), missing.as_path()];
        let live = read_batch(&paths, 2, &AtomicBool::new(false));
        assert_eq!(
            live[0].as_ref().unwrap_err().kind(),
            File::open(&missing).unwrap_err().kind()
        );
        assert_eq!(
            live[1].as_ref().unwrap(),
            &crate::hash::sha256_file(&existing).unwrap()
        );
        assert!(live[2].is_err());
        let stopped = read_batch(&paths, 2, &AtomicBool::new(true));
        assert_eq!(
            stopped[1].as_ref().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }
}
