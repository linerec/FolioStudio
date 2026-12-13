use std::{
    fs,
    io::{self, Write},
    path::Path,
};

fn record(root: &Path, location: Option<&std::panic::Location<'_>>) -> io::Result<()> {
    let dir = root.join("logs");
    fs::create_dir_all(&dir)?;
    let gate = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("panic-log.lock"))?;
    gate.lock()?;
    let frame = location.map(|l| {
        (
            Path::new(l.file())
                .file_name()
                .and_then(|p| p.to_str())
                .unwrap_or("rust"),
            l.line(),
            l.column(),
        )
    });
    let entry = serde_json::json!({"time":folio_project::util::now_rfc3339(),"kind":"engine-panic","location":frame}).to_string();
    let file = |n| dir.join(format!("engine-{n}.log"));
    if fs::metadata(file(0)).is_ok_and(|m| m.len() + entry.len() as u64 + 1 > 1024 * 1024) {
        for n in (1..=4).rev() {
            if file(n - 1).exists() {
                fs::rename(file(n - 1), file(n))?;
            }
        }
    }
    writeln!(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file(0))?,
        "{entry}"
    )
}
pub fn install() {
    let Some(root) = std::env::var_os("FOLIO_USER_DATA") else {
        return;
    };
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = record(Path::new(&root), info.location());
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panic_log_rotates_without_recording_payload() {
        const CHILD: &str = "FOLIO_RECOVERY_PANIC_TEST";
        const NAME: &str = "error_log::tests::panic_log_rotates_without_recording_payload";
        if std::env::var_os(CHILD).is_some() {
            install();
            panic!("PRIVATE_DOCUMENT_MARKER");
        }
        let root = std::path::PathBuf::from(
            std::env::var_os("FOLIO_USER_DATA")
                .unwrap_or_else(|| std::env::temp_dir().into_os_string()),
        )
        .join(folio_project::util::uuid_v4());
        let logs = root.join("logs");
        fs::create_dir_all(&logs).unwrap();
        for n in 0..5 {
            fs::write(logs.join(format!("engine-{n}.log")), n.to_string()).unwrap();
        }
        fs::OpenOptions::new()
            .write(true)
            .open(logs.join("engine-0.log"))
            .unwrap()
            .set_len(1024 * 1024)
            .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env(CHILD, "1")
            .env("FOLIO_USER_DATA", &root)
            .output()
            .unwrap();
        assert!(!child.status.success());
        let entry = fs::read_to_string(logs.join("engine-0.log")).unwrap();
        assert!(entry.contains("engine-panic") && entry.contains("error_log.rs"));
        assert!(!entry.contains("PRIVATE_DOCUMENT_MARKER"));
        assert_eq!(fs::read_to_string(logs.join("engine-4.log")).unwrap(), "3");
        assert_eq!(logs.read_dir().unwrap().count(), 5);
        fs::remove_dir_all(root).unwrap();
    }
}
