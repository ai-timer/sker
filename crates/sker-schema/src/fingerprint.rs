use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{HashDigest, RepoPath, SchemaError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceFingerprint {
    pub digest_sha256: String,
    pub format_version: u16,
    pub schema_version: u16,
    pub active_root: RepoPath,
    pub config_chain_hashes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockfile_hash: Option<String>,
    pub rule_file_count: u32,
}

impl SourceFingerprint {
    pub fn validate(&self) -> Result<(), SchemaError> {
        HashDigest::new(self.digest_sha256.clone())
            .map_err(|error| SchemaError::InvalidDigest(error.to_string()))?;
        for hash in &self.config_chain_hashes {
            HashDigest::new(hash.clone())
                .map_err(|error| SchemaError::InvalidDigest(error.to_string()))?;
        }
        if let Some(lockfile_hash) = &self.lockfile_hash {
            HashDigest::new(lockfile_hash.clone())
                .map_err(|error| SchemaError::InvalidDigest(error.to_string()))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintState {
    Fresh,
    Stale,
    Missing,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_roundtrip_and_validation() {
        let digest = "a".repeat(64);
        let fp = SourceFingerprint {
            digest_sha256: digest.clone(),
            format_version: 1,
            schema_version: 1,
            active_root: RepoPath::new("apps/web").unwrap(),
            config_chain_hashes: vec![digest.clone()],
            lockfile_hash: Some(digest),
            rule_file_count: 3,
        };
        fp.validate().unwrap();
        let json = serde_json::to_string(&fp).unwrap();
        let parsed: SourceFingerprint = serde_json::from_str(&json).unwrap();
        assert_eq!(fp, parsed);
        assert_eq!(
            serde_json::to_value(FingerprintState::Fresh).unwrap(),
            "fresh"
        );
    }

    #[test]
    fn fingerprint_rejects_invalid_digest() {
        let fp = SourceFingerprint {
            digest_sha256: "not-hex".into(),
            format_version: 1,
            schema_version: 1,
            active_root: RepoPath::new(".").unwrap_or_else(|_| RepoPath::new("root").unwrap()),
            config_chain_hashes: vec![],
            lockfile_hash: None,
            rule_file_count: 0,
        };
        assert!(fp.validate().is_err());
    }
}
