use serde::Deserialize;
use sha2::{Digest, Sha256};
use sker_schema::{CachedArchiveMeta, CompileError, RepoPath, SyncError, normalize_repo_path};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

/// Resolves the root cache directory for remote playbooks.
/// Checks `SKER_CACHE_DIR` environment variable first, otherwise `~/.sker/cache/playbooks`.
pub fn default_cache_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SKER_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("playbooks");
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        PathBuf::from(home).join(".sker/cache/playbooks")
    } else {
        std::env::temp_dir().join("sker/cache/playbooks")
    }
}

/// Reads the manifest.json file from a cached playbook directory.
pub fn read_cached_manifest(dir: &Path) -> Result<CachedArchiveMeta, SyncError> {
    let manifest_path = dir.join("manifest.json");
    if !manifest_path.exists() {
        return Err(SyncError::CacheIo {
            detail: format!("missing manifest.json in {}", dir.display()),
        });
    }
    let content = read_limited_file(&manifest_path, MAX_MANIFEST_BYTES)?;
    serde_json::from_slice(&content).map_err(|e| SyncError::CacheIo {
        detail: format!("invalid manifest.json in {}: {e}", dir.display()),
    })
}

/// Writes manifest.json to a cached playbook directory.
pub fn write_cached_manifest(dir: &Path, meta: &CachedArchiveMeta) -> Result<(), SyncError> {
    let manifest_path = dir.join("manifest.json");
    let json = serde_json::to_vec_pretty(meta).map_err(|e| SyncError::CacheIo {
        detail: format!("serializing manifest.json: {e}"),
    })?;
    fs::write(&manifest_path, json).map_err(|e| SyncError::CacheIo {
        detail: format!("{}: {e}", manifest_path.display()),
    })
}

#[derive(Deserialize)]
struct PlaybookManifest {
    #[serde(default)]
    rules: Vec<String>,
}

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_CACHE_CONTENT_BYTES: u64 = 256 * 1024 * 1024;
const HASH_BUFFER_BYTES: usize = 64 * 1024;

fn read_limited_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, SyncError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| SyncError::CacheIo {
        detail: format!("checking {}: {error}", path.display()),
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(SyncError::CacheIo {
            detail: format!("path is not a regular file: {}", path.display()),
        });
    }
    if metadata.len() > max_bytes {
        return Err(SyncError::CacheIo {
            detail: format!("{} exceeds {max_bytes} bytes", path.display()),
        });
    }
    let mut file = File::open(path).map_err(|error| SyncError::CacheIo {
        detail: format!("opening {}: {error}", path.display()),
    })?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; HASH_BUFFER_BYTES];
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading {}: {error}", path.display()),
                });
            }
        };
        if (bytes.len() as u64).saturating_add(read as u64) > max_bytes {
            return Err(SyncError::CacheIo {
                detail: format!("{} exceeds {max_bytes} bytes", path.display()),
            });
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    Ok(bytes)
}

fn verified_cache_path(root: &Path, relative: &str) -> Result<PathBuf, SyncError> {
    let normalized = normalize_repo_path(relative).map_err(|error| SyncError::CacheIo {
        detail: format!("unsafe cached playbook path {relative:?}: {error}"),
    })?;
    let root_metadata = fs::symlink_metadata(root).map_err(|error| SyncError::CacheIo {
        detail: format!("checking cache root {}: {error}", root.display()),
    })?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(SyncError::CacheIo {
            detail: format!("cache root is not a real directory: {}", root.display()),
        });
    }
    let canonical_root = fs::canonicalize(root).map_err(|error| SyncError::CacheIo {
        detail: format!("canonicalizing cache root {}: {error}", root.display()),
    })?;
    let relative_path = Path::new(&normalized);
    let mut current = root.to_path_buf();
    for component in relative_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        current.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&current).map_err(|error| SyncError::CacheIo {
            detail: format!("checking cached parent {}: {error}", current.display()),
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(SyncError::CacheIo {
                detail: format!(
                    "cached parent is not a real directory: {}",
                    current.display()
                ),
            });
        }
    }
    let target = root.join(relative_path);
    let metadata = fs::symlink_metadata(&target).map_err(|error| SyncError::CacheIo {
        detail: format!("checking cached file {}: {error}", target.display()),
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(SyncError::CacheIo {
            detail: format!("cached path is not a regular file: {}", target.display()),
        });
    }
    let canonical_target = fs::canonicalize(&target).map_err(|error| SyncError::CacheIo {
        detail: format!("canonicalizing cached file {}: {error}", target.display()),
    })?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(SyncError::CacheIo {
            detail: format!("cached file escapes cache root: {}", target.display()),
        });
    }
    Ok(target)
}

