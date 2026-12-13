use crate::invalid;
use folio_project::{RelPath, atomic};
use std::{
    fs::{self, File},
    io::{Error, ErrorKind, Result},
    path::{Path, PathBuf},
};

pub(crate) fn link_or_junction(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 { return true; }
    }
    m.file_type().is_symlink()
}

pub(crate) fn checked(root: &Path, relative: &str) -> Result<PathBuf> {
    let rel = RelPath::parse(relative).map_err(Error::other)?;
    let mut path = root.to_owned();
    for name in rel.names() {
        path.push(name);
        match path.symlink_metadata() {
            Ok(m) if link_or_junction(&m) => {
                return Err(invalid("기록 경로에 심볼릭 링크가 있습니다."));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(path)
}

pub(crate) fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    let _ = path;
    Ok(())
}
pub(crate) fn mkdir(path: &Path) -> Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| invalid("상위 폴더가 없습니다."))?;
    mkdir(parent)?;
    match fs::create_dir(path) {
        Ok(()) => sync_dir(parent),
        Err(e) if e.kind() == ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(e) => Err(e),
    }
}
pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("기록 폴더가 없습니다."))?;
    mkdir(parent)?;
    atomic::write_bytes(path, bytes)?;
    sync_dir(parent)
}
pub(crate) fn lock(path: &Path, exclusive: bool) -> Result<File> {
    mkdir(
        path.parent()
            .ok_or_else(|| invalid("잠금 폴더가 없습니다."))?,
    )?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if exclusive {
        file.lock()?;
    } else {
        file.lock_shared()?;
    }
    Ok(file)
}
pub(crate) fn names(dir: &Path) -> Result<Vec<String>> {
    let iter = match fs::read_dir(dir) {
        Ok(i) => i,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in iter {
        names.push(
            entry?
                .file_name()
                .into_string()
                .map_err(|_| invalid("기록 파일 이름을 읽을 수 없습니다."))?,
        );
    }
    names.sort();
    Ok(names)
}
