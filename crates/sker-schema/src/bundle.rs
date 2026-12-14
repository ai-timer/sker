use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

use crate::{CompileError, RuleEntry, Timestamp};

pub trait BundleCompiler: Send + Sync {
    fn compile(&self, request: &CompileRequest) -> Result<RuleBundle, CompileError>;
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RuleSourceKind {
    CentralPlaybook,
    BusinessLock,
    RepositoryLocal,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct SourceLock {
    pub kind: RuleSourceKind,
    pub source_id: String,
    pub version: String,
    pub content_hash: String,
}

impl SourceLock {
    pub fn validate(&self) -> Result<(), crate::SchemaError> {
        if self.source_id.trim().is_empty()
            || self.source_id.len() > 256
            || self.version.trim().is_empty()
            || self.version.len() > 64
        {
            return Err(crate::SchemaError::InvalidEntry(
                "source lock identity/version is invalid".into(),
            ));
        }
        crate::HashDigest::new(self.content_hash.clone())
            .map_err(|error| crate::SchemaError::InvalidDigest(error.to_string()))?;
        Ok(())
    }
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct RuleSource {
    pub lock: SourceLock,
    pub rules: Vec<RuleEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompileRequest {
    pub sources: Vec<RuleSource>,
    pub compiler_version: String,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct BundleMetadata {
    pub created_at: Timestamp,
    pub compiler_version: String,
}

/// Immutable, reproducible rule set. `bundle_sha256` covers only the
/// canonical logical source locks and normalized rule entries.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct RuleBundle {
    pub schema_version: String,
    pub bundle_id: String,
    pub bundle_sha256: String,
    pub sources: Vec<SourceLock>,
    pub rules: Vec<RuleEntry>,
    pub metadata: BundleMetadata,
}

impl RuleBundle {
    pub fn validate(&self) -> Result<(), CompileError> {
        if self.schema_version != "sker.bundle/v1" {
            return Err(CompileError::BundleSerialization {
                detail: "schema_version must be sker.bundle/v1".into(),
            });
        }
        for source in &self.sources {
            source
                .validate()
                .map_err(|error| CompileError::BundleSerialization {
                    detail: error.to_string(),
                })?;
        }
        for rule in &self.rules {
            rule.validate()
                .map_err(|error| CompileError::InvalidEntry {
                    rule_id: Some(rule.rule_id.clone()),
                    detail: error.to_string(),
                })?;
        }
        let expected = compute_bundle_sha256(&self.sources, &self.rules)?;
        if expected != self.bundle_sha256 || self.bundle_id != self.bundle_sha256 {
            return Err(CompileError::BundleSerialization {
                detail: "bundle id or SHA-256 does not match logical contents".into(),
            });
        }
        Ok(())
    }
}

pub fn compute_bundle_sha256(
    sources: &[SourceLock],
    rules: &[RuleEntry],
) -> Result<String, CompileError> {
    let mut sources = sources.to_vec();
    sources.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.version.cmp(&right.version))
    });
    let mut rules = rules.to_vec();
    rules.sort_by(|left, right| left.rule_id.cmp(&right.rule_id));
    let logical = serde_json::json!({"sources": sources, "rules": rules});
    let canonical = crate::canonical_json_bytes(&logical).map_err(|error| {
        CompileError::BundleSerialization {
            detail: error.to_string(),
        }
    })?;
    Ok(format!("{:x}", Sha256::digest(canonical)))
}

pub fn archive_bundle(bundle: &RuleBundle) -> Result<rkyv::util::AlignedVec, CompileError> {
    bundle.validate()?;
    rkyv::to_bytes::<rkyv::rancor::Error>(bundle).map_err(|error| {
        CompileError::BundleSerialization {
            detail: error.to_string(),
        }
    })
}

pub fn validate_bundle_archive(bytes: &[u8]) -> Result<RuleBundle, CompileError> {
    let archived =
        rkyv::access::<ArchivedRuleBundle, rkyv::rancor::Error>(bytes).map_err(|error| {
            CompileError::BundleSerialization {
                detail: error.to_string(),
            }
        })?;
    let bundle: RuleBundle = rkyv::deserialize::<RuleBundle, rkyv::rancor::Error>(archived)
        .map_err(|error| CompileError::BundleSerialization {
            detail: error.to_string(),
        })?;
    bundle.validate()?;
    Ok(bundle)
}

pub fn load_verified_bundle(repo_root: &Path) -> Result<RuleBundle, CompileError> {
    let path = repo_root.join(".sker/bundle.rkyv");
    let bytes = fs::read(&path).map_err(|error| CompileError::BundleSerialization {
        detail: format!("reading {}: {error}", path.display()),
    })?;
    let bundle = match BundleBinaryHeader::parse_prefix(&bytes) {
        BundleHeaderStatus::LegacyOrMissing => validate_bundle_archive(&bytes)?,
        _ => decode_bundle_with_header(&bytes)?,
    };
    let expected = compute_bundle_sha256(&bundle.sources, &bundle.rules)?;
    if bundle.bundle_sha256 != expected {
        return Err(CompileError::BundleSerialization {
            detail: format!(
                "bundle SHA-256 mismatch: recorded {}, computed {expected}",
                bundle.bundle_sha256
            ),
        });
    }
    let hash_path = repo_root.join(".sker/bundle.sha256");
    let metadata =
        fs::symlink_metadata(&hash_path).map_err(|error| CompileError::BundleSerialization {
            detail: format!("checking {}: {error}", hash_path.display()),
        })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > 128 {
        return Err(CompileError::BundleSerialization {
            detail: format!("invalid bundle hash file: {}", hash_path.display()),
        });
    }
    let recorded =
        fs::read_to_string(&hash_path).map_err(|error| CompileError::BundleSerialization {
            detail: format!("reading {}: {error}", hash_path.display()),
        })?;
    let recorded = crate::HashDigest::new(recorded.trim().to_string()).map_err(|error| {
        CompileError::BundleSerialization {
            detail: format!("invalid bundle hash file {}: {error}", hash_path.display()),
        }
    })?;
    if recorded.as_str() != expected {
        return Err(CompileError::BundleSerialization {
            detail: format!(
                "bundle hash sidecar mismatch: recorded {}, computed {expected}",
                recorded
            ),
        });
    }
    Ok(bundle)
}

pub const BUNDLE_MAGIC: [u8; 4] = *b"SKER";
pub const BUNDLE_HEADER_LEN: usize = 16;
pub const CURRENT_BUNDLE_FORMAT_VERSION: u16 = 1;
pub const CURRENT_BUNDLE_SCHEMA_VERSION: u16 = 1;

/// Fixed 16-byte binary prefix prepended to `.sker/bundle.rkyv`:
/// `[b"SKER" (4B) | format_version (u16 LE) | schema_version (u16 LE) | payload_len (u64 LE)]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BundleBinaryHeader {
    pub magic: [u8; 4],
    pub format_version: u16,
    pub schema_version: u16,
    pub payload_len: u64,
}