fn add_file_to_hash(
    root: &Path,
    relative: &str,
    hasher: &mut Sha256,
    total_bytes: &mut u64,
) -> Result<u64, SyncError> {
    let path = verified_cache_path(root, relative)?;
    let mut file = File::open(&path).map_err(|error| SyncError::CacheIo {
        detail: format!("opening {} for hashing: {error}", path.display()),
    })?;
    let mut buffer = [0u8; HASH_BUFFER_BYTES];
    let mut file_bytes = 0u64;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading {} for hashing: {error}", path.display()),
                });
            }
        };
        file_bytes = file_bytes
            .checked_add(read as u64)
            .ok_or_else(|| SyncError::CacheIo {
                detail: format!("cached file size overflow: {}", path.display()),
            })?;
        *total_bytes = total_bytes
            .checked_add(read as u64)
            .ok_or_else(|| SyncError::CacheIo {
                detail: "cached playbook size overflow".into(),
            })?;
        if *total_bytes > MAX_CACHE_CONTENT_BYTES {
            return Err(SyncError::CacheIo {
                detail: format!("cached playbook exceeds {MAX_CACHE_CONTENT_BYTES} bytes"),
            });
        }
        hasher.update(&buffer[..read]);
    }
    Ok(file_bytes)
}

/// Computes the content SHA-256 for an unpacked playbook directory.
/// If `sker.yaml` exists, reads the manifest and concatenates manifest bytes + each rule file bytes in order.
/// Otherwise, concatenates all file contents in lexicographical path order.
pub fn compute_directory_content_sha256(dir: &Path) -> Result<String, SyncError> {
    let manifest_path = dir.join("sker.yaml");
    let mut hasher = Sha256::new();
    let mut total_bytes = 0u64;
    if manifest_path.exists() {
        let path = verified_cache_path(dir, "sker.yaml")?;
        let size = fs::metadata(&path)
            .map_err(|error| SyncError::CacheIo {
                detail: format!("checking {}: {error}", path.display()),
            })?
            .len();
        if size > MAX_MANIFEST_BYTES {
            return Err(SyncError::CacheIo {
                detail: format!("playbook manifest exceeds {MAX_MANIFEST_BYTES} bytes"),
            });
        }
        let m_bytes = read_limited_file(&path, MAX_MANIFEST_BYTES)?;
        let manifest: PlaybookManifest =
            serde_yaml_ng::from_slice(&m_bytes).map_err(|e| SyncError::CacheIo {
                detail: format!("parsing {}: {e}", path.display()),
            })?;
        total_bytes = total_bytes
            .checked_add(m_bytes.len() as u64)
            .ok_or_else(|| SyncError::CacheIo {
                detail: "playbook manifest size overflow".into(),
            })?;
        if total_bytes > MAX_CACHE_CONTENT_BYTES {
            return Err(SyncError::CacheIo {
                detail: format!("cached playbook exceeds {MAX_CACHE_CONTENT_BYTES} bytes"),
            });
        }
        hasher.update(&m_bytes);
        for rel in manifest.rules {
            add_file_to_hash(dir, &rel, &mut hasher, &mut total_bytes)?;
        }
        return Ok(format!("{:x}", hasher.finalize()));
    }

    // Fallback: collect and sort all relative files
    let mut files = Vec::new();
    collect_files(dir, dir, 0, &mut files).map_err(|e| SyncError::CacheIo {
        detail: format!("traversing {}: {e}", dir.display()),
    })?;
    files.sort();

    for rel in files {
        if rel == "manifest.json" {
            continue;
        }
        hasher.update(rel.as_bytes());
        add_file_to_hash(dir, &rel, &mut hasher, &mut total_bytes)?;
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn collect_files(
    base: &Path,
    current: &Path,
    depth: usize,
    out: &mut Vec<String>,
) -> std::io::Result<()> {
    if depth > 128 {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!(
                "cached playbook nesting exceeds 128 levels: {}",
                current.display()
            ),
        ));
    }
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                format!("cached playbook contains a symlink: {}", path.display()),
            ));
        }
        if metadata.is_dir() {
            collect_files(base, &path, depth + 1, out)?;
        } else if metadata.is_file()
            && let Ok(rel) = path.strip_prefix(base)
        {
            let normalized = RepoPath::new(rel).map_err(|error| {
                std::io::Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "invalid cached playbook relative path {}: {error}",
                        rel.display()
                    ),
                )
            })?;
            out.push(normalized.into());
        } else {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                format!(
                    "cached playbook contains a non-regular file: {}",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Prunes cache directories in `cache_root` that are not present in `active_hashes`.
/// Only removes directories whose dirname (archive_sha256) or content_sha256 is unreferenced.
pub fn prune_cache_dirs(
    cache_root: &Path,
    active_hashes: &HashSet<String>,
) -> Result<Vec<String>, SyncError> {
    if !cache_root.exists() {
        return Ok(Vec::new());
    }
    let mut pruned = Vec::new();
    let entries = fs::read_dir(cache_root).map_err(|e| SyncError::CacheIo {
        detail: format!("{}: {e}", cache_root.display()),
    })?;

    for entry in entries {
        let entry = entry.map_err(|e| SyncError::CacheIo {
            detail: format!("reading entry: {e}"),
        })?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().to_string();
        let mut is_active = active_hashes.contains(&dir_name);
        if !is_active && let Ok(meta) = read_cached_manifest(&path) {
            is_active = active_hashes.contains(&meta.archive_sha256)
                || active_hashes.contains(&meta.content_sha256);
        }

        if !is_active {
            fs::remove_dir_all(&path).map_err(|e| SyncError::CacheIo {
                detail: format!("removing {}: {e}", path.display()),
            })?;
            pruned.push(dir_name);
        }
    }

    Ok(pruned)
}

pub const BUNDLE_ARCHIVE_FILE: &str = "bundle.rkyv";
pub const BUNDLE_HASH_FILE: &str = "bundle.sha256";
pub const BUNDLE_FINGERPRINT_FILE: &str = "bundle.fingerprint";

const MAX_BUNDLE_BYTES: u64 = 64 * 1024 * 1024;

/// Header-first view of the locally cached bundle under `.sker/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleCacheState {
    /// `.sker/bundle.rkyv` or `.sker/bundle.sha256` is absent.
    Missing,
    /// The archive exists but cannot be trusted: legacy/incompatible header,
    /// corrupt length, failed payload verification, or sidecar mismatch.
    RebuildRequired {
        reason: String,
    },
    Ready(sker_schema::RuleBundle),
}

/// Reads `.sker/bundle.rkyv` and its hash sidecar, validating the 16-byte header
/// before any `rkyv` access.
pub fn read_cached_bundle(bundle_dir: &Path) -> Result<BundleCacheState, CompileError> {
    let archive_path = bundle_dir.join(BUNDLE_ARCHIVE_FILE);
    let hash_path = bundle_dir.join(BUNDLE_HASH_FILE);
    let Some(bytes) = read_regular_file(&archive_path)? else {
        return Ok(BundleCacheState::Missing);
    };
    let Some(recorded) = read_regular_file(&hash_path)? else {
        return Ok(BundleCacheState::Missing);
    };

    match sker_schema::BundleBinaryHeader::parse_prefix(&bytes) {
        sker_schema::BundleHeaderStatus::LegacyOrMissing => {
            return Ok(BundleCacheState::RebuildRequired {
                reason: "bundle.rkyv has no v0.3 SKER header (legacy v0.2 cache)".into(),
            });
        }
        sker_schema::BundleHeaderStatus::IncompatibleVersion {
            found_format,
            found_schema,
        } => {
            return Ok(BundleCacheState::RebuildRequired {
                reason: format!(
                    "incompatible bundle header (format {found_format}, schema {found_schema})"
                ),
            });
        }
        sker_schema::BundleHeaderStatus::CorruptLength {
            expected_total,
            actual_total,
        } => {
            return Ok(BundleCacheState::RebuildRequired {
                reason: format!(
                    "corrupt bundle length: header declares {expected_total} bytes, file holds {actual_total}"
                ),
            });
        }
        sker_schema::BundleHeaderStatus::Valid(_) => {}
    }

    let bundle = match sker_schema::decode_bundle_with_header(&bytes) {
        Ok(bundle) => bundle,
        Err(error) => {
            return Ok(BundleCacheState::RebuildRequired {
                reason: format!("bundle payload failed verification: {error}"),
            });
        }
    };

    let recorded =
        String::from_utf8(recorded).map_err(|error| CompileError::BundleSerialization {
            detail: format!("invalid {}: {error}", hash_path.display()),
        })?;
    let recorded = sker_schema::HashDigest::new(recorded.trim().to_string()).map_err(|error| {
        CompileError::BundleSerialization {
            detail: format!("invalid {}: {error}", hash_path.display()),
        }
    })?;
    if recorded.as_str() != bundle.bundle_sha256 {
        return Ok(BundleCacheState::RebuildRequired {
            reason: format!(
                "bundle.sha256 sidecar mismatch: recorded {}, bundle holds {}",
                recorded, bundle.bundle_sha256
            ),
        });
    }

    Ok(BundleCacheState::Ready(bundle))
}

fn read_regular_file(path: &Path) -> Result<Option<Vec<u8>>, CompileError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(CompileError::BundleSerialization {
                detail: format!("checking {}: {error}", path.display()),
            });
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(CompileError::BundleSerialization {
            detail: format!("not a regular file: {}", path.display()),
        });
    }
    if metadata.len() > MAX_BUNDLE_BYTES {
        return Err(CompileError::BundleSerialization {
            detail: format!("{} exceeds {MAX_BUNDLE_BYTES} bytes", path.display()),
        });
    }
    fs::read(path)
        .map(Some)
        .map_err(|error| CompileError::BundleSerialization {
            detail: format!("reading {}: {error}", path.display()),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleBinaryHeader, BundleHeaderStatus};

    #[test]
    fn test_content_hash_preserves_manifest_rule_order_and_file_layout_semantics() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("sker_cache_hash_{unique_id}"));
        fs::create_dir_all(root.join("rules")).unwrap();
        let manifest = b"rules:\n  - rules/b.yaml\n  - rules/a.yaml\n";
        fs::write(root.join("sker.yaml"), manifest).unwrap();
        fs::write(root.join("rules/a.yaml"), b"alpha\n").unwrap();
        fs::write(root.join("rules/b.yaml"), b"beta\n").unwrap();

        let mut expected = Sha256::new();
        expected.update(manifest);
        expected.update(b"beta\n");
        expected.update(b"alpha\n");
        assert_eq!(
            compute_directory_content_sha256(&root).unwrap(),
            format!("{:x}", expected.finalize())
        );

        fs::remove_file(root.join("sker.yaml")).unwrap();
        fs::write(root.join("manifest.json"), b"ignored").unwrap();
        let mut expected = Sha256::new();
        expected.update(b"rules/a.yaml");
        expected.update(b"alpha\n");
        expected.update(b"rules/b.yaml");
        expected.update(b"beta\n");
        assert_eq!(
            compute_directory_content_sha256(&root).unwrap(),
            format!("{:x}", expected.finalize())
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_content_hash_rejects_manifest_traversal() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("sker_cache_traversal_{unique_id}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("sker.yaml"), b"rules:\n  - ../outside.yaml\n").unwrap();
        let error = compute_directory_content_sha256(&root).unwrap_err();
        assert!(error.to_string().contains("unsafe cached playbook path"));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn test_content_hash_rejects_manifest_symlink_escape() {
        use std::os::unix::fs::symlink;

        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("sker_cache_symlink_{unique_id}"));
        fs::create_dir_all(&root).unwrap();
        let outside = root.with_file_name(format!("{unique_id}-outside.yaml"));
        fs::write(&outside, b"outside\n").unwrap();
        symlink(&outside, root.join("linked.yaml")).unwrap();
        fs::write(root.join("sker.yaml"), b"rules:\n  - linked.yaml\n").unwrap();
        let error = compute_directory_content_sha256(&root).unwrap_err();
        assert!(error.to_string().contains("not a regular file"));
        fs::remove_file(outside).unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_cache_prune_removes_unreferenced() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let cache_root = std::env::temp_dir().join(format!("sker_cache_test_{unique_id}"));
        fs::create_dir_all(&cache_root).unwrap();

        let dir1 = cache_root.join("hash_active_123");
        let dir2 = cache_root.join("hash_stale_456");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();

        let mut active = HashSet::new();
        active.insert("hash_active_123".to_string());

        let pruned = prune_cache_dirs(&cache_root, &active).unwrap();
        assert_eq!(pruned, vec!["hash_stale_456"]);
        assert!(dir1.exists());
        assert!(!dir2.exists());

        let _ = fs::remove_dir_all(&cache_root);
    }

    fn sample_bundle() -> sker_schema::RuleBundle {
        let digest = sker_schema::compute_bundle_sha256(&[], &[]).expect("empty bundle digest");
        sker_schema::RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: digest.clone(),
            bundle_sha256: digest,
            sources: vec![],
            rules: vec![],
            metadata: sker_schema::BundleMetadata {
                created_at: sker_schema::Timestamp::from_unix_secs(0).expect("epoch"),
                compiler_version: "test".into(),
            },
        }
    }

    fn bundle_dir(label: &str) -> PathBuf {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sker_bundle_header_{label}_{unique_id}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_bundle(dir: &Path, bytes: &[u8], sidecar: &str) {
        fs::write(dir.join(BUNDLE_ARCHIVE_FILE), bytes).unwrap();
        fs::write(dir.join(BUNDLE_HASH_FILE), sidecar).unwrap();
    }

    #[test]
    fn bundle_header_valid_archive_is_ready() {
        let dir = bundle_dir("valid");
        let bundle = sample_bundle();
        let bytes = sker_schema::encode_bundle_with_header(&bundle).unwrap();
        write_bundle(&dir, &bytes, &format!("{}\n", bundle.bundle_sha256));

        match read_cached_bundle(&dir).unwrap() {
            BundleCacheState::Ready(decoded) => assert_eq!(decoded, bundle),
            other => panic!("expected a verified bundle, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_header_legacy_archive_requires_rebuild() {
        let dir = bundle_dir("legacy");
        let bundle = sample_bundle();
        let payload = sker_schema::archive_bundle(&bundle).unwrap();
        assert_eq!(
            BundleBinaryHeader::parse_prefix(payload.as_slice()),
            BundleHeaderStatus::LegacyOrMissing
        );
        write_bundle(
            &dir,
            payload.as_slice(),
            &format!("{}\n", bundle.bundle_sha256),
        );

        match read_cached_bundle(&dir).unwrap() {
            BundleCacheState::RebuildRequired { reason } => assert!(reason.contains("SKER header")),
            other => panic!("expected a rebuild request, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_header_incompatible_version_requires_rebuild() {
        let dir = bundle_dir("incompatible");
        let bundle = sample_bundle();
        let mut bytes = sker_schema::encode_bundle_with_header(&bundle).unwrap();
        bytes[4] = 99;
        write_bundle(&dir, &bytes, &format!("{}\n", bundle.bundle_sha256));

        match read_cached_bundle(&dir).unwrap() {
            BundleCacheState::RebuildRequired { reason } => {
                assert!(reason.contains("incompatible bundle header"), "{reason}");
            }
            other => panic!("expected a rebuild request, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_header_corrupt_length_requires_rebuild() {
        let dir = bundle_dir("corrupt");
        let bundle = sample_bundle();
        let bytes = sker_schema::encode_bundle_with_header(&bundle).unwrap();
        write_bundle(
            &dir,
            &bytes[..bytes.len() - 1],
            &format!("{}\n", bundle.bundle_sha256),
        );

        match read_cached_bundle(&dir).unwrap() {
            BundleCacheState::RebuildRequired { reason } => {
                assert!(reason.contains("corrupt bundle length"), "{reason}");
            }
            other => panic!("expected a rebuild request, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_header_sidecar_mismatch_requires_rebuild() {
        let dir = bundle_dir("sidecar");
        let bundle = sample_bundle();
        let bytes = sker_schema::encode_bundle_with_header(&bundle).unwrap();
        write_bundle(&dir, &bytes, &format!("{}\n", "0".repeat(64)));

        match read_cached_bundle(&dir).unwrap() {
            BundleCacheState::RebuildRequired { reason } => {
                assert!(reason.contains("sidecar mismatch"), "{reason}");
            }
            other => panic!("expected a rebuild request, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_header_absent_archive_is_missing() {
        let dir = bundle_dir("missing");
        assert_eq!(read_cached_bundle(&dir).unwrap(), BundleCacheState::Missing);
        let _ = fs::remove_dir_all(dir);
    }
}
