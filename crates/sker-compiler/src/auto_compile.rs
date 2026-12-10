//! Source fingerprinting and self-healing Auto-Compile.
//!
//! Auto-Compile only ever rewrites `.sker/bundle.rkyv`, `.sker/bundle.sha256` and
//! `.sker/bundle.fingerprint`; Git-tracked projections such as `AGENTS.md` and
//! `SKILL.md` are never touched here.

use sha2::{Digest, Sha256};
use sker_schema::{
    AutoCompileOutcome, AutoCompilePolicy, CURRENT_BUNDLE_FORMAT_VERSION,
    CURRENT_BUNDLE_SCHEMA_VERSION, CompileError, CompileRequest, FingerprintState, MonorepoScope,
    RepoPath, RuleBundle, SourceFingerprint,
};
use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    cache::{
        BUNDLE_ARCHIVE_FILE, BUNDLE_FINGERPRINT_FILE, BUNDLE_HASH_FILE, BundleCacheState,
        read_cached_bundle,
    },
    monorepo::{
        DETECTORS_DIR, LOCK_FILE, RULES_DIR, collect_rule_files, collect_scope_sources, hash_file,
        is_real_directory, is_regular_file, read_source_file, relative_path,
    },
    projections::{detect_projection_drift, read_configured_agents},
    publish::publish_bundle,
    remote::{HydrationContext, RemoteSyncer},
};

const COMPILE_LOCK_FILE: &str = ".compile.lock";
const MAX_FINGERPRINT_BYTES: u64 = 1024 * 1024;
const MANAGED_ARTIFACTS: [&str; 3] = [
    BUNDLE_ARCHIVE_FILE,
    BUNDLE_HASH_FILE,
    BUNDLE_FINGERPRINT_FILE,
];

/// Freshness of `.sker/bundle.rkyv` against the current source fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleFreshness {
    Fresh,
    Stale { reason: String },
    Missing,
}

impl BundleFreshness {
    pub fn state(&self) -> FingerprintState {
        match self {
            Self::Fresh => FingerprintState::Fresh,
            Self::Stale { .. } => FingerprintState::Stale,
            Self::Missing => FingerprintState::Missing,
        }
    }

    pub fn reason(&self) -> String {
        match self {
            Self::Fresh => "bundle is fresh".to_string(),
            Self::Stale { reason } => reason.clone(),
            Self::Missing => {
                format!("{BUNDLE_ARCHIVE_FILE} or {BUNDLE_HASH_FILE} is absent")
            }
        }
    }
}

/// Recorded state of the `.sker/bundle.fingerprint` sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FingerprintSidecar {
    Absent,
    Unreadable { reason: String },
    Present(SourceFingerprint),
}

pub fn fingerprint_path(scope: &MonorepoScope) -> PathBuf {
    scope.bundle_dir().join(BUNDLE_FINGERPRINT_FILE)
}

