use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use sker_schema::{
    CachedArchiveMeta, CompileError, HashDigest, RemoteLock, RemotePlaybookRef, SyncError,
    SyncReport, Timestamp, file_url_to_path, normalize_repo_path,
};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tar::Archive;

const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ARCHIVE_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 10_000;
const MAX_ARCHIVE_PATH_BYTES: usize = 4096;
const MAX_ARCHIVE_PATH_COMPONENTS: usize = 128;
const STREAM_BUFFER_BYTES: usize = 64 * 1024;
static TEMP_ARCHIVE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy)]
struct ExtractionLimits {
    max_entry_bytes: u64,
    max_total_bytes: u64,
    max_entries: usize,
}

impl Default for ExtractionLimits {
    fn default() -> Self {
        Self {
            max_entry_bytes: MAX_ARCHIVE_ENTRY_BYTES,
            max_total_bytes: MAX_UNPACKED_BYTES,
            max_entries: MAX_ARCHIVE_ENTRIES,
        }
    }
}

use crate::cache::{
    compute_directory_content_sha256, default_cache_dir, prune_cache_dirs, read_cached_manifest,
    write_cached_manifest,
};

fn request_agent() -> Result<ureq::Agent, SyncError> {
    let mut tls = ureq::tls::TlsConfig::builder().build();
    if let Ok(ca_file) = std::env::var("SKER_TLS_CA_FILE")
        && !ca_file.trim().is_empty()
    {
        let pem = fs::read_to_string(ca_file.trim()).map_err(|error| SyncError::CacheIo {
            detail: format!("reading SKER_TLS_CA_FILE: {error}"),
        })?;
        let certificate = ureq::tls::Certificate::from_pem(pem.as_bytes()).map_err(|error| {
            SyncError::CacheIo {
                detail: format!("parsing SKER_TLS_CA_FILE: {error}"),
            }
        })?;
        tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::new_with_certs(&[certificate]))
            .build();
    }
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .build()
        .new_agent())
}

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
    unpack_tar_gz_from_reader(Cursor::new(archive_bytes), dest_dir)
}

fn normalize_archive_path(path: &Path) -> Result<String, SyncError> {
    if path
        .components()
        .all(|component| matches!(component, Component::CurDir))
    {
        return Ok(String::new());
    }
    let raw = path.to_str().ok_or_else(|| SyncError::CacheIo {
        detail: "archive entry path is not valid UTF-8".into(),
    })?;
    let normalized = normalize_repo_path(raw).map_err(|error| SyncError::CacheIo {
        detail: format!("unsafe archive entry path {raw:?}: {error}"),
    })?;
    if raw.len() > MAX_ARCHIVE_PATH_BYTES
        || normalized.split('/').count() > MAX_ARCHIVE_PATH_COMPONENTS
    {
        return Err(SyncError::CacheIo {
            detail: format!("archive entry path is too long: {raw:?}"),
        });
    }
    Ok(normalized)
}

fn ensure_archive_directory(path: &Path) -> Result<(), SyncError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(SyncError::CacheIo {
            detail: format!("archive destination contains a symlink: {}", path.display()),
        }),
        Ok(metadata) if !metadata.is_dir() => Err(SyncError::CacheIo {
            detail: format!("archive destination is not a directory: {}", path.display()),
        }),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| SyncError::CacheIo {
                detail: format!("creating archive directory {}: {error}", path.display()),
            })?;
            Ok(())
        }
        Err(error) => Err(SyncError::CacheIo {
            detail: format!("checking archive directory {}: {error}", path.display()),
        }),
    }
}

fn safe_archive_target(
    dest_dir: &Path,
    relative_path: &str,
    is_directory: bool,
) -> Result<PathBuf, SyncError> {
    let relative_path = normalize_repo_path(relative_path).map_err(|error| SyncError::CacheIo {
        detail: format!("unsafe archive output path {relative_path:?}: {error}"),
    })?;
    let components: Vec<_> = Path::new(&relative_path).components().collect();
    let (last, parents) = components.split_last().ok_or_else(|| SyncError::CacheIo {
        detail: "archive entry has an empty output path".into(),
    })?;
    let mut target = dest_dir.to_path_buf();
    ensure_archive_directory(dest_dir)?;
    for component in parents {
        target.push(component.as_os_str());
        ensure_archive_directory(&target)?;
    }
    target.push(last.as_os_str());

    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(SyncError::CacheIo {
                detail: format!("archive destination is a symlink: {}", target.display()),
            });
        }
        Ok(metadata) if metadata.is_dir() != is_directory => {
            return Err(SyncError::CacheIo {
                detail: format!(
                    "archive destination has conflicting type: {}",
                    target.display()
                ),
            });
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(SyncError::CacheIo {
                detail: format!("checking archive destination {}: {error}", target.display()),
            });
        }
    }
    Ok(target)
}

/// Unpacks from a seekable stream without materializing the compressed archive.
fn unpack_tar_gz_from_reader<R: Read + Seek>(reader: R, dest_dir: &Path) -> Result<(), SyncError> {
    unpack_tar_gz_from_reader_with_limits(reader, dest_dir, ExtractionLimits::default())
}

