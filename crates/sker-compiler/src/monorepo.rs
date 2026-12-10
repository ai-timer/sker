//! Monorepo workspace discovery, layered read-only source collection and the
//! `min_version` guard.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use sker_schema::{
    CompileError, MonorepoScope, PLAYBOOK_CONFIG_FILE, REPOSITORY_CONFIG_FILE, RemotePlaybookRef,
    RuleEntry, RuleSource, RuleSourceKind, ScopedConfigLayer, SemVer, SkerExtends, SourceLock,
    VersionConstraint, check_cli_version, resolve_version_constraint,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::{
    cache::compute_directory_content_sha256,
    remote::{HydrationContext, ensure_locked_remote_cached},
    sources::{LockFile, digest, load_playbook, resolve_repo_path, sha256_hex},
};

pub(crate) const GIT_ENTRY: &str = ".git";
pub(crate) const SKER_VERSION_FILE: &str = ".sker-version";
pub(crate) const LOCK_FILE: &str = ".sker.lock";
pub(crate) const RULES_DIR: &str = ".sker/rules";
pub(crate) const DETECTORS_DIR: &str = ".sker/detectors";

const MAX_RULE_DEPTH: usize = 32;
const MAX_RULE_FILES: usize = 10_000;
const MAX_SOURCE_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Walks upward from the working directory to the `.git` boundary and reports the
/// inherited `.sker.yaml` chain plus the active workspace root.
#[derive(Debug, Default, Clone, Copy)]
pub struct MonorepoDiscoverer;

#[derive(Debug, Clone, Deserialize)]
struct LayerConfig {
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    extends: Vec<SkerExtends>,
}

/// A `.sker.lock` pinned by one configuration layer.
#[derive(Debug, Clone)]
struct LayerLock {
    path: PathBuf,
    file: LockFile,
}

/// Remote `extends` declaration collected from one configuration layer.
#[derive(Debug)]
struct RemoteExtends {
    url: String,
    kind: RuleSourceKind,
    source_id: Option<String>,
    ref_name: Option<String>,
    token_env: Option<String>,
    subpath: Option<PathBuf>,
}

/// Every source that contributes to the active workspace's bundle.
///
/// Sources are ordered from the outermost layer inwards so ancestor rules win and
/// descendant layers can only add or tighten them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScopeSources {
    pub sources: Vec<RuleSource>,
    pub ancestor_source_ids: BTreeSet<String>,
    pub source_roots: BTreeMap<String, PathBuf>,
    pub hydrated_remote_sources: u32,
}

impl sker_schema::WorkspaceDiscoverer for MonorepoDiscoverer {
    fn discover_scope(
        &self,
        cwd: &Path,
        explicit_repo: Option<&Path>,
    ) -> Result<MonorepoScope, CompileError> {
        let start = resolve_start(cwd, explicit_repo)?;
        let mut layers = Vec::new();
        let mut git_root = None;
        let mut boundary = start.clone();
        let mut current = start.clone();
        loop {
            let config_path = current.join(REPOSITORY_CONFIG_FILE);
            if is_regular_file(&config_path)? {
                layers.push(ScopedConfigLayer {
                    root_dir: current.clone(),
                    config_path,
                    is_ancestor: false,
                });
            }
            if fs::symlink_metadata(current.join(GIT_ENTRY)).is_ok() {
                git_root = Some(current.clone());
                boundary = current.clone();
                break;
            }
            match current.parent() {
                Some(parent) if parent != current => {
                    boundary = parent.to_path_buf();
                    current = parent.to_path_buf();
                }
                _ => break,
            }
        }

        let Some(active_root) = layers.first().map(|layer| layer.root_dir.clone()) else {
            return Err(CompileError::SourceUnavailable {
                source_id: format!(
                    "no {REPOSITORY_CONFIG_FILE} between {} and {}; run `sker init`",
                    start.display(),
                    boundary.display()
                ),
            });
        };
        layers.reverse();
        for layer in &mut layers {
            layer.is_ancestor = layer.root_dir != active_root;
        }
        let source_roots = layers
            .iter()
            .map(|layer| layer.root_dir.clone())
            .collect::<Vec<_>>();
        Ok(MonorepoScope {
            git_root,
            active_root,
            config_chain: layers,
            source_roots,
        })
    }

