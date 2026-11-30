use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use thiserror::Error;

use crate::{RuleSourceKind, Timestamp};

pub const REPOSITORY_CONFIG_FILE: &str = ".sker.yaml";
pub const PLAYBOOK_CONFIG_FILE: &str = "sker.yaml";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("reading configuration {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("parsing configuration {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_yaml_ng::Error,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkerConfig {
    #[serde(default)]
    pub extends: Vec<SkerExtends>,
}

impl SkerConfig {
    pub fn discover_and_load(repo_root: &Path) -> Result<Option<Self>, ConfigError> {
        let path = repo_root.join(REPOSITORY_CONFIG_FILE);
        if !path.exists() {
            return Ok(None);
        }
        Self::from_path(&path).map(Some)
    }

    fn from_path(path: &Path) -> Result<Self, ConfigError> {
        let bytes = fs::read(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        serde_yaml_ng::from_slice(&bytes).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SkerExtends {
    Path(String),
    Detailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<RuleSourceKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        ref_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token_env: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemotePlaybookRef {
    pub source_id: String,
    pub kind: RuleSourceKind,
    pub url: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteLock {
    pub url: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    pub archive_sha256: String,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CachedArchiveMeta {
    pub source_id: String,
    pub url: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    pub archive_sha256: String,
    pub content_sha256: String,
    pub fetched_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SyncReport {
    pub source_id: String,
    pub archive_sha256: String,
    pub content_sha256: String,
    pub updated_lock: bool,
    pub cached_path: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_config_discovery_ignores_playbook_manifest() {
        let root = std::env::temp_dir().join(format!("sker-config-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join(PLAYBOOK_CONFIG_FILE),
            "schema_version: sker.playbook/v1\n",
        )
        .unwrap();
        assert!(SkerConfig::discover_and_load(&root).unwrap().is_none());
        fs::write(
            root.join(REPOSITORY_CONFIG_FILE),
            "extends:\n  - ./playbook\n",
        )
        .unwrap();
        let config = SkerConfig::discover_and_load(&root).unwrap().unwrap();
        assert_eq!(config.extends, vec![SkerExtends::Path("./playbook".into())]);
        let _ = fs::remove_dir_all(root);
    }
}
