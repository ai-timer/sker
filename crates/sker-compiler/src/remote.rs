use flate2::read::GzDecoder;
use sker_schema::{CachedArchiveMeta, RemotePlaybookRef, SyncError, SyncReport};
use std::{
    collections::HashSet,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};
use tar::Archive;

use crate::{
    cache::{
        compute_directory_content_sha256, default_cache_dir, prune_cache_dirs,
        read_cached_manifest, write_cached_manifest,
    },
    sources::sha256_hex,
};

/// Resolves the effective download URL for a remote playbook.
/// Handles standard archive URLs as well as GitHub / GitLab repository tag archives.
pub fn resolve_archive_url(source: &RemotePlaybookRef) -> String {
    let url = source.url.trim_end_matches('/');
    if url.ends_with(".tar.gz") || url.ends_with(".tgz") || url.starts_with("file://") {
        return url.to_string();
    }
    if let Some(ref_name) = &source.ref_name {
        if url.contains("github.com") {
            return format!("{url}/archive/refs/tags/{ref_name}.tar.gz");
        }
        if url.contains("gitlab.com") {
            let repo_name = url.rsplit('/').next().unwrap_or("repo");
            return format!("{url}/-/archive/{ref_name}/{repo_name}-{ref_name}.tar.gz");
        }
    }
    url.to_string()
}

/// Unpacks a .tar.gz archive into `dest_dir`.
/// If all entries share a common top-level directory (typical of GitHub/GitLab tag downloads),
/// strips that single prefix so that `sker.yaml` or rule files sit directly at `dest_dir`.
pub fn unpack_tar_gz(archive_bytes: &[u8], dest_dir: &Path) -> Result<(), SyncError> {
    fs::create_dir_all(dest_dir).map_err(|e| SyncError::CacheIo {
        detail: format!("creating {}: {e}", dest_dir.display()),
    })?;

    // First pass: identify if there is a common single root directory
    let cursor = Cursor::new(archive_bytes);
    let gz = GzDecoder::new(cursor);
    let mut archive = Archive::new(gz);

    let mut common_prefix: Option<PathBuf> = None;
    let mut has_entries = false;

    let entries = archive.entries().map_err(|e| SyncError::CacheIo {
        detail: format!("reading tar entries: {e}"),
    })?;

    for entry_res in entries {
        let entry = entry_res.map_err(|e| SyncError::CacheIo {
            detail: format!("reading tar entry: {e}"),
        })?;
        let path = entry.path().map_err(|e| SyncError::CacheIo {
            detail: format!("reading tar entry path: {e}"),
        })?;
        let components: Vec<_> = path.components().collect();
        if components.is_empty() {
            continue;
        }
        has_entries = true;
        let root_comp = PathBuf::from(components[0].as_os_str());
        match &common_prefix {
            None => common_prefix = Some(root_comp),
            Some(prefix) => {
                if prefix != &root_comp {
                    common_prefix = None;
                    break;
                }
            }
        }
    }

    // Second pass: unpack
    let cursor = Cursor::new(archive_bytes);
    let gz = GzDecoder::new(cursor);
    let mut archive = Archive::new(gz);

    let entries = archive.entries().map_err(|e| SyncError::CacheIo {
        detail: format!("unpacking tar: {e}"),
    })?;

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| SyncError::CacheIo {
            detail: format!("unpacking tar entry: {e}"),
        })?;
        let raw_path = entry.path().map_err(|e| SyncError::CacheIo {
            detail: format!("unpacking tar entry path: {e}"),
        })?;

        let relative_path = if let Some(ref prefix) = common_prefix {
            if let Ok(stripped) = raw_path.strip_prefix(prefix) {
                if stripped.as_os_str().is_empty() {
                    continue; // Skip the root directory itself
                }
                stripped.to_path_buf()
            } else {
                raw_path.to_path_buf()
            }
        } else {
            raw_path.to_path_buf()
        };

        let target_path = dest_dir.join(relative_path);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| SyncError::CacheIo {
                detail: format!("creating parent dir {}: {e}", parent.display()),
            })?;
        }

        entry.unpack(&target_path).map_err(|e| SyncError::CacheIo {
            detail: format!("unpacking {}: {e}", target_path.display()),
        })?;
    }

    if !has_entries {
        return Err(SyncError::CacheIo {
            detail: "empty tar.gz archive".into(),
        });
    }

    Ok(())
}

/// Remote playbook syncer backed by pure-Rust HTTP (`ureq`) and content-addressed local caching.
#[derive(Debug, Clone)]
pub struct RemoteSyncer {
    cache_root: PathBuf,
}

impl Default for RemoteSyncer {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteSyncer {
    pub fn new() -> Self {
        Self {
            cache_root: default_cache_dir(),
        }
    }

    pub fn with_cache_dir(cache_root: impl Into<PathBuf>) -> Self {
        Self {
            cache_root: cache_root.into(),
        }
    }