/// Digests every input that can change the compiled bundle: the `.sker.yaml`
/// chain, `.sker.lock`, sorted `.sker/rules/**` and `.sker/detectors/**` of every
/// layer, plus the container format and schema versions.
pub fn compute_source_fingerprint(
    scope: &MonorepoScope,
) -> Result<SourceFingerprint, CompileError> {
    let mut hasher = Sha256::new();
    hasher.update(CURRENT_BUNDLE_FORMAT_VERSION.to_le_bytes());
    hasher.update(CURRENT_BUNDLE_SCHEMA_VERSION.to_le_bytes());

    let mut config_chain_hashes = Vec::with_capacity(scope.config_chain.len());
    for layer in &scope.config_chain {
        let digest = hash_file(&layer.config_path)?;
        hasher.update(digest.as_bytes());
        config_chain_hashes.push(digest);
    }

    let mut lock_hasher = Sha256::new();
    let mut has_lock = false;
    let mut rule_file_count = 0u32;
    for layer in &scope.config_chain {
        let lock_path = layer.root_dir.join(LOCK_FILE);
        if is_regular_file(&lock_path)? {
            let bytes = read_source_file(&lock_path)?;
            lock_hasher.update(relative_path(&layer.root_dir, &lock_path).as_bytes());
            lock_hasher.update([0u8]);
            lock_hasher.update(&bytes);
            has_lock = true;
        }
        for directory in [RULES_DIR, DETECTORS_DIR] {
            let path = layer.root_dir.join(directory);
            if !is_real_directory(&path)? {
                continue;
            }
            let mut files = Vec::new();
            collect_rule_files(&path, 0, &mut files)?;
            files.sort();
            for file in files {
                let bytes = read_source_file(&file)?;
                hasher.update(relative_path(&layer.root_dir, &file).as_bytes());
                hasher.update([0u8]);
                hasher.update(&bytes);
                rule_file_count =
                    rule_file_count
                        .checked_add(1)
                        .ok_or_else(|| CompileError::InvalidEntry {
                            rule_id: None,
                            detail: "rule file count overflows u32".into(),
                        })?;
            }
        }
    }

    let lockfile_hash = has_lock.then(|| format!("{:x}", lock_hasher.finalize()));
    if let Some(hash) = &lockfile_hash {
        hasher.update(hash.as_bytes());
    }

    let fingerprint = SourceFingerprint {
        digest_sha256: format!("{:x}", hasher.finalize()),
        format_version: CURRENT_BUNDLE_FORMAT_VERSION,
        schema_version: CURRENT_BUNDLE_SCHEMA_VERSION,
        active_root: repo_relative_active_root(scope)?,
        config_chain_hashes,
        lockfile_hash,
        rule_file_count,
    };
    fingerprint
        .validate()
        .map_err(|error| CompileError::BundleSerialization {
            detail: format!("invalid source fingerprint: {error}"),
        })?;
    Ok(fingerprint)
}

/// `RepoPath` rejects `"."` and empty strings, so a workspace sitting directly at
/// the repository root falls back to its own directory name.
fn repo_relative_active_root(scope: &MonorepoScope) -> Result<RepoPath, CompileError> {
    let relative = scope
        .git_root
        .as_deref()
        .and_then(|git_root| scope.active_root.strip_prefix(git_root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .or_else(|| {
            scope
                .active_root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "root".to_string());
    RepoPath::new(relative).map_err(|error| CompileError::BundleSerialization {
        detail: format!("invalid active root path: {error}"),
    })
}

pub fn read_fingerprint(path: &Path) -> Result<FingerprintSidecar, CompileError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(FingerprintSidecar::Absent);
        }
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
    if metadata.len() > MAX_FINGERPRINT_BYTES {
        return Ok(FingerprintSidecar::Unreadable {
            reason: format!("{} exceeds {MAX_FINGERPRINT_BYTES} bytes", path.display()),
        });
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Ok(FingerprintSidecar::Unreadable {
                reason: format!("reading {}: {error}", path.display()),
            });
        }
    };
    let parsed: SourceFingerprint = match serde_json::from_slice(&bytes) {
        Ok(parsed) => parsed,
        Err(error) => {
            return Ok(FingerprintSidecar::Unreadable {
                reason: format!("parsing {}: {error}", path.display()),
            });
        }
    };
    match parsed.validate() {
        Ok(()) => Ok(FingerprintSidecar::Present(parsed)),
        Err(error) => Ok(FingerprintSidecar::Unreadable {
            reason: format!("validating {}: {error}", path.display()),
        }),
    }
}

/// Read-only freshness probe: verifies the 16-byte header, the payload, the
/// `.sker/bundle.sha256` sidecar and the recorded source fingerprint.
pub fn evaluate_bundle_freshness(scope: &MonorepoScope) -> Result<BundleFreshness, CompileError> {
    let bundle_dir = scope.bundle_dir();
    match read_cached_bundle(&bundle_dir)? {
        BundleCacheState::Missing => return Ok(BundleFreshness::Missing),
        BundleCacheState::RebuildRequired { reason } => {
            return Ok(BundleFreshness::Stale { reason });
        }
        BundleCacheState::Ready(_) => {}
    }

    let fingerprint = compute_source_fingerprint(scope)?;
    match read_fingerprint(&fingerprint_path(scope))? {
        FingerprintSidecar::Present(recorded) if recorded == fingerprint => {
            Ok(BundleFreshness::Fresh)
        }
        FingerprintSidecar::Present(recorded) => Ok(BundleFreshness::Stale {
            reason: format!(
                "source fingerprint changed ({} -> {})",
                recorded.digest_sha256, fingerprint.digest_sha256
            ),
        }),
        FingerprintSidecar::Absent => Ok(BundleFreshness::Stale {
            reason: format!("{BUNDLE_FINGERPRINT_FILE} sidecar is absent"),
        }),
        FingerprintSidecar::Unreadable { reason } => Ok(BundleFreshness::Stale { reason }),
    }
}