    fn check_min_version(
        &self,
        scope: &MonorepoScope,
        current_cli_version: &str,
    ) -> Result<(), CompileError> {
        let (constraint, warnings) = resolve_scope_version_constraint(scope)?;
        for warning in warnings {
            eprintln!("warning: {warning}");
        }
        match constraint {
            Some(constraint) => check_cli_version(&constraint, current_cli_version),
            None => Ok(()),
        }
    }
}

/// Resolves the strictest `min_version` declared anywhere in the configuration chain.
///
/// Returns the winning constraint plus one warning per layer whose `.sker.yaml`
/// and `.sker-version` disagree.
pub fn resolve_scope_version_constraint(
    scope: &MonorepoScope,
) -> Result<(Option<VersionConstraint>, Vec<String>), CompileError> {
    let mut strictest: Option<VersionConstraint> = None;
    let mut warnings = Vec::new();
    for layer in &scope.config_chain {
        let declared = read_layer_config(&layer.config_path)?.min_version;
        let pinned = read_optional_text(&layer.root_dir.join(SKER_VERSION_FILE))?;
        let (constraint, warning) =
            resolve_version_constraint(declared.as_deref(), pinned.as_deref())?;
        if let Some(warning) = warning {
            warnings.push(format!("{}: {warning}", layer.root_dir.display()));
        }
        if let Some(candidate) = constraint {
            strictest = Some(match strictest {
                None => candidate,
                Some(existing) => stricter(existing, candidate),
            });
        }
    }
    Ok((strictest, warnings))
}

fn stricter(existing: VersionConstraint, candidate: VersionConstraint) -> VersionConstraint {
    match (
        SemVer::parse(&existing.required_version),
        SemVer::parse(&candidate.required_version),
    ) {
        (Ok(left), Ok(right)) if right > left => candidate,
        _ => existing,
    }
}

/// Loads every source that feeds the active workspace's bundle without writing
/// anything: `.sker.lock` is only read, and remote archives are hydrated into the
/// content-addressed cache.
pub fn collect_scope_sources(
    scope: &MonorepoScope,
    hydration: &HydrationContext<'_>,
) -> Result<ScopeSources, CompileError> {
    let mut collected = ScopeSources::default();
    for layer in &scope.config_chain {
        let qualifier = layer_qualifier(scope, &layer.root_dir);
        let config = read_layer_config(&layer.config_path)?;
        let lock = read_layer_lock(&layer.root_dir)?;
        if let Some(source) = load_repository_rules(&layer.root_dir, qualifier.as_deref())? {
            register(
                &mut collected,
                source,
                layer.root_dir.clone(),
                layer.is_ancestor,
            );
        }
        for extends in config.extends {
            let (source, source_root, hydrated) = load_extends(
                &layer.root_dir,
                extends,
                lock.as_ref(),
                hydration,
                qualifier.as_deref(),
            )?;
            collected.hydrated_remote_sources += u32::from(hydrated);
            register(&mut collected, source, source_root, layer.is_ancestor);
        }
    }
    Ok(collected)
}

fn register(
    collected: &mut ScopeSources,
    source: RuleSource,
    source_root: PathBuf,
    is_ancestor: bool,
) {
    let source_id = source.lock.source_id.clone();
    if is_ancestor {
        collected.ancestor_source_ids.insert(source_id.clone());
    }
    collected.source_roots.insert(source_id, source_root);
    collected.sources.push(source);
}

fn resolve_start(cwd: &Path, explicit_repo: Option<&Path>) -> Result<PathBuf, CompileError> {
    let requested = explicit_repo.unwrap_or(cwd);
    let canonical =
        fs::canonicalize(requested).map_err(|error| CompileError::SourceUnavailable {
            source_id: format!("{}: {error}", requested.display()),
        })?;
    if canonical.is_dir() {
        return Ok(canonical);
    }
    canonical
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| CompileError::SourceUnavailable {
            source_id: format!("{} is not a directory", canonical.display()),
        })
}

pub(crate) fn is_regular_file(path: &Path) -> Result<bool, CompileError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(CompileError::SourceUnavailable {
            source_id: format!("path is a symlink: {}", path.display()),
        }),
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(CompileError::SourceUnavailable {
            source_id: format!("checking {}: {error}", path.display()),
        }),
    }
}

