//! Model storage, pinned SHA-256 verification and graceful lexical fallback notice.
use serde::{Deserialize, Serialize};
use sker_schema::{
    DEFAULT_MODEL_ID, DEFAULT_MODEL_SHA256, ModelManifest, ModelStatus, SyncError,
    VectorModelStore, file_url_to_path,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Incremental pure-Rust SHA-256 (FIPS 180-2) with bounded memory.
struct StreamingSha256 {
    state: [u32; 8],
    block: [u8; 64],
    buffered: usize,
    total_bytes: u64,
}

impl StreamingSha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0; 64],
            buffered: 0,
            total_bytes: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h_val] = self.state;

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h_val
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h_val = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        for (slot, value) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h_val]) {
            *slot = slot.wrapping_add(value);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);

        if self.buffered != 0 {
            let take = (64 - self.buffered).min(data.len());
            self.block[self.buffered..self.buffered + take].copy_from_slice(&data[..take]);
            self.buffered += take;
            data = &data[take..];
            if self.buffered == 64 {
                let block = self.block;
                self.compress(&block);
                self.buffered = 0;
            }
        }

        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("64-byte SHA-256 block");
            self.compress(block);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.block[..data.len()].copy_from_slice(data);
            self.buffered = data.len();
        }
    }

    fn finalize(mut self) -> String {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.block[self.buffered] = 0x80;
        self.buffered += 1;

        if self.buffered > 56 {
            self.block[self.buffered..].fill(0);
            let block = self.block;
            self.compress(&block);
            self.buffered = 0;
        }

        self.block[self.buffered..56].fill(0);
        self.block[56..].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.block;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for value in self.state {
            out.push_str(&format!("{value:08x}"));
        }
        out
    }
}

/// Pure Rust SHA-256 implementation (FIPS 180-2) avoiding external dependencies.
pub fn compute_sha256(data: &[u8]) -> String {
    let mut hasher = StreamingSha256::new();
    hasher.update(data);
    hasher.finalize()
}

/// Local storage and verification for the potion-multilingual static embedding model.
pub struct LocalVectorModelStore {
    model_dir: PathBuf,
    pinned_sha256: String,
    one_time_notice_logged: AtomicBool,
}

impl LocalVectorModelStore {
    pub fn new(model_dir: impl Into<PathBuf>, pinned_sha256: Option<String>) -> Self {
        Self {
            model_dir: model_dir.into(),
            pinned_sha256: pinned_sha256.unwrap_or_else(|| DEFAULT_MODEL_SHA256.to_string()),
            one_time_notice_logged: AtomicBool::new(false),
        }
    }

    pub fn default_store() -> Self {
        let dir = dirs_model_dir().unwrap_or_else(|| std::env::temp_dir().join("sker/models"));
        Self::new(dir.join(DEFAULT_MODEL_ID), None)
    }

    pub fn weights_path(&self) -> PathBuf {
        if let Ok(Some(generation)) = read_current_generation(&self.model_dir) {
            return generation.join("model.safetensors");
        }
        let primary = self.model_dir.join("model.safetensors");
        if primary.exists() {
            primary
        } else {
            self.model_dir.join("weights.safetensors")
        }
    }

    pub fn tokenizer_path(&self) -> PathBuf {
        if let Ok(Some(generation)) = read_current_generation(&self.model_dir) {
            return generation.join("tokenizer.json");
        }
        self.model_dir.join("tokenizer.json")
    }

