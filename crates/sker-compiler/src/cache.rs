use serde::Deserialize;
use sker_schema::{CachedArchiveMeta, SyncError};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use crate::sources::sha256_hex;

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
        PathBuf::from(".sker/cache/playbooks")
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
    let content = fs::read(&manifest_path).map_err(|e| SyncError::CacheIo {
        detail: format!("{}: {e}", manifest_path.display()),
    })?;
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

/// Computes the content SHA-256 for an unpacked playbook directory.
/// If `sker.yaml` exists, reads the manifest and concatenates manifest bytes + each rule file bytes in order.
/// Otherwise, concatenates all file contents in lexicographical path order.
pub fn compute_directory_content_sha256(dir: &Path) -> Result<String, SyncError> {
    let manifest_path = dir.join("sker.yaml");
    if manifest_path.exists() {
        let m_bytes = fs::read(&manifest_path).map_err(|e| SyncError::CacheIo {
            detail: format!("reading {}: {e}", manifest_path.display()),
        })?;
        let manifest: PlaybookManifest =
            serde_yaml_ng::from_slice(&m_bytes).map_err(|e| SyncError::CacheIo {
                detail: format!("parsing {}: {e}", manifest_path.display()),
            })?;
        let mut all_bytes = m_bytes;
        for rel in manifest.rules {
            let r_path = dir.join(&rel);
            let r_content = fs::read(&r_path).map_err(|e| SyncError::CacheIo {
                detail: format!("reading {}: {e}", r_path.display()),
            })?;
            all_bytes.extend_from_slice(&r_content);
        }
        return Ok(sha256_hex(&all_bytes));
    }

    // Fallback: collect and sort all relative files
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files).map_err(|e| SyncError::CacheIo {
        detail: format!("traversing {}: {e}", dir.display()),
    })?;
    files.sort();

    let mut all_bytes = Vec::new();
    for rel in files {
        if rel == "manifest.json" {
            continue;
        }
        let full = dir.join(&rel);
        let content = fs::read(&full).map_err(|e| SyncError::CacheIo {
            detail: format!("reading {}: {e}", full.display()),
        })?;
        all_bytes.extend_from_slice(rel.as_bytes());
        all_bytes.extend_from_slice(&content);
    }
    Ok(sha256_hex(&all_bytes))
}

fn collect_files(base: &Path, current: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    if current.is_dir() {
        for entry in fs::read_dir(current)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                collect_files(base, &path, out)?;
            } else if path.is_file()
                && let Ok(rel) = path.strip_prefix(base)
            {
                out.push(rel.to_string_lossy().to_string());
            }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