pub(crate) fn is_real_directory(path: &Path) -> Result<bool, CompileError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(CompileError::SourceUnavailable {
            source_id: format!("path is a symlink: {}", path.display()),
        }),
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(CompileError::SourceUnavailable {
            source_id: format!("checking {}: {error}", path.display()),
        }),
    }
}

pub(crate) fn read_source_file(path: &Path) -> Result<Vec<u8>, CompileError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| CompileError::SourceUnavailable {
        source_id: format!("{}: {error}", path.display()),
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(CompileError::SourceUnavailable {
            source_id: format!("not a regular file: {}", path.display()),
        });
    }
    if metadata.len() > MAX_SOURCE_FILE_BYTES {
        return Err(CompileError::InvalidEntry {
            rule_id: None,
            detail: format!("{} exceeds {MAX_SOURCE_FILE_BYTES} bytes", path.display()),
        });
    }
    fs::read(path).map_err(|error| CompileError::SourceUnavailable {
        source_id: format!("reading {}: {error}", path.display()),
    })
}

pub(crate) fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

pub(crate) fn hash_file(path: &Path) -> Result<String, CompileError> {
    Ok(sha256_hex(&read_source_file(path)?))
}

pub(crate) fn collect_rule_files(
    directory: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
) -> Result<(), CompileError> {
    if depth > MAX_RULE_DEPTH {
        return Err(CompileError::InvalidEntry {
            rule_id: None,
            detail: format!(
                "rule directory nesting exceeds {MAX_RULE_DEPTH} levels: {}",
                directory.display()
            ),
        });
    }
    let entries = fs::read_dir(directory).map_err(|error| CompileError::SourceUnavailable {
        source_id: format!("reading {}: {error}", directory.display()),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| CompileError::SourceUnavailable {
            source_id: format!("reading {}: {error}", directory.display()),
        })?;
        let path = entry.path();
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| CompileError::SourceUnavailable {
                source_id: format!("checking {}: {error}", path.display()),
            })?;
        if metadata.file_type().is_symlink() {
            return Err(CompileError::SourceUnavailable {
                source_id: format!("rule path contains a symlink: {}", path.display()),
            });
        }
        if metadata.is_dir() {
            collect_rule_files(&path, depth + 1, out)?;
        } else if metadata.is_file() && is_yaml_path(&path) {
            if out.len() >= MAX_RULE_FILES {
                return Err(CompileError::InvalidEntry {
                    rule_id: None,
                    detail: format!(
                        "more than {MAX_RULE_FILES} rule files below {}",
                        directory.display()
                    ),
                });
            }
            out.push(path);
        }
    }
    Ok(())
}

fn is_yaml_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
        })
}

fn read_layer_config(path: &Path) -> Result<LayerConfig, CompileError> {
    let bytes = read_source_file(path)?;
    serde_yaml_ng::from_slice(&bytes).map_err(|error| CompileError::InvalidEntry {
        rule_id: None,
        detail: format!("parsing {}: {error}", path.display()),
    })
}

fn read_optional_text(path: &Path) -> Result<Option<String>, CompileError> {
    if !is_regular_file(path)? {
        return Ok(None);
    }
    let bytes = read_source_file(path)?;
    let text = String::from_utf8(bytes).map_err(|error| CompileError::InvalidEntry {
        rule_id: None,
        detail: format!("{} is not valid UTF-8: {error}", path.display()),
    })?;
    let trimmed = text.trim();
    Ok(if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    })
}

fn read_layer_lock(layer_root: &Path) -> Result<Option<LayerLock>, CompileError> {
    let path = layer_root.join(LOCK_FILE);
    if !is_regular_file(&path)? {
        return Ok(None);
    }
    let bytes = read_source_file(&path)?;
    let file: LockFile =
        serde_yaml_ng::from_slice(&bytes).map_err(|error| CompileError::InvalidEntry {
            rule_id: None,
            detail: format!("parsing {}: {error}", path.display()),
        })?;
    if file.schema_version != "sker.sources/v1" {
        return Err(CompileError::InvalidEntry {
            rule_id: None,
            detail: format!(
                "{} must declare schema_version sker.sources/v1",
                path.display()
            ),
        });
    }
    Ok(Some(LayerLock { path, file }))
}