    /// Emits a one-time notice if the model is not ready, then gracefully degrades to pure BM25.
    pub fn maybe_warn_fallback(&self) -> Option<String> {
        let status = self.status();
        if status != ModelStatus::Ready
            && self
                .one_time_notice_logged
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            let notice = match status {
                ModelStatus::NotDownloaded => {
                    "Notice: vector embedding model not downloaded; falling back smoothly to Tantivy BM25 lexical retrieval."
                }
                ModelStatus::Corrupt => {
                    "Warning: vector embedding model corrupt or SHA-256 mismatch; falling back smoothly to Tantivy BM25 lexical retrieval."
                }
                ModelStatus::Ready => unreachable!(),
            };
            eprintln!("{notice}");
            Some(notice.to_string())
        } else {
            None
        }
    }

    /// Reset one-time notice flag (useful in testing).
    pub fn reset_notice(&self) {
        self.one_time_notice_logged.store(false, Ordering::SeqCst);
    }

    /// Publishes artifacts only after the caller has verified the weights and this method
    /// has verified the tokenizer, keeping the active pair intact on validation failures.
    fn publish_verified_artifacts(
        &self,
        weights: TempArtifact,
        tokenizer: TempArtifact,
        tokenizer_url: &str,
    ) -> Result<(), SyncError> {
        validate_tokenizer_pin(&self.pinned_sha256, tokenizer_url, &tokenizer.sha256)?;
        let tokenizer_sha256 = tokenizer.sha256.clone();
        let generation = create_temp_generation(&self.model_dir)?;
        weights.commit(&generation.path.join("model.safetensors"))?;
        tokenizer.commit(&generation.path.join("tokenizer.json"))?;
        let metadata = GenerationMetadata { tokenizer_sha256 };
        let metadata_path = generation.path.join(GENERATION_METADATA_FILE);
        let mut metadata_file =
            File::create(&metadata_path).map_err(|error| SyncError::CacheIo {
                detail: format!("creating {}: {error}", metadata_path.display()),
            })?;
        serde_json::to_writer(&mut metadata_file, &metadata).map_err(|error| {
            SyncError::CacheIo {
                detail: format!("serializing {}: {error}", metadata_path.display()),
            }
        })?;
        metadata_file
            .sync_all()
            .map_err(|error| SyncError::CacheIo {
                detail: format!("syncing {}: {error}", metadata_path.display()),
            })?;
        generation.publish(&self.model_dir)
    }
}

fn dirs_model_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join(".sker/models"))
}

const MAX_MODEL_BYTES: usize = 512 * 1024 * 1024;
const MAX_TOKENIZER_BYTES: usize = 64 * 1024 * 1024;
const STREAM_BUFFER_BYTES: usize = 64 * 1024;
const CURRENT_FILE: &str = "CURRENT";
const GENERATION_METADATA_FILE: &str = "artifacts.json";
const MAX_CURRENT_BYTES: u64 = 4096;
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize)]
struct GenerationMetadata {
    tokenizer_sha256: String,
}

#[derive(Debug)]
struct TempGeneration {
    path: PathBuf,
    published: bool,
}

impl TempGeneration {
    fn publish(mut self, model_dir: &Path) -> Result<(), SyncError> {
        let previous = read_current_generation(model_dir)?;
        let pointer_target = model_dir.join(CURRENT_FILE);
        let mut pointer = create_temp_artifact(&pointer_target)?;
        pointer
            .file
            .as_mut()
            .expect("newly created CURRENT file has an open handle")
            .write_all(self.path.file_name().unwrap().to_string_lossy().as_bytes())
            .map_err(|error| SyncError::CacheIo {
                detail: format!("writing CURRENT publication pointer: {error}"),
            })?;
        pointer.commit(&pointer_target)?;
        self.published = true;
        if let Some(previous) = previous
            && previous != self.path
        {
            let _ = fs::remove_dir_all(previous);
        }
        Ok(())
    }
}

impl Drop for TempGeneration {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn create_temp_generation(model_dir: &Path) -> Result<TempGeneration, SyncError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..128 {
        let sequence = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = model_dir.join(format!(
            ".model-{}.{timestamp}.{sequence}.tmp",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => {
                let generation = TempGeneration {
                    path,
                    published: false,
                };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&generation.path, fs::Permissions::from_mode(0o700))
                        .map_err(|error| SyncError::CacheIo {
                            detail: format!(
                                "securing model generation {}: {error}",
                                generation.path.display()
                            ),
                        })?;
                }
                return Ok(generation);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("creating model generation {}: {error}", path.display()),
                });
            }
        }
    }
    Err(SyncError::CacheIo {
        detail: format!("could not allocate a model generation in {model_dir:?}"),
    })
}