/// Publishes the archive and both sidecars, archive first so an interrupted run
/// leaves a detectable mismatch instead of a trusted stale bundle.
pub fn write_bundle_artifacts(
    bundle: &RuleBundle,
    bundle_dir: &Path,
    fingerprint: &SourceFingerprint,
) -> Result<(), CompileError> {
    publish_bundle(bundle, bundle_dir.join(BUNDLE_ARCHIVE_FILE))?;
    write_atomic(
        &bundle_dir.join(BUNDLE_HASH_FILE),
        format!("{}\n", bundle.bundle_sha256).as_bytes(),
    )?;
    let sidecar = serde_json::to_vec_pretty(fingerprint).map_err(|error| {
        CompileError::BundleSerialization {
            detail: format!("serializing {BUNDLE_FINGERPRINT_FILE}: {error}"),
        }
    })?;
    write_atomic(&bundle_dir.join(BUNDLE_FINGERPRINT_FILE), &sidecar)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CompileError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("artifact");
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&temp, bytes).map_err(|error| CompileError::BundleSerialization {
        detail: format!("writing {}: {error}", temp.display()),
    })?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(CompileError::BundleSerialization {
            detail: format!("publishing {}: {error}", path.display()),
        });
    }
    Ok(())
}

/// Removes temporary bundle artifacts orphaned by a killed Auto-Compile run.
///
/// Only names this crate produces are considered, and the caller holds the
/// exclusive compile lock, so no live writer can be interrupted.
fn remove_orphan_temp_files(bundle_dir: &Path) -> Result<(), CompileError> {
    let entries = match fs::read_dir(bundle_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(CompileError::BundleSerialization {
                detail: format!("reading {}: {error}", bundle_dir.display()),
            });
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| CompileError::BundleSerialization {
            detail: format!("reading {}: {error}", bundle_dir.display()),
        })?;
        if !is_managed_temp_name(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| CompileError::BundleSerialization {
                detail: format!("checking {}: {error}", path.display()),
            })?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            continue;
        }
        fs::remove_file(&path).map_err(|error| CompileError::BundleSerialization {
            detail: format!("removing orphan {}: {error}", path.display()),
        })?;
    }
    Ok(())
}

fn is_managed_temp_name(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    MANAGED_ARTIFACTS.iter().any(|artifact| {
        rest.len() > artifact.len()
            && rest.starts_with(artifact)
            && rest.as_bytes()[artifact.len()] == b'.'
    })
}

/// Self-healing compiler used by `check`, `consult`, `search`, `hook` and `mcp`.
#[derive(Debug, Clone)]
pub struct WorkspaceAutoCompiler {
    compiler_version: String,
    syncer: RemoteSyncer,
}

impl WorkspaceAutoCompiler {
    pub fn new(compiler_version: impl Into<String>) -> Self {
        Self {
            compiler_version: compiler_version.into(),
            syncer: RemoteSyncer::new(),
        }
    }

    pub fn with_syncer(compiler_version: impl Into<String>, syncer: RemoteSyncer) -> Self {
        Self {
            compiler_version: compiler_version.into(),
            syncer,
        }
    }

    fn rebuild(
        &self,
        scope: &MonorepoScope,
        policy: &AutoCompilePolicy,
    ) -> Result<(bool, u32), CompileError> {
        let bundle_dir = scope.bundle_dir();
        fs::create_dir_all(&bundle_dir).map_err(|error| CompileError::ReadOnlyWorkspace {
            path: bundle_dir.display().to_string(),
            detail: format!("creating the bundle directory failed: {error}"),
        })?;

        let lock_path = bundle_dir.join(COMPILE_LOCK_FILE);
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| CompileError::ReadOnlyWorkspace {
                path: lock_path.display().to_string(),
                detail: format!("opening the compile lock failed: {error}"),
            })?;
        lock_file
            .lock()
            .map_err(|error| CompileError::ReadOnlyWorkspace {
                path: lock_path.display().to_string(),
                detail: format!("acquiring the exclusive compile lock failed: {error}"),
            })?;