/// Layer qualifier keeps `source_id` unique when several layers extend the same
/// playbook; single-layer workspaces keep the declared identifiers verbatim.
fn layer_qualifier(scope: &MonorepoScope, root: &Path) -> Option<String> {
    if scope.config_chain.len() < 2 {
        return None;
    }
    let outermost = scope.config_chain.first()?.root_dir.as_path();
    let relative = root.strip_prefix(outermost).ok()?;
    if relative.as_os_str().is_empty() {
        return Some("root".to_string());
    }
    Some(relative.to_string_lossy().replace('\\', "/"))
}

fn qualify(declared: &str, qualifier: Option<&str>) -> String {
    match qualifier {
        Some(layer) => format!("{declared}@{layer}"),
        None => declared.to_string(),
    }
}

fn parse_rule(bytes: &[u8], path: &Path) -> Result<RuleEntry, CompileError> {
    let entry: RuleEntry =
        serde_yaml_ng::from_slice(bytes).map_err(|error| CompileError::InvalidEntry {
            rule_id: None,
            detail: format!("parsing {}: {error}", path.display()),
        })?;
    entry
        .validate()
        .map_err(|error| CompileError::InvalidEntry {
            rule_id: Some(entry.rule_id.clone()),
            detail: error.to_string(),
        })?;
    Ok(entry)
}

fn load_repository_rules(
    layer_root: &Path,
    qualifier: Option<&str>,
) -> Result<Option<RuleSource>, CompileError> {
    let rules_dir = layer_root.join(RULES_DIR);
    if !is_real_directory(&rules_dir)? {
        return Ok(None);
    }
    let mut files = Vec::new();
    collect_rule_files(&rules_dir, 0, &mut files)?;
    files.sort();
    if files.is_empty() {
        return Ok(None);
    }

    let mut hasher = Sha256::new();
    let mut rules = Vec::new();
    for file in files {
        let bytes = read_source_file(&file)?;
        hasher.update(relative_path(layer_root, &file).as_bytes());
        hasher.update([0u8]);
        hasher.update(&bytes);
        let mut entry = parse_rule(&bytes, &file)?;
        resolve_detector_content(&mut entry, layer_root, &file)?;
        rules.push(entry);
    }
    Ok(Some(RuleSource {
        lock: SourceLock {
            kind: RuleSourceKind::RepositoryLocal,
            source_id: qualify("repository", qualifier),
            version: "working-tree".into(),
            content_hash: format!("{:x}", hasher.finalize()),
        },
        rules,
    }))
}

/// Embeds referenced detector files so the compiled bundle stays self-contained.
fn resolve_detector_content(
    entry: &mut RuleEntry,
    layer_root: &Path,
    rule_file: &Path,
) -> Result<(), CompileError> {
    if entry.detector_content.is_some() {
        return Ok(());
    }
    let Some(reference) = entry.detector.as_deref().or_else(|| {
        entry
            .signals
            .iter()
            .find_map(|signal| signal.detector.as_deref())
    }) else {
        return Ok(());
    };
    if reference.contains('\n')
        || (reference.contains(':')
            && !reference.ends_with(".yaml")
            && !reference.ends_with(".yml"))
    {
        entry.detector_content = Some(reference.to_string());
        return Ok(());
    }
    for candidate in detector_candidates(layer_root, rule_file, reference) {
        let Ok(path) = resolve_repo_path(layer_root, &candidate) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let content =
            fs::read_to_string(&path).map_err(|error| CompileError::SourceUnavailable {
                source_id: format!("reading detector {}: {error}", path.display()),
            })?;
        entry.detector_content = Some(content);
        return Ok(());
    }
    Ok(())
}

fn detector_candidates(layer_root: &Path, rule_file: &Path, reference: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    if let Ok(relative) = rule_file.strip_prefix(layer_root)
        && let Some(directory) = relative.parent()
    {
        let directory = directory.to_string_lossy().replace('\\', "/");
        if !directory.is_empty() {
            candidates.push(format!("{directory}/{reference}"));
            if let Some((parent, _)) = directory.rsplit_once('/') {
                candidates.push(format!("{parent}/{reference}"));
            }
        }
    }
    candidates.push(reference.to_string());
    candidates.push(format!("{DETECTORS_DIR}/{reference}"));
    if let Some(name) = Path::new(reference).file_name() {
        candidates.push(format!("{DETECTORS_DIR}/{}", name.to_string_lossy()));
    }
    candidates
}

