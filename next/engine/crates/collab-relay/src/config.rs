use folio_collab_relay::mailbox::Limits;
use serde::Deserialize;
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub tls_certificate: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub server_list: Option<PathBuf>,
    pub status_file: Option<PathBuf>,
    pub loopback_connections_per_hour: Option<u16>,
    pub data_dir: PathBuf,
    pub space_bytes: u64,
    pub space_entries: u32,
}
impl Config {
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let mut bytes = Vec::new();
        File::open(path)?.take(65537).read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err("configuration exceeds 64 KiB".into());
        }
        let mut cfg: Self = serde_json::from_slice(&bytes)?;
        let max = Limits::default();
        if cfg.data_dir.as_os_str().is_empty()
            || cfg.space_bytes == 0
            || cfg.space_bytes > max.bytes
            || cfg.space_entries == 0
            || cfg.space_entries > max.entries
            || (cfg.listen.port() == 0 && !cfg.listen.ip().is_loopback())
            || cfg
                .loopback_connections_per_hour
                .is_some_and(|n| n == 0 || !cfg.listen.ip().is_loopback())
            || cfg.tls_certificate.is_some() != cfg.tls_key.is_some()
        {
            return Err("invalid relay configuration limits, address or directory".into());
        }
        if cfg.data_dir.is_relative() {
            cfg.data_dir = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(&cfg.data_dir);
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        for file in [
            &mut cfg.tls_certificate,
            &mut cfg.tls_key,
            &mut cfg.server_list,
            &mut cfg.status_file,
        ]
        .into_iter()
        .flatten()
        {
            if file.is_relative() {
                *file = base.join(&file);
            }
        }
        Ok(cfg)
    }
    pub fn limits(&self) -> Limits {
        Limits {
            bytes: self.space_bytes,
            entries: self.space_entries,
        }
    }
}