fn read_bounded_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, SyncError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| SyncError::CacheIo {
        detail: format!("checking {}: {error}", path.display()),
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > max_bytes {
        return Err(SyncError::ArchiveIntegrity {
            expected: format!("regular file of at most {max_bytes} bytes"),
            actual: format!("{} metadata", path.display()),
        });
    }
    let mut file = File::open(path).map_err(|error| SyncError::CacheIo {
        detail: format!("opening {}: {error}", path.display()),
    })?;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading {}: {error}", path.display()),
                });
            }
        };
        if (bytes.len() as u64).saturating_add(read as u64) > max_bytes {
            return Err(SyncError::ArchiveIntegrity {
                expected: format!("file of at most {max_bytes} bytes"),
                actual: format!("{} contents", path.display()),
            });
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    Ok(bytes)
}

fn read_current_generation(model_dir: &Path) -> Result<Option<PathBuf>, SyncError> {
    let pointer_path = model_dir.join(CURRENT_FILE);
    let metadata = match fs::symlink_metadata(&pointer_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(SyncError::CacheIo {
                detail: format!("checking {}: {error}", pointer_path.display()),
            });
        }
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || metadata.len() > MAX_CURRENT_BYTES
    {
        return Err(SyncError::ArchiveIntegrity {
            expected: "bounded regular CURRENT file".into(),
            actual: format!("{} metadata", pointer_path.display()),
        });
    }
    let name = String::from_utf8(read_bounded_file(&pointer_path, MAX_CURRENT_BYTES)?)
        .map_err(|_| SyncError::ArchiveIntegrity {
            expected: "UTF-8 CURRENT file".into(),
            actual: pointer_path.display().to_string(),
        })?
        .trim()
        .to_string();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || Path::new(&name)
            .file_name()
            .and_then(|value| value.to_str())
            != Some(name.as_str())
    {
        return Err(SyncError::ArchiveIntegrity {
            expected: "single generation directory name".into(),
            actual: name.to_string(),
        });
    }
    let generation = model_dir.join(name);
    let canonical_root = fs::canonicalize(model_dir).map_err(|error| SyncError::CacheIo {
        detail: format!("canonicalizing {}: {error}", model_dir.display()),
    })?;
    let canonical_generation =
        fs::canonicalize(&generation).map_err(|error| SyncError::CacheIo {
            detail: format!("canonicalizing {}: {error}", generation.display()),
        })?;
    let metadata = fs::symlink_metadata(&generation).map_err(|error| SyncError::CacheIo {
        detail: format!("checking {}: {error}", generation.display()),
    })?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || !canonical_generation.starts_with(canonical_root)
    {
        return Err(SyncError::ArchiveIntegrity {
            expected: "generation directory inside model root".into(),
            actual: generation.display().to_string(),
        });
    }
    Ok(Some(generation))
}

#[derive(Debug)]
struct TempArtifact {
    path: PathBuf,
    file: Option<File>,
    sha256: String,
    published: bool,
}

impl TempArtifact {
    fn commit(mut self, target_path: &Path) -> Result<(), SyncError> {
        if let Some(file) = self.file.take() {
            file.sync_all().map_err(|e| SyncError::CacheIo {
                detail: format!("syncing temporary artifact {}: {e}", self.path.display()),
            })?;
        }
        fs::rename(&self.path, target_path).map_err(|e| SyncError::CacheIo {
            detail: format!(
                "publishing temporary artifact {} to {}: {e}",
                self.path.display(),
                target_path.display()
            ),
        })?;
        self.published = true;
        Ok(())
    }
}