fn unpack_tar_gz_from_reader_with_limits<R: Read + Seek>(
    reader: R,
    dest_dir: &Path,
    limits: ExtractionLimits,
) -> Result<(), SyncError> {
    fs::create_dir_all(dest_dir).map_err(|e| SyncError::CacheIo {
        detail: format!("creating {}: {e}", dest_dir.display()),
    })?;
    ensure_archive_directory(dest_dir)?;

    let mut common_prefix: Option<String> = None;
    let mut has_entries = false;
    let mut has_nested_entry = false;
    let mut reader = {
        let gz = GzDecoder::new(reader);
        let mut archive = Archive::new(gz);
        let entries = archive.entries().map_err(|e| SyncError::CacheIo {
            detail: format!("reading tar entries: {e}"),
        })?;
        let mut entry_count = 0usize;
        let mut declared_bytes = 0u64;

        for entry_res in entries {
            entry_count += 1;
            if entry_count > limits.max_entries {
                return Err(SyncError::CacheIo {
                    detail: format!("archive exceeds {} entries", limits.max_entries),
                });
            }
            let entry = entry_res.map_err(|e| SyncError::CacheIo {
                detail: format!("reading tar entry: {e}"),
            })?;
            let entry_type = entry.header().entry_type();
            if !entry_type.is_file() && !entry_type.is_dir() {
                return Err(SyncError::CacheIo {
                    detail: "archive contains a link or unsupported entry type".into(),
                });
            }
            let size = entry.size();
            if size > limits.max_entry_bytes {
                return Err(SyncError::CacheIo {
                    detail: format!("archive entry exceeds {} bytes", limits.max_entry_bytes),
                });
            }
            declared_bytes =
                declared_bytes
                    .checked_add(size)
                    .ok_or_else(|| SyncError::CacheIo {
                        detail: "archive decompressed size overflow".into(),
                    })?;
            if declared_bytes > limits.max_total_bytes {
                return Err(SyncError::CacheIo {
                    detail: format!("archive exceeds {} unpacked bytes", limits.max_total_bytes),
                });
            }
            let path = entry.path().map_err(|e| SyncError::CacheIo {
                detail: format!("reading tar entry path: {e}"),
            })?;
            let normalized = normalize_archive_path(path.as_ref())?;
            if normalized.is_empty() {
                continue;
            }
            has_entries = true;
            has_nested_entry |= normalized.contains('/');
            let root_comp = normalized.split('/').next().unwrap_or_default();
            match &common_prefix {
                None => common_prefix = Some(root_comp.to_owned()),
                Some(prefix) if prefix == root_comp => {}
                Some(_) => {
                    common_prefix = None;
                    break;
                }
            }
        }

        if !has_nested_entry {
            common_prefix = None;
        }
        archive.into_inner().into_inner()
    };

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| SyncError::CacheIo {
            detail: format!("rewinding tar.gz archive: {e}"),
        })?;

    let gz = GzDecoder::new(reader);
    let mut archive = Archive::new(gz);
    let entries = archive.entries().map_err(|e| SyncError::CacheIo {
        detail: format!("unpacking tar: {e}"),
    })?;
    let mut entry_count = 0usize;
    let mut actual_bytes = 0u64;

    for entry_res in entries {
        entry_count += 1;
        if entry_count > limits.max_entries {
            return Err(SyncError::CacheIo {
                detail: format!("archive exceeds {} entries", limits.max_entries),
            });
        }
        let mut entry = entry_res.map_err(|e| SyncError::CacheIo {
            detail: format!("unpacking tar entry: {e}"),
        })?;
        let raw_path = entry.path().map_err(|e| SyncError::CacheIo {
            detail: format!("unpacking tar entry path: {e}"),
        })?;
        let normalized = normalize_archive_path(raw_path.as_ref())?;
        if normalized.is_empty() {
            continue;
        }
        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(SyncError::CacheIo {
                detail: format!(
                    "archive entry '{}' is not a regular file or directory",
                    raw_path.display()
                ),
            });
        }
        if entry.size() > limits.max_entry_bytes {
            return Err(SyncError::CacheIo {
                detail: format!("archive entry exceeds {} bytes", limits.max_entry_bytes),
            });
        }

        let relative_path = if let Some(ref prefix) = common_prefix {
            if normalized == *prefix {
                continue;
            }
            normalized
                .strip_prefix(prefix)
                .and_then(|path| path.strip_prefix('/'))
                .unwrap_or(&normalized)
                .to_owned()
        } else {
            normalized
        };

        let target_path = safe_archive_target(dest_dir, &relative_path, entry_type.is_dir())?;
        if entry_type.is_dir() {
            if !target_path.exists() {
                fs::create_dir(&target_path).map_err(|error| SyncError::CacheIo {
                    detail: format!(
                        "creating archive directory {}: {error}",
                        target_path.display()
                    ),
                })?;
            }
        } else {
            write_archive_file(&mut entry, &target_path, limits, &mut actual_bytes)?;
        }
    }

    if !has_entries {
        return Err(SyncError::CacheIo {
            detail: "empty tar.gz archive".into(),
        });
    }

    Ok(())
}