pub type BundleHeader = BundleBinaryHeader;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleHeaderStatus {
    Valid(BundleBinaryHeader),
    LegacyOrMissing,
    IncompatibleVersion {
        found_format: u16,
        found_schema: u16,
    },
    CorruptLength {
        expected_total: usize,
        actual_total: usize,
    },
}

impl BundleBinaryHeader {
    pub fn new(payload_len: u64) -> Self {
        Self {
            magic: BUNDLE_MAGIC,
            format_version: CURRENT_BUNDLE_FORMAT_VERSION,
            schema_version: CURRENT_BUNDLE_SCHEMA_VERSION,
            payload_len,
        }
    }

    pub fn to_bytes(&self) -> [u8; BUNDLE_HEADER_LEN] {
        let mut out = [0u8; BUNDLE_HEADER_LEN];
        out[0..4].copy_from_slice(&self.magic);
        out[4..6].copy_from_slice(&self.format_version.to_le_bytes());
        out[6..8].copy_from_slice(&self.schema_version.to_le_bytes());
        out[8..16].copy_from_slice(&self.payload_len.to_le_bytes());
        out
    }

    pub fn parse_prefix(bytes: &[u8]) -> BundleHeaderStatus {
        if bytes.len() < BUNDLE_MAGIC.len() || bytes[..4] != BUNDLE_MAGIC {
            return BundleHeaderStatus::LegacyOrMissing;
        }
        if bytes.len() < BUNDLE_HEADER_LEN {
            return BundleHeaderStatus::CorruptLength {
                expected_total: BUNDLE_HEADER_LEN,
                actual_total: bytes.len(),
            };
        }

        let format_version = u16::from_le_bytes([bytes[4], bytes[5]]);
        let schema_version = u16::from_le_bytes([bytes[6], bytes[7]]);
        let payload_len = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);

        if format_version != CURRENT_BUNDLE_FORMAT_VERSION
            || schema_version != CURRENT_BUNDLE_SCHEMA_VERSION
        {
            return BundleHeaderStatus::IncompatibleVersion {
                found_format: format_version,
                found_schema: schema_version,
            };
        }