impl Drop for TempArtifact {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_temp_artifact(target_path: &Path) -> Result<TempArtifact, SyncError> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target_path.file_name().ok_or_else(|| SyncError::CacheIo {
        detail: format!("artifact target {} has no file name", target_path.display()),
    })?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for _ in 0..128 {
        let sequence = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(
            ".{}.{}.{timestamp}.{sequence}.tmp",
            file_name.to_string_lossy(),
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => {
                return Ok(TempArtifact {
                    path,
                    file: Some(file),
                    sha256: String::new(),
                    published: false,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(SyncError::CacheIo {
                    detail: format!("creating temporary artifact {}: {e}", path.display()),
                });
            }
        }
    }

    Err(SyncError::CacheIo {
        detail: format!(
            "could not allocate a unique temporary artifact next to {}",
            target_path.display()
        ),
    })
}

fn artifact_size_error(url: &str, max_bytes: usize) -> SyncError {
    SyncError::CacheIo {
        detail: format!("artifact from {url} exceeds maximum size of {max_bytes} bytes"),
    }
}

fn download_reader_to_temp<R: Read>(
    mut reader: R,
    url: &str,
    target_path: &Path,
    max_bytes: usize,
) -> Result<TempArtifact, SyncError> {
    let stop_at = (max_bytes as u64)
        .checked_add(1)
        .ok_or_else(|| SyncError::CacheIo {
            detail: format!("maximum artifact size for {url} is too large"),
        })?;
    let mut artifact = create_temp_artifact(target_path)?;
    let file = artifact
        .file
        .as_mut()
        .expect("newly created temporary artifact has an open file");
    let mut hasher = StreamingSha256::new();
    let mut total_bytes = 0u64;
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];

    loop {
        let bytes_read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(bytes_read) => bytes_read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading artifact from {url}: {e}"),
                });
            }
        };
        total_bytes = total_bytes
            .checked_add(bytes_read as u64)
            .ok_or_else(|| artifact_size_error(url, max_bytes))?;
        if total_bytes >= stop_at {
            return Err(artifact_size_error(url, max_bytes));
        }

        hasher.update(&buffer[..bytes_read]);
        file.write_all(&buffer[..bytes_read])
            .map_err(|e| SyncError::CacheIo {
                detail: format!(
                    "writing temporary artifact {}: {e}",
                    artifact.path.display()
                ),
            })?;
    }

    artifact.sha256 = hasher.finalize();
    Ok(artifact)
}

fn fetch_artifact_to_temp(
    url: &str,
    source_id: &str,
    target_path: &Path,
    max_bytes: usize,
) -> Result<TempArtifact, SyncError> {
    if let Some(path) = file_url_to_path(url) {
        let file = File::open(&path).map_err(|e| SyncError::CacheIo {
            detail: format!("reading local artifact {}: {e}", path.display()),
        })?;
        return download_reader_to_temp(file, url, target_path, max_bytes);
    }
    if url.starts_with("data:") {
        return download_reader_to_temp(url.as_bytes(), url, target_path, max_bytes);
    }
    if url.starts_with("https://") {
        let mut res = ureq::get(url).call().map_err(|err| match err {
            ureq::Error::StatusCode(401 | 403) => SyncError::AuthFailed {
                source_id: source_id.to_string(),
            },
            ureq::Error::StatusCode(code) => SyncError::CacheIo {
                detail: format!("HTTP {code} fetching {url}"),
            },
            _ => SyncError::Offline,
        })?;
        return download_reader_to_temp(res.body_mut().as_reader(), url, target_path, max_bytes);
    }
    Err(SyncError::UnsupportedSourceForm {
        detail: format!("unsupported model artifact URL scheme: {url}"),
    })
}

fn validate_tokenizer_pin(
    pinned_sha256: &str,
    tokenizer_url: &str,
    actual_sha256: &str,
) -> Result<(), SyncError> {
    // Changing only the model pin or tokenizer URL must not bypass the default tokenizer pin.
    if (pinned_sha256 == DEFAULT_MODEL_SHA256
        || tokenizer_url == sker_schema::DEFAULT_TOKENIZER_URL)
        && actual_sha256 != sker_schema::DEFAULT_TOKENIZER_SHA256
    {
        return Err(SyncError::ArchiveIntegrity {
            expected: sker_schema::DEFAULT_TOKENIZER_SHA256.to_string(),
            actual: actual_sha256.to_string(),
        });
    }
    Ok(())
}