fn write_archive_file<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    target_path: &Path,
    limits: ExtractionLimits,
    total_bytes: &mut u64,
) -> Result<(), SyncError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target_path)
        .map_err(|error| SyncError::CacheIo {
            detail: format!("creating archive file {}: {error}", target_path.display()),
        })?;
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];
    let mut file_bytes = 0u64;
    let result = (|| {
        loop {
            let read = match entry.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(SyncError::CacheIo {
                        detail: format!("reading archive entry {}: {error}", target_path.display()),
                    });
                }
            };
            file_bytes = file_bytes
                .checked_add(read as u64)
                .ok_or_else(|| SyncError::CacheIo {
                    detail: "archive entry size overflow".into(),
                })?;
            if file_bytes > limits.max_entry_bytes {
                return Err(SyncError::CacheIo {
                    detail: format!("archive entry exceeds {} bytes", limits.max_entry_bytes),
                });
            }
            *total_bytes =
                total_bytes
                    .checked_add(read as u64)
                    .ok_or_else(|| SyncError::CacheIo {
                        detail: "archive decompressed size overflow".into(),
                    })?;
            if *total_bytes > limits.max_total_bytes {
                return Err(SyncError::CacheIo {
                    detail: format!("archive exceeds {} unpacked bytes", limits.max_total_bytes),
                });
            }
            file.write_all(&buffer[..read])
                .map_err(|error| SyncError::CacheIo {
                    detail: format!("writing archive file {}: {error}", target_path.display()),
                })?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(target_path);
    }
    result
}

#[derive(Debug)]
struct TempArchive {
    path: PathBuf,
    file: Option<File>,
    sha256: String,
    published: bool,
}

impl TempArchive {
    fn sync(&mut self) -> Result<(), SyncError> {
        if let Some(file) = self.file.as_mut() {
            file.sync_all().map_err(|e| SyncError::CacheIo {
                detail: format!("syncing temporary archive {}: {e}", self.path.display()),
            })?;
        }
        Ok(())
    }

    fn commit(mut self, target_path: &Path) -> Result<(), SyncError> {
        self.sync()?;
        fs::rename(&self.path, target_path).map_err(|e| SyncError::CacheIo {
            detail: format!(
                "publishing temporary archive {} to {}: {e}",
                self.path.display(),
                target_path.display()
            ),
        })?;
        self.published = true;
        Ok(())
    }
}

impl Drop for TempArchive {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug)]
struct TempDirectory {
    path: PathBuf,
    published: bool,
}

impl TempDirectory {
    fn commit(mut self, target_path: &Path) -> Result<(), SyncError> {
        fs::rename(&self.path, target_path).map_err(|error| SyncError::CacheIo {
            detail: format!(
                "publishing staged playbook {} to {}: {error}",
                self.path.display(),
                target_path.display()
            ),
        })?;
        self.published = true;
        Ok(())
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn create_temp_directory(cache_root: &Path) -> Result<TempDirectory, SyncError> {
    fs::create_dir_all(cache_root).map_err(|error| SyncError::CacheIo {
        detail: format!("creating archive cache {}: {error}", cache_root.display()),
    })?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..128 {
        let sequence = TEMP_ARCHIVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = cache_root.join(format!(
            ".stage-{}.{timestamp}.{sequence}.tmp",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => {
                let staging = TempDirectory {
                    path,
                    published: false,
                };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&staging.path, fs::Permissions::from_mode(0o700)).map_err(
                        |error| SyncError::CacheIo {
                            detail: format!(
                                "securing staging directory {}: {error}",
                                staging.path.display()
                            ),
                        },
                    )?;
                }
                return Ok(staging);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("creating staging directory {}: {error}", path.display()),
                });
            }
        }
    }
    Err(SyncError::CacheIo {
        detail: format!(
            "could not allocate a unique staging directory in {}",
            cache_root.display()
        ),
    })
}

fn create_temp_archive(cache_root: &Path) -> Result<TempArchive, SyncError> {
    fs::create_dir_all(cache_root).map_err(|e| SyncError::CacheIo {
        detail: format!("creating archive cache {}: {e}", cache_root.display()),
    })?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for _ in 0..128 {
        let sequence = TEMP_ARCHIVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = cache_root.join(format!(
            ".archive-{}.{timestamp}.{sequence}.tmp",
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => {
                return Ok(TempArchive {
                    path,
                    file: Some(file),
                    sha256: String::new(),
                    published: false,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(SyncError::CacheIo {
                    detail: format!("creating temporary archive {}: {e}", path.display()),
                });
            }
        }
    }

    Err(SyncError::CacheIo {
        detail: format!(
            "could not allocate a unique temporary archive in {}",
            cache_root.display()
        ),
    })
}

fn archive_size_error(url: &str, max_bytes: usize) -> SyncError {
    SyncError::CacheIo {
        detail: format!("remote archive from {url} exceeds maximum size of {max_bytes} bytes"),
    }
}

fn download_archive_to_temp<R: Read>(
    mut reader: R,
    cache_root: &Path,
    url: &str,
    max_bytes: usize,
) -> Result<TempArchive, SyncError> {
    let stop_at = (max_bytes as u64)
        .checked_add(1)
        .ok_or_else(|| SyncError::CacheIo {
            detail: format!("maximum archive size for {url} is too large"),
        })?;
    let mut archive = create_temp_archive(cache_root)?;
    let file = archive
        .file
        .as_mut()
        .expect("newly created temporary archive has an open file");
    let mut hasher = Sha256::new();
    let mut total_bytes = 0u64;
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];

    loop {
        let bytes_read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(bytes_read) => bytes_read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading response from {url}: {e}"),
                });
            }
        };
        total_bytes = total_bytes
            .checked_add(bytes_read as u64)
            .ok_or_else(|| archive_size_error(url, max_bytes))?;
        if total_bytes >= stop_at {
            return Err(archive_size_error(url, max_bytes));
        }

        hasher.update(&buffer[..bytes_read]);
        file.write_all(&buffer[..bytes_read])
            .map_err(|e| SyncError::CacheIo {
                detail: format!("writing temporary archive {}: {e}", archive.path.display()),
            })?;
    }

    archive.sha256 = format!("{:x}", hasher.finalize());
    Ok(archive)
}