        // Another process may have published a fresh bundle while we waited.
        if evaluate_bundle_freshness(scope)? == BundleFreshness::Fresh {
            return Ok((false, 0));
        }

        remove_orphan_temp_files(&bundle_dir)?;
        let hydration = HydrationContext::new(&self.syncer, policy.allow_remote_hydration);
        let collected = collect_scope_sources(scope, &hydration)?;
        let request = CompileRequest {
            sources: collected.sources,
            compiler_version: self.compiler_version.clone(),
        };
        let bundle = crate::bundle::compile_with_layers(
            &request,
            &collected.ancestor_source_ids,
            &collected.source_roots,
        )?;
        let fingerprint = compute_source_fingerprint(scope)?;
        write_bundle_artifacts(&bundle, &bundle_dir, &fingerprint)?;
        Ok((true, collected.hydrated_remote_sources))
    }
}

impl sker_schema::AutoCompiler for WorkspaceAutoCompiler {
    fn ensure_fresh_bundle(
        &self,
        scope: &MonorepoScope,
        policy: &AutoCompilePolicy,
    ) -> Result<AutoCompileOutcome, CompileError> {
        let started = Instant::now();
        let freshness = evaluate_bundle_freshness(scope)?;
        if freshness == BundleFreshness::Fresh {
            return Ok(AutoCompileOutcome {
                auto_compiled: false,
                hydrated_remote_sources: 0,
                duration_ms: elapsed_ms(started),
            });
        }
        if !policy.enabled {
            return Err(CompileError::AutoCompileDisabled {
                reason: freshness.reason(),
            });
        }
        let (auto_compiled, hydrated_remote_sources) = self.rebuild(scope, policy)?;
        Ok(AutoCompileOutcome {
            auto_compiled,
            hydrated_remote_sources,
            duration_ms: elapsed_ms(started),
        })
    }