fn compute_file_sha256(path: &Path) -> Result<String, SyncError> {
    let metadata = fs::symlink_metadata(path).map_err(|e| SyncError::CacheIo {
        detail: format!("checking {} for SHA-256 verification: {e}", path.display()),
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(SyncError::ArchiveIntegrity {
            expected: "regular model artifact".into(),
            actual: format!("{} metadata", path.display()),
        });
    }
    let mut file = File::open(path).map_err(|e| SyncError::CacheIo {
        detail: format!("opening {} for SHA-256 verification: {e}", path.display()),
    })?;
    let mut hasher = StreamingSha256::new();
    let mut buffer = [0u8; STREAM_BUFFER_BYTES];

    loop {
        let bytes_read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(bytes_read) => bytes_read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(SyncError::CacheIo {
                    detail: format!("reading {} for SHA-256 verification: {e}", path.display()),
                });
            }
        };
        hasher.update(&buffer[..bytes_read]);
    }

    Ok(hasher.finalize())
}

impl VectorModelStore for LocalVectorModelStore {
    fn download(&self, manifest: &ModelManifest) -> Result<(), SyncError> {
        std::fs::create_dir_all(&self.model_dir).map_err(|e| SyncError::CacheIo {
            detail: e.to_string(),
        })?;

        let target_path = self.model_dir.join("model.safetensors");
        let weights = fetch_artifact_to_temp(
            &manifest.weights_url,
            &manifest.model_id,
            &target_path,
            MAX_MODEL_BYTES,
        )?;

        if weights.sha256 != manifest.sha256 || weights.sha256 != self.pinned_sha256 {
            // Isolate the completed temporary download without exposing it as the active model.
            let actual_sha256 = weights.sha256.clone();
            let corrupt_path = self.model_dir.join("model.safetensors.corrupt");
            weights.commit(&corrupt_path)?;
            return Err(SyncError::ArchiveIntegrity {
                expected: self.pinned_sha256.clone(),
                actual: actual_sha256,
            });
        }

        // Keep both downloads temporary until the tokenizer pin has been verified.
        let tokenizer_target = self.model_dir.join("tokenizer.json");
        let tokenizer = fetch_artifact_to_temp(
            &manifest.tokenizer_url,
            &manifest.model_id,
            &tokenizer_target,
            MAX_TOKENIZER_BYTES,
        )?;
        self.publish_verified_artifacts(weights, tokenizer, &manifest.tokenizer_url)
    }