fn verify_archive_file(path: &Path, expected_sha256: &str) -> Result<(), SyncError> {
    let mut file = File::open(path).map_err(|error| SyncError::CacheIo {
        detail: format!("opening temporary archive {}: {error}", path.display()),
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];
    let mut total_bytes = 0usize;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("verifying temporary archive {}: {error}", path.display()),
                });
            }
        };
        total_bytes = total_bytes
            .checked_add(read)
            .ok_or_else(|| archive_size_error("temporary archive", MAX_ARCHIVE_BYTES))?;
        if total_bytes > MAX_ARCHIVE_BYTES {
            return Err(archive_size_error("temporary archive", MAX_ARCHIVE_BYTES));
        }
        hasher.update(&buffer[..read]);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected_sha256 {
        return Err(SyncError::ArchiveIntegrity {
            expected: expected_sha256.to_string(),
            actual,
        });
    }
    Ok(())
}

/// Remote playbook syncer backed by pure-Rust HTTP (`ureq`) and content-addressed local caching.
#[derive(Debug, Clone)]
pub struct RemoteSyncer {
    cache_root: PathBuf,
    repo_root: Option<PathBuf>,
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
            repo_root: None,
        }
    }

    pub fn with_cache_dir(cache_root: impl Into<PathBuf>) -> Self {
        Self {
            cache_root: cache_root.into(),
            repo_root: None,
        }
    }

    pub fn with_repo_root(cache_root: impl Into<PathBuf>, repo_root: impl Into<PathBuf>) -> Self {
        Self {
            cache_root: cache_root.into(),
            repo_root: Some(repo_root.into()),
        }
    }

    pub fn cache_root(&self) -> &Path {
        &self.cache_root
    }

    pub fn prune_cache_for(&self, repo_root: &Path) -> Result<Vec<String>, SyncError> {
        let mut active_hashes = HashSet::new();

        let lock_path = repo_root.join(".sker.lock");
        if lock_path.exists() {
            let bytes = fs::read(&lock_path).map_err(|e| SyncError::CacheIo {
                detail: format!("reading {}: {e}", lock_path.display()),
            })?;
            let lock: crate::sources::LockFile =
                serde_yaml_ng::from_slice(&bytes).map_err(|e| SyncError::CacheIo {
                    detail: format!("parsing {}: {e}", lock_path.display()),
                })?;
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

impl sker_schema::RemotePlaybookSync for RemoteSyncer {
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError> {
        let target_url = resolve_archive_url(source);

        let mut archive = if let Some(file_path) = file_url_to_path(&target_url) {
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
            let file = File::open(&file_path).map_err(|e| SyncError::CacheIo {
                detail: format!("reading local archive {}: {e}", file_path.display()),
            })?;
            download_archive_to_temp(file, &self.cache_root, &target_url, MAX_ARCHIVE_BYTES)?
        } else {
            let mut req = request_agent()?.get(&target_url);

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
                ureq::Error::StatusCode(code) => SyncError::CacheIo {
                    detail: format!("HTTP {code} fetching {target_url}"),
                },
                _ => SyncError::Offline,
            })?;

            download_archive_to_temp(
                res.body_mut().as_reader(),
                &self.cache_root,
                &target_url,
                MAX_ARCHIVE_BYTES,
            )?
        };

        archive.sync()?;
        verify_archive_file(&archive.path, &archive.sha256)?;
        let archive_sha256 = archive.sha256.clone();
        let archive_path = self.cache_root.join(format!("{archive_sha256}.tar.gz"));
        let cached_path = self.cache_root.join(&archive_sha256);
        let staging = create_temp_directory(&self.cache_root)?;
        let staged_content = &staging.path;
        let archive_file = File::open(&archive.path).map_err(|e| SyncError::CacheIo {
            detail: format!("opening cached archive {}: {e}", archive.path.display()),
        })?;
        unpack_tar_gz_from_reader(archive_file, staged_content)?;

        let content_sha256 = compute_directory_content_sha256(staged_content)?;
        let meta = CachedArchiveMeta {
            source_id: source.source_id.clone(),
            url: source.url.clone(),
            ref_name: source.ref_name.clone(),
            archive_sha256: archive_sha256.clone(),
            content_sha256: content_sha256.clone(),
            fetched_at: Timestamp::now(),
        };
        write_cached_manifest(staged_content, &meta)?;

        archive.commit(&archive_path)?;
        match fs::symlink_metadata(&cached_path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(SyncError::CacheIo {
                    detail: format!(
                        "cache destination is not a real directory: {}",
                        cached_path.display()
                    ),
                });
            }
            Ok(_) => {
                let current_content = compute_directory_content_sha256(&cached_path)?;
                if current_content != content_sha256 {
                    return Err(SyncError::ArchiveIntegrity {
                        expected: content_sha256,
                        actual: current_content,
                    });
                }
                write_cached_manifest(&cached_path, &meta)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                staging.commit(&cached_path)?;
            }
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!(
                        "checking cache destination {}: {error}",
                        cached_path.display()
                    ),
                });
            }
        }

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
        let root = match &self.repo_root {
            Some(r) => r.clone(),
            None => std::env::current_dir().map_err(|e| SyncError::CacheIo {
                detail: format!("resolving current working directory: {e}"),
            })?,
        };
        self.prune_cache_for(&root)
    }
}

