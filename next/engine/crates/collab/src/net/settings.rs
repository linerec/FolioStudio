use super::reach::{catalog::Catalog, http::Url};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

/// Per-device preferences apply the next time a space is opened or joined.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub relays: BTreeMap<String, String>,
}

impl Settings {
    pub fn read(root: &Path) -> io::Result<Self> {
        match fs::read(root.join("collab-network.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, root: &Path, directory: &Catalog) -> io::Result<()> {
        for (region, endpoint) in &self.relays {
            let address = endpoint.strip_prefix("wss://")
                .filter(|s| s.len() <= 2048 && !s.contains('?'))
                .ok_or_else(|| io::Error::other("보안 중계 서버 주소를 입력하십시오."))?;
            Url::parse(&format!("https://{address}"))?;
            if !directory.regions.iter().any(|r| r.id == *region) {
                return Err(io::Error::other("선택한 협업 지역을 찾을 수 없습니다."));
            }
        }
        fs::create_dir_all(root)?;
        // Each replacement contains the complete preference set. Concurrent readers see a whole file.
        folio_project::atomic::write_bytes(&root.join("collab-network.json"), &serde_json::to_vec(self)?)
    }
}