    fn status(&self) -> ModelStatus {
        let generation = match read_current_generation(&self.model_dir) {
            Ok(generation) => generation,
            Err(_) => return ModelStatus::Corrupt,
        };
        let (weights, tokenizer, expected_tokenizer, quarantine) = if let Some(generation) =
            generation
        {
            let metadata_path = generation.join(GENERATION_METADATA_FILE);
            let Ok(metadata_bytes) = read_bounded_file(&metadata_path, 64 * 1024) else {
                return ModelStatus::Corrupt;
            };
            let Ok(metadata) = serde_json::from_slice::<GenerationMetadata>(&metadata_bytes) else {
                return ModelStatus::Corrupt;
            };
            (
                generation.join("model.safetensors"),
                generation.join("tokenizer.json"),
                Some(metadata.tokenizer_sha256),
                generation.join("model.safetensors.corrupt"),
            )
        } else {
            (
                self.weights_path(),
                self.tokenizer_path(),
                (self.pinned_sha256 == DEFAULT_MODEL_SHA256)
                    .then(|| sker_schema::DEFAULT_TOKENIZER_SHA256.to_string()),
                self.model_dir.join("model.safetensors.corrupt"),
            )
        };

        if !weights.exists() || !tokenizer.exists() {
            return if self.model_dir.join(CURRENT_FILE).exists() {
                ModelStatus::Corrupt
            } else {
                ModelStatus::NotDownloaded
            };
        }

        let Ok(weights_hash) = compute_file_sha256(&weights) else {
            return ModelStatus::Corrupt;
        };
        if weights_hash != self.pinned_sha256 {
            if let Err(error) = fs::rename(&weights, &quarantine) {
                eprintln!(
                    "Warning: failed to quarantine corrupt model weights {}: {error}",
                    weights.display()
                );
            }
            return ModelStatus::Corrupt;
        }
        let Ok(tokenizer_hash) = compute_file_sha256(&tokenizer) else {
            return ModelStatus::Corrupt;
        };
        if expected_tokenizer
            .as_ref()
            .is_some_and(|expected| expected != &tokenizer_hash)
        {
            return ModelStatus::Corrupt;
        }
        ModelStatus::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_known_vector() {
        // Empty string
        assert_eq!(
            compute_sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // "abc"
        assert_eq!(
            compute_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn test_model_store_lifecycle_and_isolation() {
        let temp_dir = std::env::temp_dir().join(format!(
            "sker-retriever-model-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let expected_hash = compute_sha256(b"valid model weights content");
        let store = LocalVectorModelStore::new(&temp_dir, Some(expected_hash.clone()));

        // 1. Not downloaded initially
        assert_eq!(store.status(), ModelStatus::NotDownloaded);
        let notice1 = store.maybe_warn_fallback();
        assert!(notice1.is_some());
        // Notice is one-time
        let notice2 = store.maybe_warn_fallback();
        assert!(notice2.is_none());

        // 2. Corrupt model written
        std::fs::create_dir_all(&temp_dir).unwrap();
        std::fs::write(store.tokenizer_path(), b"{}").unwrap();
        std::fs::write(temp_dir.join("model.safetensors"), b"corrupted bytes").unwrap();

        assert_eq!(store.status(), ModelStatus::Corrupt);
        // Confirm original corrupted file was isolated
        assert!(temp_dir.join("model.safetensors.corrupt").exists());

        // 3. Valid model written
        std::fs::write(
            temp_dir.join("model.safetensors"),
            b"valid model weights content",
        )
        .unwrap();
        assert_eq!(store.status(), ModelStatus::Ready);

        let _ = std::fs::remove_dir_all(temp_dir);
    }

    fn test_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "sker-retriever-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ))
    }

    fn file_url(path: &Path) -> String {
        sker_schema::path_to_file_url(path)
    }

    fn test_manifest(weights_url: String, tokenizer_url: String, weights: &[u8]) -> ModelManifest {
        ModelManifest {
            model_id: "streaming-test-model".into(),
            sha256: compute_sha256(weights),
            weights_url,
            tokenizer_url,
            dim: 4,
            weights_bytes: weights.len() as u64,
        }
    }

    struct OverflowProbe {
        remaining: usize,
        reads: usize,
    }

    impl Read for OverflowProbe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(self.reads < 3, "reader consumed after the size limit");
            self.reads += 1;
            let bytes_read = buf.len().min(8).min(self.remaining);
            buf[..bytes_read].fill(self.reads as u8);
            self.remaining -= bytes_read;
            Ok(bytes_read)
        }
    }

    #[test]
    fn test_streaming_sha256_known_vector_and_chunk_boundaries() {
        let input = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        let expected = "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";
        let mut hasher = StreamingSha256::new();
        for chunk in input.chunks(7) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.finalize(), expected);
        assert_eq!(compute_sha256(input), expected);

        let data: Vec<u8> = (0..4097).map(|index| (index % 251) as u8).collect();
        let mut chunked = StreamingSha256::new();
        for chunk in data.chunks(63) {
            chunked.update(chunk);
        }
        assert_eq!(chunked.finalize(), compute_sha256(&data));
    }

    #[test]
    fn test_file_download_over_limit_cleans_temporary_file() {
        let root = test_dir("file-limit");
        let model_dir = root.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let source = root.join("weights.bin");
        fs::write(&source, vec![7u8; 65]).unwrap();
        let target = model_dir.join("model.safetensors");

        let error = fetch_artifact_to_temp(&file_url(&source), "test", &target, 64).unwrap_err();
        assert!(matches!(
            error,
            SyncError::CacheIo { ref detail } if detail.contains("exceeds maximum size of 64 bytes")
        ));
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 0);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_https_body_over_limit_stops_before_eof_and_cleans_temp() {
        let root = test_dir("https-limit");
        let model_dir = root.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let target = model_dir.join("model.safetensors");
        let mut probe = OverflowProbe {
            remaining: 1024,
            reads: 0,
        };

        let error = download_reader_to_temp(&mut probe, "https://example.test/model", &target, 16)
            .unwrap_err();
        assert!(matches!(
            error,
            SyncError::CacheIo { ref detail } if detail.contains("exceeds maximum size of 16 bytes")
        ));
        assert_eq!(probe.reads, 3);
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 0);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_download_quarantines_corrupt_weights_and_cleans_temp() {
        let root = test_dir("corrupt-download");
        let model_dir = root.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let weights = b"corrupt weights";
        let tokenizer = b"{}";
        let weights_source = root.join("weights.bin");
        let tokenizer_source = root.join("tokenizer.json");
        fs::write(&weights_source, weights).unwrap();
        fs::write(&tokenizer_source, tokenizer).unwrap();
        let mut manifest = test_manifest(
            file_url(&weights_source),
            file_url(&tokenizer_source),
            weights,
        );
        manifest.sha256 = compute_sha256(b"expected weights");
        let store = LocalVectorModelStore::new(&model_dir, Some(manifest.sha256.clone()));

        let error = store.download(&manifest).unwrap_err();
        assert!(matches!(
            error,
            SyncError::ArchiveIntegrity { ref expected, ref actual }
                if expected == &manifest.sha256
                    && actual == &compute_sha256(weights)
        ));
        assert_eq!(
            fs::read(model_dir.join("model.safetensors.corrupt")).unwrap(),
            weights
        );
        assert!(!store.weights_path().exists());
        assert!(!store.tokenizer_path().exists());
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_artifact_publication_is_atomic() {
        let root = test_dir("atomic-publish");
        let model_dir = root.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let weights = b"new weights";
        let source = root.join("weights.bin");
        fs::write(&source, weights).unwrap();
        let target = model_dir.join("model.safetensors");
        fs::write(&target, b"old weights").unwrap();

        let artifact =
            fetch_artifact_to_temp(&file_url(&source), "test", &target, weights.len()).unwrap();
        assert_eq!(artifact.sha256, compute_sha256(weights));
        assert_eq!(fs::read(&target).unwrap(), b"old weights");
        assert!(artifact.path.exists());
        assert_eq!(fs::read(&artifact.path).unwrap(), weights);

        artifact.commit(&target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), weights);
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_file_download_success_and_streaming_status() {
        let root = test_dir("download-success");
        fs::create_dir_all(&root).unwrap();
        let model_dir = root.join("model");
        let weights = b"valid streamed model weights";
        let tokenizer = b"{\"version\":\"1.0\"}";
        let weights_source = root.join("weights.bin");
        let tokenizer_source = root.join("tokenizer.json");
        fs::write(&weights_source, weights).unwrap();
        fs::write(&tokenizer_source, tokenizer).unwrap();
        let manifest = test_manifest(
            file_url(&weights_source),
            file_url(&tokenizer_source),
            weights,
        );
        let store = LocalVectorModelStore::new(&model_dir, Some(manifest.sha256.clone()));

        store.download(&manifest).unwrap();
        assert_eq!(fs::read(store.weights_path()).unwrap(), weights);
        assert_eq!(fs::read(store.tokenizer_path()).unwrap(), tokenizer);
        assert_eq!(store.status(), ModelStatus::Ready);
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 2);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_generation_status_detects_tokenizer_tampering_and_pointer_escape() {
        let root = test_dir("generation-integrity");
        let model_dir = root.join("model");
        fs::create_dir_all(&root).unwrap();
        let weights = b"generation weights";
        let tokenizer = b"generation tokenizer";
        let weights_source = root.join("weights.bin");
        let tokenizer_source = root.join("tokenizer.json");
        fs::write(&weights_source, weights).unwrap();
        fs::write(&tokenizer_source, tokenizer).unwrap();
        let manifest = test_manifest(
            file_url(&weights_source),
            file_url(&tokenizer_source),
            weights,
        );
        let store = LocalVectorModelStore::new(&model_dir, Some(manifest.sha256.clone()));
        store.download(&manifest).unwrap();
        let pointer_path = model_dir.join(CURRENT_FILE);
        let pointer = fs::read_to_string(&pointer_path).unwrap();
        let tokenizer_path = store.tokenizer_path();

        fs::write(&tokenizer_path, b"tampered tokenizer").unwrap();
        assert_eq!(store.status(), ModelStatus::Corrupt);
        fs::write(&tokenizer_path, tokenizer).unwrap();
        assert_eq!(store.status(), ModelStatus::Ready);

        fs::write(&pointer_path, "../outside").unwrap();
        assert_eq!(store.status(), ModelStatus::Corrupt);
        fs::write(&pointer_path, pointer).unwrap();
        assert_eq!(store.status(), ModelStatus::Ready);
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 2);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_tokenizer_pin_failure_preserves_published_artifacts() {
        let root = test_dir("tokenizer-pin-failure");
        let model_dir = root.join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let old_weights = b"old weights";
        let old_tokenizer = b"old tokenizer";
        let new_weights = b"new weights";
        let bad_tokenizer = b"unexpected tokenizer";
        let weights_source = root.join("weights.bin");
        let tokenizer_source = root.join("tokenizer.json");
        fs::write(&weights_source, new_weights).unwrap();
        fs::write(&tokenizer_source, bad_tokenizer).unwrap();
        let weights_target = model_dir.join("model.safetensors");
        fs::write(&weights_target, old_weights).unwrap();
        fs::write(model_dir.join("tokenizer.json"), old_tokenizer).unwrap();
        let store = LocalVectorModelStore::new(&model_dir, Some(compute_sha256(new_weights)));

        let weights = fetch_artifact_to_temp(
            &file_url(&weights_source),
            "test",
            &weights_target,
            MAX_MODEL_BYTES,
        )
        .unwrap();
        let tokenizer = fetch_artifact_to_temp(
            &file_url(&tokenizer_source),
            "test",
            &store.tokenizer_path(),
            MAX_TOKENIZER_BYTES,
        )
        .unwrap();

        // The local fixture supplies the bytes while the default URL keeps its pin mandatory.
        let error = store
            .publish_verified_artifacts(weights, tokenizer, sker_schema::DEFAULT_TOKENIZER_URL)
            .unwrap_err();
        assert!(matches!(
            error,
            SyncError::ArchiveIntegrity { ref expected, ref actual }
                if expected == sker_schema::DEFAULT_TOKENIZER_SHA256
                    && actual == &compute_sha256(bad_tokenizer)
        ));
        assert_eq!(fs::read(&weights_target).unwrap(), old_weights);
        assert_eq!(fs::read(store.tokenizer_path()).unwrap(), old_tokenizer);
        assert_eq!(fs::read_dir(&model_dir).unwrap().count(), 2);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_tokenizer_pin_validation_blocks_default_identity_bypasses() {
        let valid = sker_schema::DEFAULT_TOKENIZER_SHA256;
        for (pinned_sha256, tokenizer_url) in [
            (DEFAULT_MODEL_SHA256, sker_schema::DEFAULT_TOKENIZER_URL),
            ("custom-model-pin", sker_schema::DEFAULT_TOKENIZER_URL),
            (DEFAULT_MODEL_SHA256, "file:///custom-tokenizer.json"),
        ] {
            assert!(
                validate_tokenizer_pin(pinned_sha256, tokenizer_url, valid).is_ok(),
                "valid tokenizer rejected for {tokenizer_url} with pin {pinned_sha256}"
            );

            let error =
                validate_tokenizer_pin(pinned_sha256, tokenizer_url, "unexpected").unwrap_err();
            assert!(matches!(
                error,
                SyncError::ArchiveIntegrity { ref expected, ref actual }
                    if expected == sker_schema::DEFAULT_TOKENIZER_SHA256
                        && actual == "unexpected"
            ));
        }

        assert!(
            validate_tokenizer_pin(
                "custom-model-pin",
                "file:///custom-tokenizer.json",
                "unexpected",
            )
            .is_ok()
        );
    }
}