/// Read-only view over the playbook cache used to satisfy `.sker.lock` remote entries.
///
/// Hydration never rewrites `.sker.lock`: a fetched archive is only accepted when
/// its hashes match the ones already pinned by the lock file.
pub struct HydrationContext<'a> {
    syncer: &'a RemoteSyncer,
    allow_hydration: bool,
}

impl<'a> HydrationContext<'a> {
    pub fn new(syncer: &'a RemoteSyncer, allow_hydration: bool) -> Self {
        Self {
            syncer,
            allow_hydration,
        }
    }

    pub fn cache_root(&self) -> &Path {
        self.syncer.cache_root()
    }
}

/// Returns the cached directory for `lock` plus whether it had to be fetched.
///
/// A cache hit is re-verified against the pinned content hash; a miss triggers a
/// sync that must reproduce both pinned hashes exactly.
pub fn ensure_locked_remote_cached(
    context: &HydrationContext<'_>,
    reference: &RemotePlaybookRef,
    lock: &RemoteLock,
) -> Result<(PathBuf, bool), CompileError> {
    let archive_digest = HashDigest::new(lock.archive_sha256.clone()).map_err(|error| {
        CompileError::LockMismatch {
            source_id: format!(
                "'{}' has an invalid locked archive hash: {error}",
                reference.source_id
            ),
        }
    })?;
    let cached_path = context.cache_root().join(archive_digest.as_str());

    match fs::symlink_metadata(&cached_path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(CompileError::SourceUnavailable {
                source_id: format!(
                    "'{}' cache entry is not a real directory: {}",
                    reference.source_id,
                    cached_path.display()
                ),
            });
        }
        Ok(_) => {
            let actual = compute_directory_content_sha256(&cached_path).map_err(|error| {
                CompileError::SourceUnavailable {
                    source_id: format!("'{}': {error}", reference.source_id),
                }
            })?;
            if actual != lock.content_sha256 {
                return Err(CompileError::LockMismatch {
                    source_id: format!(
                        "'{}' cached content does not match .sker.lock (locked {}, cached {}); run `sker sync` to update the lock",
                        reference.source_id, lock.content_sha256, actual
                    ),
                });
            }
            return Ok((cached_path, false));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CompileError::SourceUnavailable {
                source_id: format!(
                    "'{}' checking cache entry {}: {error}",
                    reference.source_id,
                    cached_path.display()
                ),
            });
        }
    }

    if !context.allow_hydration {
        return Err(CompileError::OfflineHydration {
            source_id: reference.source_id.clone(),
            detail: "remote playbook is not cached and hydration is disabled; run `sker sync`"
                .into(),
        });
    }

    let report = sker_schema::RemotePlaybookSync::sync(context.syncer, reference)
        .map_err(|error| map_sync_error(&reference.source_id, error))?;
    if report.archive_sha256 != lock.archive_sha256 {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{}' fetched archive does not match .sker.lock (locked {}, fetched {}); run `sker sync` to update the lock",
                reference.source_id, lock.archive_sha256, report.archive_sha256
            ),
        });
    }
    if report.content_sha256 != lock.content_sha256 {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{}' fetched content does not match .sker.lock (locked {}, fetched {}); run `sker sync` to update the lock",
                reference.source_id, lock.content_sha256, report.content_sha256
            ),
        });
    }
    Ok((report.cached_path, true))
}