    pub fn cache_root(&self) -> &Path {
        &self.cache_root
    }
}

impl sker_schema::RemotePlaybookSync for RemoteSyncer {
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError> {
        let target_url = resolve_archive_url(source);

        let archive_bytes = if let Some(file_path) = target_url.strip_prefix("file://") {
            if let Some(token_env) = &source.token_env {
                let token = std::env::var(token_env).map_err(|_| SyncError::AuthFailed {
                    source_id: source.source_id.clone(),
                })?;
                if token.trim().is_empty() {
                    return Err(SyncError::AuthFailed {
                        source_id: source.source_id.clone(),
                    });
                }
            }
            fs::read(file_path).map_err(|_| SyncError::Offline)?
        } else {
            let mut req = ureq::get(&target_url);

            // Credentials are ONLY resolved from the environment variable named in `token_env`.
            if let Some(token_env) = &source.token_env {
                let token = std::env::var(token_env).map_err(|_| SyncError::AuthFailed {
                    source_id: source.source_id.clone(),
                })?;
                if token.trim().is_empty() {
                    return Err(SyncError::AuthFailed {
                        source_id: source.source_id.clone(),
                    });
                }
                req = req.header("Authorization", &format!("Bearer {token}"));
            }

            let mut res = req.call().map_err(|err| match err {
                ureq::Error::StatusCode(401) | ureq::Error::StatusCode(403) => {
                    SyncError::AuthFailed {
                        source_id: source.source_id.clone(),
                    }
                }
                _ => SyncError::Offline,
            })?;

            res.body_mut()
                .read_to_vec()
                .map_err(|_| SyncError::Offline)?
        };

        let archive_sha256 = sha256_hex(&archive_bytes);
        let cached_path = self.cache_root.join(&archive_sha256);

        // Unpack archive into content-addressed cache directory
        unpack_tar_gz(&archive_bytes, &cached_path)?;

        // Compute content hash of unpacked files
        let content_sha256 = compute_directory_content_sha256(&cached_path)?;

        let fetched_at = chrono_iso8601();
        let meta = CachedArchiveMeta {
            source_id: source.source_id.clone(),
            url: source.url.clone(),
            ref_name: source.ref_name.clone(),
            archive_sha256: archive_sha256.clone(),
            content_sha256: content_sha256.clone(),
            fetched_at,
        };

        write_cached_manifest(&cached_path, &meta)?;

        Ok(SyncReport {
            source_id: source.source_id.clone(),
            archive_sha256,
            content_sha256,
            updated_lock: true,
            cached_path,
        })
    }

    fn verify_cached(&self, source: &RemotePlaybookRef) -> Result<CachedArchiveMeta, SyncError> {
        if !self.cache_root.exists() {
            return Err(SyncError::Offline);
        }

        // Look for matching cached archive
        let entries = fs::read_dir(&self.cache_root).map_err(|e| SyncError::CacheIo {
            detail: format!("{}: {e}", self.cache_root.display()),
        })?;

        for entry in entries {
            let entry = entry.map_err(|e| SyncError::CacheIo {
                detail: format!("reading cache entry: {e}"),
            })?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Ok(meta) = read_cached_manifest(&path) {
                let matches_source = meta.source_id == source.source_id
                    || (meta.url == source.url && meta.ref_name == source.ref_name);
                if matches_source {
                    // Fail closed if content was modified or corrupted
                    let current_content = compute_directory_content_sha256(&path)?;
                    if current_content != meta.content_sha256 {
                        return Err(SyncError::ArchiveIntegrity {
                            expected: meta.content_sha256,
                            actual: current_content,
                        });
                    }
                    return Ok(meta);
                }
            }
        }

        Err(SyncError::Offline)
    }

    fn prune_cache(&self) -> Result<Vec<String>, SyncError> {
        let mut active_hashes = HashSet::new();

        // Check .sker.lock in current working directory
        let lock_path = Path::new(".sker.lock");
        if lock_path.exists()
            && let Ok(bytes) = fs::read(lock_path)
            && let Ok(lock) = serde_yaml_ng::from_slice::<crate::sources::LockFile>(&bytes)
        {
            for s in lock.sources {
                active_hashes.insert(s.content_hash);
                if let Some(r) = s.remote {
                    active_hashes.insert(r.archive_sha256);
                    active_hashes.insert(r.content_sha256);
                }
            }
        }

        prune_cache_dirs(&self.cache_root, &active_hashes)
    }
}

fn chrono_iso8601() -> String {
    use std::time::SystemTime;
    let duration = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}Z", duration.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use sker_schema::RuleSourceKind;
    use tar::Builder;

    fn create_test_tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut tar = Builder::new(&mut enc);
            for (name, content) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, *name, *content).unwrap();
            }
            tar.finish().unwrap();
        }
        enc.finish().unwrap()
    }

    #[test]
    fn test_resolve_archive_url() {
        let s1 = RemotePlaybookRef {
            source_id: "gh".into(),
            kind: RuleSourceKind::CentralPlaybook,
            url: "https://github.com/my-org/my-playbook".into(),
            ref_name: Some("v1.2.3".into()),
            token_env: None,
            version: None,
            subpath: None,
        };
        assert_eq!(
            resolve_archive_url(&s1),
            "https://github.com/my-org/my-playbook/archive/refs/tags/v1.2.3.tar.gz"
        );

        let s2 = RemotePlaybookRef {
            source_id: "direct".into(),
            kind: RuleSourceKind::CentralPlaybook,
            url: "https://example.com/archive.tar.gz".into(),
            ref_name: None,
            token_env: None,
            version: None,
            subpath: None,
        };
        assert_eq!(
            resolve_archive_url(&s2),
            "https://example.com/archive.tar.gz"
        );
    }

    #[test]
    fn test_unpack_tar_gz_strips_common_prefix() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dest = std::env::temp_dir().join(format!("sker_unpack_test_{unique_id}"));

        let archive = create_test_tar_gz(&[
            (
                "my-repo-1.0.0/sker.yaml",
                b"schema_version: sker.playbook/v1\nplaybook_id: test\nrules: []\n",
            ),
            ("my-repo-1.0.0/rules/rule1.yaml", b"rule content\n"),
        ]);

        unpack_tar_gz(&archive, &dest).unwrap();
        assert!(dest.join("sker.yaml").exists());
        assert!(dest.join("rules/rule1.yaml").exists());

        let _ = fs::remove_dir_all(&dest);
    }
}