fn load_extends(
    layer_root: &Path,
    extends: SkerExtends,
    lock: Option<&LayerLock>,
    hydration: &HydrationContext<'_>,
    qualifier: Option<&str>,
) -> Result<(RuleSource, PathBuf, bool), CompileError> {
    match extends {
        SkerExtends::Path(relative) => {
            let (source, source_root) = load_local_extends(
                layer_root,
                &relative,
                None,
                None,
                RuleSourceKind::CentralPlaybook,
                lock,
                qualifier,
            )?;
            Ok((source, source_root, false))
        }
        SkerExtends::Detailed {
            path,
            url,
            kind,
            source_id,
            version,
            ref_name,
            token_env,
            subpath,
        } => {
            if let Some(url) = url {
                let (source, source_root, hydrated) = load_remote_extends(
                    layer_root,
                    RemoteExtends {
                        url,
                        kind: kind.unwrap_or(RuleSourceKind::CentralPlaybook),
                        source_id,
                        ref_name,
                        token_env,
                        subpath,
                    },
                    lock,
                    hydration,
                    qualifier,
                )?;
                return Ok((source, source_root, hydrated));
            }
            let Some(relative) = path else {
                return Err(CompileError::SourceUnavailable {
                    source_id: "extends entry declares neither `path` nor `url`".into(),
                });
            };
            let (source, source_root) = load_local_extends(
                layer_root,
                &relative,
                source_id,
                version,
                kind.unwrap_or(RuleSourceKind::CentralPlaybook),
                lock,
                qualifier,
            )?;
            Ok((source, source_root, false))
        }
    }
}

fn load_local_extends(
    layer_root: &Path,
    relative: &str,
    declared_id: Option<String>,
    declared_version: Option<String>,
    kind: RuleSourceKind,
    lock: Option<&LayerLock>,
    qualifier: Option<&str>,
) -> Result<(RuleSource, PathBuf), CompileError> {
    let target = resolve_repo_path(layer_root, relative)?;
    let version = declared_version.unwrap_or_else(|| "working-tree".into());

    if target.is_dir() && target.join(PLAYBOOK_CONFIG_FILE).is_file() {
        let mut source = load_playbook(&target)?;
        let declared = declared_id.unwrap_or_else(|| source.lock.source_id.clone());
        let directory_digest = compute_directory_content_sha256(&target).map_err(|error| {
            CompileError::SourceUnavailable {
                source_id: format!("'{declared}': {error}"),
            }
        })?;
        verify_locked_hashes(
            lock,
            &declared,
            &[source.lock.content_hash.clone(), directory_digest],
        )?;
        source.lock = SourceLock {
            kind,
            source_id: qualify(&declared, qualifier),
            version,
            content_hash: source.lock.content_hash,
        };
        return Ok((source, target));
    }

    if target.is_file() {
        let bytes = read_source_file(&target)?;
        let sha = sha256_hex(&bytes);
        let blake = digest(&bytes);
        let mut entry = parse_rule(&bytes, &target)?;
        resolve_detector_content(&mut entry, layer_root, &target)?;
        let declared = declared_id.unwrap_or_else(|| entry.rule_id.clone());
        verify_locked_hashes(lock, &declared, &[sha.clone(), blake])?;
        let source = RuleSource {
            lock: SourceLock {
                kind,
                source_id: qualify(&declared, qualifier),
                version,
                content_hash: sha,
            },
            rules: vec![entry],
        };
        return Ok((source, layer_root.to_path_buf()));
    }

    Err(CompileError::SourceUnavailable {
        source_id: relative.to_string(),
    })
}

