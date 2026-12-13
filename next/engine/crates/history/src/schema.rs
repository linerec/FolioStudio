use crate::{Hash, invalid};
use folio_project::RelPath;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Error, Result},
    sync::Arc,
};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Font {
    pub name: String,
    pub version: String,
    pub hash: Hash,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    pub format: u8,
    pub parts: BTreeMap<String, Hash>,
    pub assets: BTreeMap<String, Hash>,
    pub fonts: Vec<Font>,
}
impl Tree {
    pub(crate) fn validate(&self) -> Result<()> {
        format_one(self.format)?;
        for name in self.parts.keys().chain(self.assets.keys()) {
            if RelPath::parse(name).map_err(Error::other)?.as_str() != name {
                return Err(invalid("패키지 항목에는 표준 상대 경로가 필요합니다."));
            }
        }
        if self.assets.keys().any(|s| !s.starts_with("assets/")) {
            return Err(invalid("자산 경로가 잘못되었습니다."));
        }
        Ok(())
    }
}
pub(crate) fn format_one(format: u8) -> Result<()> {
    if format != 1 {
        return Err(Error::new(
            std::io::ErrorKind::Unsupported,
            "이 기록을 열려면 더 새로운 Folio가 필요합니다.",
        ));
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum VersionKind {
    Save,
    Auto,
    Start,
    Close,
    Assignment,
    Submit,
    Approve,
    Lock,
    Unlock,
    Resolve,
    Restore,
    Import,
    Rollback,
    RecoverAssets,
    Release,
    Named,
}
impl VersionKind {
    pub fn milestone(self) -> bool {
        !matches!(self, Self::Save | Self::Auto)
    }
    pub fn needs_signature(self) -> bool {
        matches!(
            self,
            Self::Submit | Self::Approve | Self::Lock | Self::Unlock
        )
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Category {
    Added,
    Removed,
    Geometry,
    Text,
    Image,
    Style,
    Other,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub id: String,
    pub kind: String,
    pub pages: Vec<String>,
    pub category: Category,
    pub authors: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub output: String,
    pub settings: String,
    pub files: BTreeMap<String, Hash>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<Font>,
    pub engine: String,
    pub document_name: String,
    pub seconds: i64,
    pub output_date: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
    pub document: String,
    pub utc_seconds: i64,
    pub offset_minutes: i16,
    pub authors: Vec<String>,
    pub kind: VersionKind,
    pub name: String,
    pub note: String,
    pub changes: Vec<Change>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub format: u8,
    pub tree: Hash,
    pub parents: Vec<Hash>,
    pub sequence: u64,
    pub meta: Metadata,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub revision: Revision,
    pub signature: Option<crate::Signature>,
}
#[derive(Clone, Debug)]
pub enum Part {
    Bytes(Arc<[u8]>),
    Stored(Hash),
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub parts: BTreeMap<String, Part>,
    pub assets: BTreeMap<String, Hash>,
    pub fonts: Vec<Font>,
    pub parents: Vec<Hash>,
    pub meta: Metadata,
}