        let expected_total = usize::try_from(payload_len)
            .ok()
            .and_then(|len| len.checked_add(BUNDLE_HEADER_LEN));
        if expected_total != Some(bytes.len()) {
            return BundleHeaderStatus::CorruptLength {
                expected_total: expected_total.unwrap_or(usize::MAX),
                actual_total: bytes.len(),
            };
        }

        BundleHeaderStatus::Valid(Self {
            magic: BUNDLE_MAGIC,
            format_version,
            schema_version,
            payload_len,
        })
    }
}

pub fn encode_bundle_with_header(bundle: &RuleBundle) -> Result<Vec<u8>, CompileError> {
    let payload = archive_bundle(bundle)?;
    let header = BundleBinaryHeader::new(payload.len() as u64);
    let mut out = Vec::with_capacity(BUNDLE_HEADER_LEN + payload.len());
    out.extend_from_slice(&header.to_bytes());
    out.extend_from_slice(payload.as_slice());
    Ok(out)
}

pub fn decode_bundle_with_header(bytes: &[u8]) -> Result<RuleBundle, CompileError> {
    match BundleBinaryHeader::parse_prefix(bytes) {
        BundleHeaderStatus::Valid(_) => {
            // Copy into an AlignedVec so rkyv::access always observes 16-byte alignment.
            let mut aligned = rkyv::util::AlignedVec::<16>::new();
            aligned.extend_from_slice(&bytes[BUNDLE_HEADER_LEN..]);
            validate_bundle_archive(aligned.as_slice())
        }
        BundleHeaderStatus::LegacyOrMissing => Err(CompileError::LegacyBundleHeader),
        BundleHeaderStatus::IncompatibleVersion {
            found_format,
            found_schema,
        } => Err(CompileError::IncompatibleBundleVersion {
            found_format,
            found_schema,
            expected_format: CURRENT_BUNDLE_FORMAT_VERSION,
            expected_schema: CURRENT_BUNDLE_SCHEMA_VERSION,
        }),
        BundleHeaderStatus::CorruptLength {
            expected_total,
            actual_total,
        } => Err(CompileError::BundleSerialization {
            detail: format!(
                "corrupt bundle length: expected {expected_total} bytes, got {actual_total}"
            ),
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutoCompilePolicy {
    pub enabled: bool,
    pub allow_remote_hydration: bool,
    /// Must remain `false` during Auto-Compile to preserve Git-tracked `AGENTS.md` / `SKILL.md`.
    pub mutate_projections: bool,
}

impl Default for AutoCompilePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_remote_hydration: true,
            mutate_projections: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutoCompileOutcome {
    pub auto_compiled: bool,
    pub hydrated_remote_sources: u32,
    pub duration_ms: u64,
}

#[cfg(test)]
mod header_tests {
    use super::*;

    fn sample_bundle() -> RuleBundle {
        let sources = vec![];
        let rules = vec![];
        let digest = compute_bundle_sha256(&sources, &rules).unwrap();
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: digest.clone(),
            bundle_sha256: digest,
            sources,
            rules,
            metadata: BundleMetadata {
                created_at: Timestamp::now(),
                compiler_version: "0.3.0".into(),
            },
        }
    }

    #[test]
    fn header_roundtrip_and_prefix_states() {
        let bundle = sample_bundle();
        let encoded = encode_bundle_with_header(&bundle).unwrap();
        assert_eq!(&encoded[..4], b"SKER");
        let decoded = decode_bundle_with_header(&encoded).unwrap();
        assert_eq!(decoded, bundle);

        // Legacy headerless bytes
        let legacy = archive_bundle(&bundle).unwrap();
        assert_eq!(
            BundleBinaryHeader::parse_prefix(legacy.as_slice()),
            BundleHeaderStatus::LegacyOrMissing
        );
        assert!(matches!(
            decode_bundle_with_header(legacy.as_slice()),
            Err(CompileError::LegacyBundleHeader)
        ));

        // Incompatible version
        let mut bad_ver = encoded.clone();
        bad_ver[4] = 99;
        assert!(matches!(
            BundleBinaryHeader::parse_prefix(&bad_ver),
            BundleHeaderStatus::IncompatibleVersion {
                found_format: 99,
                found_schema: 1
            }
        ));

        // Corrupt length
        let truncated = &encoded[..encoded.len() - 1];
        assert!(matches!(
            BundleBinaryHeader::parse_prefix(truncated),
            BundleHeaderStatus::CorruptLength { .. }
        ));
    }
}