fn load_remote_extends(
    layer_root: &Path,
    remote: RemoteExtends,
    lock: Option<&LayerLock>,
    hydration: &HydrationContext<'_>,
    qualifier: Option<&str>,
) -> Result<(RuleSource, PathBuf, bool), CompileError> {
    let declared = remote
        .source_id
        .unwrap_or_else(|| derive_source_id(&remote.url));
    let Some(lock) = lock else {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{declared}' requires {} to pin its archive; run `sker compile --update-lock` first",
                layer_root.join(LOCK_FILE).display()
            ),
        });
    };
    let Some(locked) = lock
        .file
        .sources
        .iter()
        .find(|source| source.source_id == declared)
    else {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{declared}' is missing from {}; run `sker compile --update-lock` to update",
                lock.path.display()
            ),
        });
    };
    let Some(remote_lock) = locked.remote.as_ref() else {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{declared}' in {} pins no remote archive",
                lock.path.display()
            ),
        });
    };

    let reference = RemotePlaybookRef {
        source_id: declared.clone(),
        kind: remote.kind.clone(),
        url: remote.url,
        ref_name: remote.ref_name.or_else(|| remote_lock.ref_name.clone()),
        token_env: remote.token_env,
        version: Some(locked.version.clone()),
        subpath: remote.subpath,
    };
    let (cached_dir, hydrated) = ensure_locked_remote_cached(hydration, &reference, remote_lock)?;
    let mut source = load_playbook(&cached_dir)?;
    source.lock = SourceLock {
        kind: remote.kind,
        source_id: qualify(&declared, qualifier),
        version: locked.version.clone(),
        content_hash: remote_lock.content_sha256.clone(),
    };
    Ok((source, cached_dir, hydrated))
}

fn verify_locked_hashes(
    lock: Option<&LayerLock>,
    declared: &str,
    accepted: &[String],
) -> Result<(), CompileError> {
    let Some(lock) = lock else {
        return Ok(());
    };
    let Some(entry) = lock
        .file
        .sources
        .iter()
        .find(|source| source.source_id == declared)
    else {
        return Err(CompileError::LockMismatch {
            source_id: format!(
                "'{declared}' is missing from {}; run `sker compile --update-lock` to update",
                lock.path.display()
            ),
        });
    };
    if accepted.iter().any(|hash| hash == &entry.content_hash) {
        return Ok(());
    }
    Err(CompileError::LockMismatch {
        source_id: format!(
            "'{declared}' hash mismatch in {} (locked {}, actual {}); run `sker compile --update-lock` to update",
            lock.path.display(),
            entry.content_hash,
            accepted.join(" / ")
        ),
    })
}

