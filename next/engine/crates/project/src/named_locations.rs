//! Machine-local bindings for portable external references.
use crate::{Project, RelPath, atomic, hash, paths};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub folders: BTreeMap<String, PathBuf>,
    pub background_verify: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folders: BTreeMap::new(),
            background_verify: true,
        }
    }
}

fn profile_file(project: &Project) -> io::Result<PathBuf> {
    let profile =
        std::env::var_os("FOLIO_USER_DATA").ok_or_else(|| io::Error::other("FOLIO_USER_DATA is not configured"))?;
    Ok(PathBuf::from(profile)
        .join("named-locations")
        .join(format!("{}.json", hash::sha256_bytes(project.id().as_bytes()))))
}

fn read(file: &Path) -> io::Result<Settings> {
    match fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e),
    }
}

pub fn load(project: &Project) -> io::Result<Settings> {
    if std::env::var_os("FOLIO_USER_DATA").is_none() {
        return Ok(Settings::default());
    }
    read(&profile_file(project)?)
}

pub fn update(
    project: &Project,
    name: Option<&str>,
    folder: Option<&Path>,
    background: Option<bool>,
) -> Result<Settings, String> {
    let file = profile_file(project).map_err(|e| e.to_string())?;
    fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(file.with_extension("lock"))
        .map_err(|e| e.to_string())?;
    guard.lock().map_err(|e| e.to_string())?;
    let mut settings = read(&file).map_err(|e| e.to_string())?;
    if let Some(name) = name {
        let name: String = name.nfc().collect();
        paths::check_name(&name).map_err(|_| "invalid location name")?;
        if let Some(folder) = folder {
            if !folder.is_absolute() || !folder.is_dir() {
                return Err("folder is unavailable".into());
            }
            if settings
                .folders
                .keys()
                .any(|k| k != &name && paths::collision_key(k) == paths::collision_key(&name))
            {
                return Err("location name differs only by case".into());
            }
            settings.folders.insert(name, folder.to_owned());
        } else {
            settings.folders.remove(&name);
        }
    }
    if let Some(on) = background {
        settings.background_verify = on;
    }
    atomic::write_bytes(&file, &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(settings)
}

pub fn split(portable: &str) -> Option<(&str, RelPath)> {
    let (name, tail) = portable.strip_prefix('@')?.split_once('/')?;
    paths::check_name(name).ok()?;
    Some((name, RelPath::parse(tail).ok()?))
}

pub fn portable(reference: &crate::format::Reference) -> Option<&str> {
    if reference.path.is_none() && reference.status.as_deref() == Some("named") {
        reference.hint.as_deref().filter(|value| split(value).is_some())
    } else {
        None
    }
}

pub fn recorded_path(reference: &crate::format::Reference) -> Option<&str> {
    reference
        .path
        .as_ref()
        .map(RelPath::as_str)
        .or_else(|| portable(reference))
}

impl Settings {
    pub fn has_folder(&self, name: &str) -> bool {
        self.folders.contains_key(&name.nfc().collect::<String>())
    }

    pub fn candidate(&self, name: &str, file: &Path) -> Option<String> {
        let name: String = name.nfc().collect();
        let root = self.folders.get(&name)?.canonicalize().ok()?;
        let file = file.canonicalize().ok()?;
        if !file.is_file() {
            return None;
        }
        let relative = file.strip_prefix(&root).ok()?;
        let parts: Vec<&str> = relative.iter().map(|p| p.to_str()).collect::<Option<_>>()?;
        let rel = RelPath::from_names(&parts).ok()?;
        Some(format!("@{name}/{rel}"))
    }

    pub fn resolve(&self, portable: &str) -> Result<PathBuf, &'static str> {
        let (name, rel) = split(portable).ok_or("invalid")?;
        let name: String = name.nfc().collect();
        let root = self
            .folders
            .get(&name)
            .ok_or("unconfigured")?
            .canonicalize()
            .map_err(|_| "missing")?;
        let real = paths::resolve_on_disk(&root, &rel)
            .and_then(|p| p.canonicalize().ok())
            .ok_or("missing")?;
        if !real.starts_with(root) || !real.is_file() {
            return Err("missing");
        }
        Ok(real)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_path_styles_produce_the_same_named_reference() {
        for (root, file) in [
            (r"C:\Photos", r"c:\Photos\café.png"),
            ("/Volumes/Photos", "/Volumes/Photos/cafe\u{301}.png"),
            ("/home/photos", "/home/photos/café.png"),
        ] {
            let relative = paths::relative_to(root, file).unwrap();
            let portable = format!("@사진창고/{relative}");
            let (name, tail) = split(&portable).unwrap();
            assert_eq!((name, tail.as_str()), ("사진창고", "café.png"));
        }
        assert!(paths::relative_to(r"C:\Photos", r"D:\Photos\café.png").is_err());
        assert!(split("@사진창고/../photo.png").is_none());
    }
}