    fn check_projection_drift(&self, scope: &MonorepoScope) -> Result<Vec<String>, CompileError> {
        let bundle_dir = scope.bundle_dir();
        let mut drift = Vec::new();
        let bundle = match read_cached_bundle(&bundle_dir)? {
            BundleCacheState::Ready(bundle) => bundle,
            BundleCacheState::Missing => {
                drift.push(format!(".sker/{BUNDLE_ARCHIVE_FILE} (bundle is missing)"));
                return Ok(drift);
            }
            BundleCacheState::RebuildRequired { reason } => {
                drift.push(format!(".sker/{BUNDLE_ARCHIVE_FILE} ({reason})"));
                return Ok(drift);
            }
        };

        let fingerprint = compute_source_fingerprint(scope)?;
        match read_fingerprint(&fingerprint_path(scope))? {
            FingerprintSidecar::Present(recorded) if recorded == fingerprint => {}
            other => drift.push(format!(
                ".sker/{BUNDLE_ARCHIVE_FILE} (source fingerprint is stale: {})",
                match other {
                    FingerprintSidecar::Present(recorded) => format!(
                        "{} -> {}",
                        recorded.digest_sha256, fingerprint.digest_sha256
                    ),
                    FingerprintSidecar::Absent => "no recorded fingerprint".to_string(),
                    FingerprintSidecar::Unreadable { reason } => reason,
                }
            )),
        }

        let agents = read_configured_agents(&scope.active_root);
        let projected =
            detect_projection_drift(&bundle, &scope.active_root, &agents).map_err(|error| {
                CompileError::BundleSerialization {
                    detail: format!("checking projection drift: {error}"),
                }
            })?;
        drift.extend(projected);
        Ok(drift)
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monorepo::MonorepoDiscoverer;
    use sker_schema::{REPOSITORY_CONFIG_FILE, WorkspaceDiscoverer};

    fn workspace(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sker-auto-compile-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create workspace");
        fs::canonicalize(&root).expect("canonical workspace")
    }

    fn rule_yaml(rule_id: &str) -> String {
        format!(
            "schema_version: sker.entry/v1\n\
             rule_id: {rule_id}\n\
             version: 1.0.0\n\
             title: Auto compile test rule\n\
             domain: test.autocompile\n\
             description: Rule used by the auto-compile tests.\n\
             severity: WARN\n\
             track: semantic\n\
             scope:\n\
             \x20 include_paths:\n\
             \x20   - \"**/*.go\"\n\
             signals:\n\
             \x20 - signal_id: fmt-printf-call\n\
             \x20   languages: [go]\n\
             \x20   description: A fmt.Printf call.\n\
             \x20   pattern: \"fmt.Printf($FMT, $$$ARGS)\"\n\
             exemptions: []\n\
             overrides: []\n\
             fixtures: []\n\
             lifecycle:\n\
             \x20 kind: ordinary\n\
             \x20 cooldown_hours: 24\n\
             consult:\n\
             \x20 synonyms: []\n\
             \x20 keywords: [autocompile]\n\
             tags: []\n"
        )
    }

    fn seed_workspace(label: &str) -> (PathBuf, MonorepoScope) {
        let root = workspace(label);
        fs::create_dir_all(root.join(".git")).expect("git dir");
        fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("config");
        fs::create_dir_all(root.join(RULES_DIR)).expect("rules dir");
        fs::write(
            root.join(RULES_DIR).join("rule.yaml"),
            rule_yaml("test.auto"),
        )
        .expect("rule");
        let scope = MonorepoDiscoverer
            .discover_scope(&root, None)
            .expect("scope");
        (root, scope)
    }

    fn auto_compiler(root: &Path) -> WorkspaceAutoCompiler {
        WorkspaceAutoCompiler::with_syncer(
            "0.3.0-test",
            RemoteSyncer::with_cache_dir(root.join("cache")),
        )
    }

    #[test]
    fn fingerprint_covers_config_lock_rules_and_detectors() {
        let (root, scope) = seed_workspace("fingerprint");
        let before = compute_source_fingerprint(&scope).expect("fingerprint");
        assert_eq!(before.rule_file_count, 1);
        assert_eq!(before.config_chain_hashes.len(), 1);
        assert_eq!(before.lockfile_hash, None);
        assert_eq!(before.format_version, CURRENT_BUNDLE_FORMAT_VERSION);
        assert_eq!(before.schema_version, CURRENT_BUNDLE_SCHEMA_VERSION);
        assert_eq!(
            before.active_root.as_str(),
            root.file_name().unwrap().to_string_lossy()
        );
        assert_eq!(
            compute_source_fingerprint(&scope).expect("stable"),
            before,
            "fingerprint must be deterministic"
        );

        fs::write(
            root.join(LOCK_FILE),
            "schema_version: sker.sources/v1\nsources: []\n",
        )
        .expect("lock");
        let with_lock = compute_source_fingerprint(&scope).expect("fingerprint with lock");
        assert_ne!(with_lock.digest_sha256, before.digest_sha256);
        assert!(with_lock.lockfile_hash.is_some());

        fs::create_dir_all(root.join(DETECTORS_DIR)).expect("detectors dir");
        fs::write(
            root.join(DETECTORS_DIR).join("det.yaml"),
            "id: detector\nlanguage: go\nrule:\n  pattern: fmt.Printf($$$)\n",
        )
        .expect("detector");
        let with_detector = compute_source_fingerprint(&scope).expect("fingerprint with detector");
        assert_ne!(with_detector.digest_sha256, with_lock.digest_sha256);
        assert_eq!(with_detector.rule_file_count, 2);

        fs::write(
            root.join(RULES_DIR).join("rule.yaml"),
            rule_yaml("test.changed"),
        )
        .expect("rewrite rule");
        assert_ne!(
            compute_source_fingerprint(&scope)
                .expect("fingerprint after rule change")
                .digest_sha256,
            with_detector.digest_sha256
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn auto_compile_rebuilds_missing_bundle_and_never_touches_projections() {
        let (root, scope) = seed_workspace("auto-compile");
        let agents_md = root.join("AGENTS.md");
        let skill = root.join(".agents/skills/sker-test-autocompile/SKILL.md");
        fs::write(&agents_md, "hand written\n").expect("agents md");
        fs::create_dir_all(skill.parent().expect("skill parent")).expect("skill dir");
        fs::write(&skill, "hand written skill\n").expect("skill");

        let compiler = auto_compiler(&root);
        let outcome = sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("auto compile");
        assert!(outcome.auto_compiled);
        assert_eq!(outcome.hydrated_remote_sources, 0);

        assert_eq!(
            fs::read_to_string(&agents_md).expect("agents md"),
            "hand written\n"
        );
        assert_eq!(
            fs::read_to_string(&skill).expect("skill"),
            "hand written skill\n"
        );
        assert!(scope.bundle_dir().join(BUNDLE_ARCHIVE_FILE).is_file());
        assert!(scope.bundle_dir().join(BUNDLE_HASH_FILE).is_file());
        assert!(fingerprint_path(&scope).is_file());
        assert!(scope.bundle_dir().join(COMPILE_LOCK_FILE).is_file());

        let cached = match read_cached_bundle(&scope.bundle_dir()).expect("cached") {
            BundleCacheState::Ready(bundle) => bundle,
            other => panic!("expected a ready bundle, got {other:?}"),
        };
        assert_eq!(cached.rules.len(), 1);
        assert_eq!(cached.metadata.compiler_version, "0.3.0-test");
        assert_eq!(
            evaluate_bundle_freshness(&scope).expect("freshness"),
            BundleFreshness::Fresh
        );

        let second = sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("second auto compile");
        assert!(!second.auto_compiled);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn auto_compile_rebuilds_legacy_header_and_strict_mode_refuses() {
        let (root, scope) = seed_workspace("legacy");
        let bundle_dir = scope.bundle_dir();
        fs::create_dir_all(&bundle_dir).expect("bundle dir");
        let compiler = auto_compiler(&root);
        sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("initial compile");

        let legacy =
            sker_schema::archive_bundle(&match read_cached_bundle(&bundle_dir).expect("cached") {
                BundleCacheState::Ready(bundle) => bundle,
                other => panic!("expected a ready bundle, got {other:?}"),
            })
            .expect("legacy payload");
        fs::write(bundle_dir.join(BUNDLE_ARCHIVE_FILE), legacy.as_slice()).expect("legacy archive");

        let strict = AutoCompilePolicy {
            enabled: false,
            allow_remote_hydration: false,
            mutate_projections: false,
        };
        let error = sker_schema::AutoCompiler::ensure_fresh_bundle(&compiler, &scope, &strict)
            .expect_err("strict mode must refuse to rebuild");
        assert!(
            matches!(&error, CompileError::AutoCompileDisabled { reason } if reason.contains("SKER header")),
            "{error}"
        );
        assert!(error.to_string().contains("sker compile"));
        assert_eq!(
            sker_schema::BundleBinaryHeader::parse_prefix(
                &fs::read(bundle_dir.join(BUNDLE_ARCHIVE_FILE)).expect("archive")
            ),
            sker_schema::BundleHeaderStatus::LegacyOrMissing
        );

        sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("default mode rebuilds");
        assert_eq!(
            evaluate_bundle_freshness(&scope).expect("freshness"),
            BundleFreshness::Fresh
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn auto_compile_cleans_orphan_temp_files_and_rebuilds_on_rule_change() {
        let (root, scope) = seed_workspace("orphan");
        let compiler = auto_compiler(&root);
        sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("initial compile");

        let orphan = scope
            .bundle_dir()
            .join(format!(".{BUNDLE_ARCHIVE_FILE}.99999.tmp"));
        fs::write(&orphan, b"half written").expect("orphan");
        fs::write(
            root.join(RULES_DIR).join("rule.yaml"),
            rule_yaml("test.changed"),
        )
        .expect("rewrite rule");

        let outcome = sker_schema::AutoCompiler::ensure_fresh_bundle(
            &compiler,
            &scope,
            &AutoCompilePolicy::default(),
        )
        .expect("rebuild");
        assert!(outcome.auto_compiled);
        assert!(!orphan.exists());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn auto_compile_strict_mode_reports_missing_bundle() {
        let (root, scope) = seed_workspace("strict-missing");
        let compiler = auto_compiler(&root);
        let strict = AutoCompilePolicy {
            enabled: false,
            allow_remote_hydration: false,
            mutate_projections: false,
        };
        let error = sker_schema::AutoCompiler::ensure_fresh_bundle(&compiler, &scope, &strict)
            .expect_err("strict mode must refuse");
        assert!(matches!(error, CompileError::AutoCompileDisabled { .. }));
        assert!(!scope.bundle_dir().join(BUNDLE_ARCHIVE_FILE).exists());

        let _ = fs::remove_dir_all(root);
    }
}