fn derive_source_id(url: &str) -> String {
    url.rsplit('/')
        .next()
        .unwrap_or("remote-playbook")
        .trim_end_matches(".tar.gz")
        .trim_end_matches(".tgz")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::WorkspaceDiscoverer;

    fn workspace(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sker-monorepo-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create workspace");
        fs::canonicalize(&root).expect("canonical workspace")
    }

    fn rule_yaml(rule_id: &str, severity: &str) -> String {
        format!(
            "schema_version: sker.entry/v1\n\
             rule_id: {rule_id}\n\
             version: 1.0.0\n\
             title: Monorepo scope test rule\n\
             domain: test.monorepo\n\
             description: Rule used by the monorepo scope tests.\n\
             severity: {severity}\n\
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
             \x20 keywords: [monorepo]\n\
             tags: []\n"
        )
    }

    fn write_rule(layer: &Path, name: &str, rule_id: &str, severity: &str) {
        let rules = layer.join(RULES_DIR);
        fs::create_dir_all(&rules).expect("create rules dir");
        fs::write(rules.join(name), rule_yaml(rule_id, severity)).expect("write rule");
    }

    #[test]
    fn monorepo_discovery_walks_up_to_the_git_boundary() {
        let root = workspace("discover");
        fs::create_dir_all(root.join(".git")).expect("git dir");
        fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("root config");
        fs::create_dir_all(root.join("apps/web/src")).expect("nested dirs");
        fs::write(root.join("apps/web/.sker.yaml"), "extends: []\n").expect("web config");

        let scope = MonorepoDiscoverer
            .discover_scope(&root.join("apps/web/src"), None)
            .expect("scope");
        assert_eq!(scope.git_root.as_deref(), Some(root.as_path()));
        assert_eq!(scope.active_root, root.join("apps/web"));
        assert_eq!(scope.config_chain.len(), 2);
        assert!(scope.config_chain[0].is_ancestor);
        assert!(!scope.config_chain[1].is_ancestor);
        assert_eq!(
            scope.source_roots,
            vec![root.clone(), root.join("apps/web")]
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn monorepo_discovery_stops_at_a_git_file_and_honours_explicit_repo() {
        let root = workspace("worktree");
        fs::write(root.join(GIT_ENTRY), "gitdir: ../elsewhere\n").expect("git file");
        fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("root config");
        fs::create_dir_all(root.join("packages/shared/src")).expect("nested dirs");

        let scope = MonorepoDiscoverer
            .discover_scope(&root.join("packages/shared/src"), None)
            .expect("scope");
        assert_eq!(scope.active_root, root);
        assert_eq!(scope.config_chain.len(), 1);
        assert!(!scope.config_chain[0].is_ancestor);

        let explicit = MonorepoDiscoverer
            .discover_scope(&std::env::temp_dir(), Some(&root.join("packages/shared")))
            .expect("explicit scope");
        assert_eq!(explicit.active_root, root);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn monorepo_discovery_without_config_reports_uninitialized() {
        let root = workspace("empty");
        fs::create_dir_all(root.join(".git")).expect("git dir");
        let error = MonorepoDiscoverer
            .discover_scope(&root, None)
            .expect_err("missing config must fail");
        assert!(
            matches!(&error, CompileError::SourceUnavailable { source_id } if source_id.contains("run `sker init`")),
            "{error}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn monorepo_min_version_takes_the_strictest_declaration() {
        let root = workspace("min-version");
        fs::write(
            root.join(REPOSITORY_CONFIG_FILE),
            "min_version: 0.2.0\nextends: []\n",
        )
        .expect("root config");
        fs::write(root.join(SKER_VERSION_FILE), "0.3.0\n").expect("version file");
        fs::create_dir_all(root.join("apps/web")).expect("web dir");
        fs::write(
            root.join("apps/web/.sker.yaml"),
            "min_version: 0.2.5\nextends: []\n",
        )
        .expect("web config");

        let scope = MonorepoDiscoverer
            .discover_scope(&root.join("apps/web"), None)
            .expect("scope");
        let (constraint, warnings) = resolve_scope_version_constraint(&scope).expect("constraint");
        let constraint = constraint.expect("constraint present");
        assert_eq!(constraint.required_version, "0.3.0");
        assert_eq!(warnings.len(), 1);

        assert!(
            MonorepoDiscoverer
                .check_min_version(&scope, "0.3.0")
                .is_ok()
        );
        assert!(matches!(
            MonorepoDiscoverer.check_min_version(&scope, "0.2.9"),
            Err(CompileError::VersionMismatch { .. })
        ));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn monorepo_ancestor_block_rules_cannot_be_weakened() {
        let root = workspace("downgrade");
        fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("root config");
        fs::create_dir_all(root.join("apps/web")).expect("web dir");
        fs::write(root.join("apps/web/.sker.yaml"), "extends: []\n").expect("web config");
        write_rule(&root, "root.yaml", "shared.no-logging", "BLOCK");
        write_rule(&root.join("apps/web"), "child.yaml", "child.only", "BLOCK");

        let scope = MonorepoDiscoverer
            .discover_scope(&root.join("apps/web"), None)
            .expect("scope");
        let syncer = crate::remote::RemoteSyncer::with_cache_dir(root.join("cache"));
        let hydration = HydrationContext::new(&syncer, false);
        let collected = collect_scope_sources(&scope, &hydration).expect("sources");

        assert_eq!(collected.sources.len(), 2);
        assert_eq!(collected.ancestor_source_ids.len(), 1);
        assert!(collected.ancestor_source_ids.contains("repository@root"));
        assert_eq!(
            collected.source_roots.get("repository@apps/web"),
            Some(&root.join("apps/web"))
        );

        let weakened = collected
            .sources
            .iter()
            .find(|source| source.lock.source_id == "repository@apps/web")
            .and_then(|source| source.rules.first())
            .map(|rule| {
                let mut rule = rule.clone();
                rule.rule_id = "shared.no-logging".into();
                rule.severity = sker_schema::RuleSeverity::Warn;
                rule
            })
            .expect("child rule");
        let request = sker_schema::CompileRequest {
            sources: vec![
                collected.sources[0].clone(),
                sker_schema::RuleSource {
                    lock: collected.sources[1].lock.clone(),
                    rules: vec![weakened],
                },
            ],
            compiler_version: "test".into(),
        };
        let error = crate::bundle::compile_with_layers(
            &request,
            &collected.ancestor_source_ids,
            &collected.source_roots,
        )
        .expect_err("weakening an ancestor BLOCK rule must fail");
        assert!(
            matches!(error, CompileError::CentralBlockDowngrade { .. }),
            "{error}"
        );

        let _ = fs::remove_dir_all(root);
    }
}
