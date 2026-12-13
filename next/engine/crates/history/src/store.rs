use crate::{fs, invalid};
use folio_project::RelPath;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    fs::File,
    io::{Error, ErrorKind, Result},
    path::{Path, PathBuf},
};

pub(crate) fn scope(id: &str) -> Result<()> {
    let path = RelPath::parse(id).map_err(Error::other)?;
    if path.as_str() != id || id.contains('/') {
        return Err(invalid("기록 식별자가 잘못되었습니다."));
    }
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    pub(crate) project: PathBuf,
    pub(crate) user_data: PathBuf,
    pub(crate) backup_limit: u64,
    pub(crate) object_limit: usize,
    pub(crate) writer: String,
}
impl Store {
    /// Both directories belong to the caller. The installation ID stays outside the project.
    pub fn open(project: &Path, user_data: &Path) -> Result<Self> {
        fs::mkdir(user_data)?;
        let _lock = fs::lock(&user_data.join("history-install.lock"), true)?;
        let id_path = user_data.join("history-writer");
        let writer = match std::fs::read_to_string(&id_path) {
            Ok(id) => id,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut bytes = [0; 16];
                SystemRandom::new()
                    .fill(&mut bytes)
                    .map_err(|_| Error::other("기록자 식별자를 만들 수 없습니다."))?;
                let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                fs::write(&id_path, id.as_bytes())?;
                id
            }
            Err(e) => return Err(e),
        };
        if writer.len() != 32 || !writer.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("기록자 식별자가 손상되었습니다."));
        }
        Ok(Self {
            project: project.canonicalize()?,
            user_data: user_data.canonicalize()?,
            backup_limit: 512 * 1024 * 1024,
            writer,
            object_limit: 512 * 1024 * 1024,
        })
    }
    /// The default decompression budget is 512 MiB per object. An embedding application
    /// can raise it when opening a project with larger linked assets.
    pub fn with_object_limit(mut self, bytes: usize) -> Self {
        self.object_limit = bytes;
        self
    }
    pub(crate) fn path(&self, relative: &str) -> Result<PathBuf> {
        fs::checked(&self.project, &format!(".folio/history/{relative}"))
    }
    pub(crate) fn guard(&self, exclusive: bool) -> Result<File> {
        fs::lock(
            &fs::checked(&self.project, ".folio/locks/history.lock")?,
            exclusive,
        )
    }
}