fn map_sync_error(source_id: &str, error: SyncError) -> CompileError {
    match error {
        SyncError::Offline => CompileError::OfflineHydration {
            source_id: source_id.to_string(),
            detail: "remote playbook is not cached and the network is unreachable; run `sker sync` while online".into(),
        },
        SyncError::AuthFailed { .. } => CompileError::SourceUnavailable {
            source_id: format!(
                "'{source_id}' authentication failed; check the credential environment variable named by token_env"
            ),
        },
        SyncError::ArchiveIntegrity { expected, actual } => CompileError::LockMismatch {
            source_id: format!(
                "'{source_id}' archive integrity mismatch (expected {expected}, got {actual})"
            ),
        },
        SyncError::LockMismatch { expected, actual } => CompileError::LockMismatch {
            source_id: format!("'{source_id}' lock mismatch (expected {expected}, got {actual})"),
        },
        other => CompileError::SourceUnavailable {
            source_id: format!("'{source_id}': {other}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use sker_schema::{RemotePlaybookSync, RuleSourceKind};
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

    fn create_raw_path_tar_gz(name: &str, content: &[u8]) -> Vec<u8> {
        use std::io::Write as _;

        let mut header = tar::Header::new_old();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_path("placeholder").unwrap();
        header.set_cksum();
        let mut bytes = header.as_bytes().to_vec();
        bytes[..100].fill(0);
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        bytes[148..156].fill(b' ');
        let checksum: u64 = bytes.iter().map(|byte| u64::from(*byte)).sum();
        let checksum_field = format!("{checksum:06o}\0 ");
        bytes[148..156].copy_from_slice(checksum_field.as_bytes());

        let mut tar = Vec::new();
        tar.extend_from_slice(&bytes);
        tar.extend_from_slice(content);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
        tar.resize(tar.len() + 1024, 0);

        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }

    fn create_link_tar_gz(entry_type: tar::EntryType, name: &str, target: &str) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut tar = Builder::new(&mut enc);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(entry_type);
            header.set_size(0);
            header.set_mode(0o644);
            header.set_link_name(target).unwrap();
            header.set_cksum();
            tar.append_data(&mut header, name, &[] as &[u8]).unwrap();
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

    #[test]
    fn test_unpack_tar_gz_rejects_traversal_and_links() {
        for path in [
            "../outside.txt",
            "repo/../../outside.txt",
            "C:\\outside.txt",
        ] {
            let root = test_dir("archive-traversal");
            let dest = root.join("dest");
            let archive = create_raw_path_tar_gz(path, b"unsafe\n");

            let error = unpack_tar_gz(&archive, &dest).unwrap_err();
            assert!(matches!(
                error,
                SyncError::CacheIo { ref detail } if detail.contains("unsafe archive entry path")
            ));
            assert!(!root.join("outside.txt").exists());
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
            let _ = fs::remove_dir_all(root);
        }

        for entry_type in [tar::EntryType::Symlink, tar::EntryType::Link] {
            let root = test_dir("archive-link");
            let dest = root.join("dest");
            let archive = create_link_tar_gz(entry_type, "repo/link", "../../outside.txt");

            let error = unpack_tar_gz(&archive, &dest).unwrap_err();
            assert!(matches!(
                error,
                SyncError::CacheIo { ref detail } if detail.contains("link or unsupported entry type")
            ));
            assert!(!dest.join("link").exists());
            let _ = fs::remove_dir_all(root);
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_unpack_tar_gz_rejects_symlinked_destination_parent() {
        use std::os::unix::fs::symlink;

        let root = test_dir("archive-symlink-parent");
        let dest = root.join("dest");
        let outside = root.join("outside");
        fs::create_dir_all(&dest).unwrap();
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, dest.join("rules")).unwrap();
        let archive = create_test_tar_gz(&[("repo/rules/rule.yaml", b"unsafe\n")]);

        let error = unpack_tar_gz(&archive, &dest).unwrap_err();
        assert!(matches!(
            error,
            SyncError::CacheIo { ref detail } if detail.contains("contains a symlink")
        ));
        assert!(!outside.join("rules/rule.yaml").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_unpack_tar_gz_preserves_single_top_level_file() {
        let root = test_dir("archive-single-file");
        let dest = root.join("dest");
        let archive = create_test_tar_gz(&[("sker.yaml", b"rules: []\n")]);

        unpack_tar_gz(&archive, &dest).unwrap();
        assert_eq!(fs::read(dest.join("sker.yaml")).unwrap(), b"rules: []\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_unpack_tar_gz_enforces_entry_count_and_byte_limits() {
        let limits = ExtractionLimits {
            max_entry_bytes: 4,
            max_total_bytes: 8,
            max_entries: 3,
        };
        let root = test_dir("archive-limits");
        let archive = create_test_tar_gz(&[("repo/a", b"1234"), ("repo/b", b"5678")]);
        unpack_tar_gz_from_reader_with_limits(Cursor::new(archive), &root.join("ok"), limits)
            .unwrap();
        assert_eq!(fs::read(root.join("ok/a")).unwrap(), b"1234");
        assert_eq!(fs::read(root.join("ok/b")).unwrap(), b"5678");

        let cases = [
            (
                create_test_tar_gz(&[("repo/a", b"12345")]),
                "entry exceeds 4 bytes",
            ),
            (
                create_test_tar_gz(&[("repo/a", b"1234"), ("repo/b", b"5678"), ("repo/c", b"90")]),
                "exceeds 8 unpacked bytes",
            ),
            (
                create_test_tar_gz(&[
                    ("repo/a", b"1"),
                    ("repo/b", b"2"),
                    ("repo/c", b"3"),
                    ("repo/d", b"4"),
                ]),
                "exceeds 3 entries",
            ),
        ];
        for (index, (archive, expected)) in cases.into_iter().enumerate() {
            let dest = root.join(format!("rejected-{index}"));
            let error = unpack_tar_gz_from_reader_with_limits(Cursor::new(archive), &dest, limits)
                .unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert!(!dest.join("a").exists());
            assert!(!dest.join("b").exists());
            assert!(!dest.join("c").exists());
            assert!(!dest.join("d").exists());
        }
        let _ = fs::remove_dir_all(root);
    }

    fn remote_test_source(url: String) -> RemotePlaybookRef {
        RemotePlaybookRef {
            source_id: "archive-test".into(),
            kind: RuleSourceKind::CentralPlaybook,
            url,
            ref_name: None,
            token_env: None,
            version: None,
            subpath: None,
        }
    }

    #[test]
    fn test_sync_does_not_publish_archive_or_cache_before_extraction_validation() {
        let root = test_dir("archive-staged-failure");
        fs::create_dir_all(&root).unwrap();
        let cache = root.join("cache");
        let source_path = root.join("unsafe.tar.gz");
        let archive = create_raw_path_tar_gz("../outside.yaml", b"unsafe\n");
        fs::write(&source_path, &archive).unwrap();
        let archive_sha256 = format!("{:x}", Sha256::digest(&archive));
        let syncer = RemoteSyncer::with_cache_dir(&cache);

        let error = syncer
            .sync(&remote_test_source(sker_schema::path_to_file_url(
                &source_path,
            )))
            .unwrap_err();
        assert!(error.to_string().contains("unsafe archive entry path"));
        assert!(!cache.join(format!("{archive_sha256}.tar.gz")).exists());
        assert!(!cache.join(&archive_sha256).exists());
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_sync_publishes_verified_archive_and_cache() {
        let root = test_dir("archive-staged-success");
        fs::create_dir_all(&root).unwrap();
        let cache = root.join("cache");
        let source_path = root.join("safe.tar.gz");
        let archive = create_test_tar_gz(&[
            (
                "repo/sker.yaml",
                b"schema_version: sker.playbook/v1\nplaybook_id: test\nrules: []\n",
            ),
            ("repo/rules/rule.yaml", b"rule content\n"),
        ]);
        fs::write(&source_path, &archive).unwrap();
        let archive_sha256 = format!("{:x}", Sha256::digest(&archive));
        let source = remote_test_source(sker_schema::path_to_file_url(&source_path));
        let syncer = RemoteSyncer::with_cache_dir(&cache);

        let report = syncer.sync(&source).unwrap();
        assert_eq!(report.archive_sha256, archive_sha256);
        assert_eq!(report.cached_path, cache.join(&archive_sha256));
        assert!(cache.join(format!("{archive_sha256}.tar.gz")).exists());
        assert!(report.cached_path.join("sker.yaml").exists());
        assert!(report.cached_path.join("rules/rule.yaml").exists());
        assert!(report.cached_path.join("manifest.json").exists());
        assert_eq!(
            syncer.verify_cached(&source).unwrap().content_sha256,
            report.content_sha256
        );
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 2);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hydration_fetches_locked_archive_then_serves_from_cache() {
        let root = test_dir("hydration-online");
        fs::create_dir_all(&root).unwrap();
        let archive = create_test_tar_gz(&[
            (
                "repo/sker.yaml",
                b"schema_version: sker.playbook/v1\nplaybook_id: hydrated\nrules:\n  - rules/rule.yaml\n",
            ),
            ("repo/rules/rule.yaml", b"rule content\n"),
        ]);
        let archive_path = root.join("playbook.tar.gz");
        fs::write(&archive_path, &archive).unwrap();
        let reference = remote_test_source(sker_schema::path_to_file_url(&archive_path));

        let probe = RemoteSyncer::with_cache_dir(root.join("probe-cache"));
        let report = sker_schema::RemotePlaybookSync::sync(&probe, &reference).unwrap();
        let lock = RemoteLock {
            url: reference.url.clone(),
            ref_name: None,
            archive_sha256: report.archive_sha256.clone(),
            content_sha256: report.content_sha256.clone(),
        };

        let syncer = RemoteSyncer::with_cache_dir(root.join("cache"));
        let context = HydrationContext::new(&syncer, true);
        let (cached_path, hydrated) =
            ensure_locked_remote_cached(&context, &reference, &lock).unwrap();
        assert!(hydrated);
        assert_eq!(cached_path, root.join("cache").join(&lock.archive_sha256));
        assert!(cached_path.join("sker.yaml").is_file());

        let (again, hydrated_again) =
            ensure_locked_remote_cached(&context, &reference, &lock).unwrap();
        assert!(!hydrated_again);
        assert_eq!(again, cached_path);

        let mut tampered = lock.clone();
        tampered.content_sha256 = "0".repeat(64);
        let error = ensure_locked_remote_cached(&context, &reference, &tampered).unwrap_err();
        assert!(
            matches!(error, CompileError::LockMismatch { .. }),
            "{error}"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hydration_offline_reports_actionable_error() {
        let root = test_dir("hydration-offline");
        fs::create_dir_all(&root).unwrap();
        let reference = remote_test_source("https://127.0.0.1:1/playbook.tar.gz".into());
        let lock = RemoteLock {
            url: reference.url.clone(),
            ref_name: None,
            archive_sha256: "a".repeat(64),
            content_sha256: "b".repeat(64),
        };

        let syncer = RemoteSyncer::with_cache_dir(root.join("cache"));
        let context = HydrationContext::new(&syncer, true);
        let error = ensure_locked_remote_cached(&context, &reference, &lock).unwrap_err();
        assert!(
            matches!(&error, CompileError::OfflineHydration { source_id, .. } if source_id == "archive-test"),
            "{error}"
        );

        let disabled = HydrationContext::new(&syncer, false);
        let error = ensure_locked_remote_cached(&disabled, &reference, &lock).unwrap_err();
        assert!(
            matches!(&error, CompileError::OfflineHydration { detail, .. } if detail.contains("hydration is disabled")),
            "{error}"
        );

        let _ = fs::remove_dir_all(root);
    }

    fn test_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "sker-compiler-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ))
    }

    struct OverflowProbe {
        remaining: usize,
        reads: usize,
    }

    impl std::io::Read for OverflowProbe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            assert!(self.reads < 3, "reader consumed after the size limit");
            self.reads += 1;
            let bytes_read = buf.len().min(8).min(self.remaining);
            buf[..bytes_read].fill(self.reads as u8);
            self.remaining -= bytes_read;
            Ok(bytes_read)
        }
    }

    #[test]
    fn test_file_archive_over_limit_cleans_temporary_file() {
        let root = test_dir("file-limit");
        fs::create_dir_all(&root).unwrap();
        let cache_root = root.join("cache");
        let source = root.join("archive.tar.gz");
        fs::write(&source, vec![9u8; 65]).unwrap();
        let file = File::open(&source).unwrap();
        let url = sker_schema::path_to_file_url(&source);

        let error = download_archive_to_temp(file, &cache_root, &url, 64).unwrap_err();
        assert!(matches!(
            error,
            SyncError::CacheIo { ref detail } if detail.contains("exceeds maximum size of 64 bytes")
        ));
        assert_eq!(fs::read_dir(&cache_root).unwrap().count(), 0);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_https_archive_over_limit_stops_before_eof_and_cleans_temp() {
        let root = test_dir("https-limit");
        let cache_root = root.join("cache");
        let mut probe = OverflowProbe {
            remaining: 1024,
            reads: 0,
        };

        let error = download_archive_to_temp(
            &mut probe,
            &cache_root,
            "https://example.test/archive.tar.gz",
            16,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            SyncError::CacheIo { ref detail } if detail.contains("exceeds maximum size of 16 bytes")
        ));
        assert_eq!(probe.reads, 3);
        assert_eq!(fs::read_dir(&cache_root).unwrap().count(), 0);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_archive_publication_is_content_addressed_and_atomic() {
        use crate::sources::sha256_hex;

        let root = test_dir("atomic-archive");
        let cache_root = root.join("cache");
        let archive = create_test_tar_gz(&[("root/sker.yaml", b"rules: []\n")]);
        let expected_hash = sha256_hex(&archive);
        let target = cache_root.join(format!("{expected_hash}.tar.gz"));
        let pending = download_archive_to_temp(
            Cursor::new(archive.as_slice()),
            &cache_root,
            "https://example.test/archive.tar.gz",
            archive.len(),
        )
        .unwrap();

        assert_eq!(pending.sha256, expected_hash);
        assert!(!target.exists());
        assert!(pending.path.exists());
        assert_eq!(fs::read(&pending.path).unwrap(), archive);

        pending.commit(&target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), archive);
        assert_eq!(fs::read_dir(&cache_root).unwrap().count(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_remote_file_sync_stores_archive_and_streams_unpack() {
        use crate::sources::sha256_hex;

        let root = test_dir("file-sync");
        fs::create_dir_all(&root).unwrap();
        let cache_root = root.join("cache");
        let archive = create_test_tar_gz(&[
            (
                "playbook-v1/sker.yaml",
                b"schema_version: sker.playbook/v1\nplaybook_id: streamed\nrules: []\n",
            ),
            ("playbook-v1/rules/rule.yaml", b"rule content\n"),
        ]);
        let archive_path = root.join("playbook.tar.gz");
        fs::write(&archive_path, &archive).unwrap();
        let source = RemotePlaybookRef {
            source_id: "streamed-playbook".into(),
            kind: RuleSourceKind::CentralPlaybook,
            url: sker_schema::path_to_file_url(&archive_path),
            ref_name: Some("v1".into()),
            token_env: None,
            version: None,
            subpath: None,
        };
        let syncer = RemoteSyncer::with_cache_dir(&cache_root);

        let report = syncer.sync(&source).unwrap();
        assert_eq!(report.archive_sha256, sha256_hex(&archive));
        assert_eq!(
            fs::read(cache_root.join(format!("{}.tar.gz", report.archive_sha256))).unwrap(),
            archive
        );
        assert!(report.cached_path.join("sker.yaml").exists());
        assert!(report.cached_path.join("rules/rule.yaml").exists());
        assert!(report.cached_path.join("manifest.json").exists());
        assert_eq!(fs::read_dir(&cache_root).unwrap().count(), 2);

        let _ = fs::remove_dir_all(root);
    }
}
