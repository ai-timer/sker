use serde::{Deserialize, Serialize};
use sker_schema::{
    CompileError, HashDigest, PLAYBOOK_CONFIG_FILE, RemoteLock, RemotePlaybookRef, RuleEntry,
    RuleSource, RuleSourceKind, SkerConfig, SkerExtends, SourceLock, normalize_repo_path,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    cache::{compute_directory_content_sha256, default_cache_dir},
    remote::RemoteSyncer,
};

#[derive(Deserialize)]
struct Playbook {
    schema_version: String,
    playbook_id: String,
    rules: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct LockFile {
    pub schema_version: String,
    pub sources: Vec<LockSource>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct LockSource {
    pub kind: RuleSourceKind,
    pub source_id: String,
    pub version: String,
    pub path: String,
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteLock>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn yaml<T: for<'de> Deserialize<'de>>(bytes: &[u8], path: &Path) -> Result<T, CompileError> {
    serde_yaml_ng::from_slice(bytes).map_err(|e| CompileError::BundleSerialization {
        detail: format!("{}: {e}", path.display()),
    })
}

pub(crate) fn resolve_repo_path(root: &Path, relative: &str) -> Result<PathBuf, CompileError> {
    let normalized =
        normalize_repo_path(relative).map_err(|error| CompileError::SourceUnavailable {
            source_id: error.to_string(),
        })?;
    let target = root.join(&normalized);
    let canonical_root =
        fs::canonicalize(root).map_err(|error| CompileError::SourceUnavailable {
            source_id: format!("canonicalizing {}: {error}", root.display()),
        })?;
    let mut current = root.to_path_buf();
    for component in Path::new(&normalized).components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CompileError::SourceUnavailable {
                    source_id: format!("repository path contains a symlink: {}", current.display()),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(target),
            Err(error) => {
                return Err(CompileError::SourceUnavailable {
                    source_id: format!("checking repository path {}: {error}", current.display()),
                });
            }
        }
    }
    let canonical_target =
        fs::canonicalize(&target).map_err(|error| CompileError::SourceUnavailable {
            source_id: format!("canonicalizing {}: {error}", target.display()),
        })?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(CompileError::SourceUnavailable {
            source_id: format!("repository path escapes root: {relative}"),
        });
    }
    Ok(target)
}

/// Loads federated rule sources declared in root .sker.yaml `extends` configuration.
/// Manages .sker.lock creation, verification, and --update-lock refresh.
/// Supports both local paths and remote playbook references (HTTPS archive / Git tag).
pub fn load_federated_sources(
    root: impl AsRef<Path>,
    update_lock: bool,
) -> Result<(Vec<RuleSource>, bool), CompileError> {
    let root = root.as_ref();
    let Some(config) =
        SkerConfig::discover_and_load(root).map_err(|error| CompileError::BundleSerialization {
            detail: error.to_string(),
        })?
    else {
        return Ok((Vec::new(), false));
    };
    if config.extends.is_empty() {
        return Ok((Vec::new(), false));
    }

    let lock_path = root.join(".sker.lock");
    let existing_lock: Option<LockFile> = if lock_path.exists() && !update_lock {
        let l_bytes = fs::read(&lock_path).map_err(|_| CompileError::SourceUnavailable {
            source_id: lock_path.display().to_string(),
        })?;
        Some(yaml(&l_bytes, &lock_path)?)
    } else {
        None
    };

    let mut current_sources = Vec::new();
    let mut current_lock_sources = Vec::new();

    for ext in config.extends {
        match ext {
            SkerExtends::Path(rel_path) => {
                let src_path = resolve_repo_path(root, &rel_path)?;

                if !src_path.exists() {
                    return Err(CompileError::SourceUnavailable {
                        source_id: rel_path,
                    });
                }

                let kind = RuleSourceKind::CentralPlaybook;
                let version = "working-tree".to_string();

                if src_path.is_dir() && src_path.join(PLAYBOOK_CONFIG_FILE).exists() {
                    let source = load_playbook(&src_path)?;
                    let source_id = source.lock.source_id.clone();
                    let hash = source.lock.content_hash.clone();
                    current_sources.push(source);
                    current_lock_sources.push(LockSource {
                        kind,
                        source_id,
                        version,
                        path: rel_path,
                        content_hash: hash,
                        remote: None,
                    });
                } else if src_path.is_file() {
                    let content =
                        fs::read(&src_path).map_err(|_| CompileError::SourceUnavailable {
                            source_id: src_path.display().to_string(),
                        })?;
                    let hash = sha256_hex(&content);
                    let rule: RuleEntry = yaml(&content, &src_path)?;
                    rule.validate().map_err(|e| CompileError::InvalidEntry {
                        rule_id: Some(rule.rule_id.clone()),
                        detail: e.to_string(),
                    })?;
                    let source_id = rule.rule_id.clone();
                    let lock = SourceLock {
                        kind: kind.clone(),
                        source_id: source_id.clone(),
                        version: version.clone(),
                        content_hash: hash.clone(),
                    };
                    current_sources.push(RuleSource {
                        lock,
                        rules: vec![rule],
                    });
                    current_lock_sources.push(LockSource {
                        kind,
                        source_id,
                        version,
                        path: rel_path,
                        content_hash: hash,
                        remote: None,
                    });
                } else {
                    return Err(CompileError::SourceUnavailable {
                        source_id: rel_path,
                    });
                }
            }
            SkerExtends::Detailed {
                path: path_opt,
                url: url_opt,
                kind: kind_opt,
                source_id: source_id_opt,
                version: version_opt,
                ref_name: ref_name_opt,
                token_env: token_env_opt,
                subpath: subpath_opt,
            } => {
                if let Some(url) = url_opt {
                    // Remote playbook source
                    let source_id = source_id_opt.unwrap_or_else(|| {
                        url.rsplit('/')
                            .next()
                            .unwrap_or("remote-playbook")
                            .trim_end_matches(".tar.gz")
                            .trim_end_matches(".tgz")
                            .to_string()
                    });
                    let kind = kind_opt.unwrap_or(RuleSourceKind::CentralPlaybook);
                    let version = version_opt
                        .or_else(|| ref_name_opt.clone())
                        .unwrap_or_else(|| "1.0.0".into());

                    let remote_ref = RemotePlaybookRef {
                        source_id: source_id.clone(),
                        kind: kind.clone(),
                        url: url.clone(),
                        ref_name: ref_name_opt.clone(),
                        token_env: token_env_opt.clone(),
                        version: Some(version.clone()),
                        subpath: subpath_opt,
                    };

                    let locked_match = existing_lock
                        .as_ref()
                        .and_then(|lf| lf.sources.iter().find(|s| s.source_id == source_id));

                    let syncer = RemoteSyncer::new();

                    // If not updating lock and we have a valid locked cache, run offline
                    if !update_lock && let Some(locked) = locked_match {
                        let mut loaded_from_cache = false;
                        if let Some(ref r) = locked.remote {
                            let archive_sha256 = HashDigest::new(r.archive_sha256.clone())
                                .map_err(|error| CompileError::SourceUnavailable {
                                    source_id: format!("invalid locked archive hash: {error}"),
                                })?;
                            let cached_dir = syncer.cache_root().join(archive_sha256.as_str());
                            if cached_dir.exists() {
                                let content_hash = compute_directory_content_sha256(&cached_dir)
                                    .map_err(|e| CompileError::BundleSerialization {
                                        detail: e.to_string(),
                                    })?;
                                if content_hash != locked.content_hash {
                                    return Err(CompileError::LockMismatch {
                                        source_id: format!(
                                            "'{}' cache integrity mismatch (locked {}, cached {}); run 'sker sync' to update",
                                            source_id, locked.content_hash, content_hash
                                        ),
                                    });
                                }
                                let playbook_source = load_playbook(&cached_dir)?;
                                current_sources.push(playbook_source);
                                current_lock_sources.push(locked.clone());
                                loaded_from_cache = true;
                            }
                        }

                        if !loaded_from_cache {
                            // Offline without cached archive -> fail closed
                            use sker_schema::RemotePlaybookSync;
                            let sync_report =
                                syncer.sync(&remote_ref).map_err(|_| CompileError::SourceUnavailable {
                                    source_id: format!(
                                        "remote source '{source_id}' is not in cache and network is offline"
                                    ),
                                })?;

                            if sync_report.content_sha256 != locked.content_hash {
                                return Err(CompileError::LockMismatch {
                                    source_id: format!(
                                        "'{}' hash mismatch (locked {}, remote {}); run 'sker sync' to update",
                                        source_id, locked.content_hash, sync_report.content_sha256
                                    ),
                                });
                            }

                            let playbook_source = load_playbook(&sync_report.cached_path)?;
                            current_sources.push(playbook_source);
                            current_lock_sources.push(locked.clone());
                        }
                    } else {
                        // Explicit sync / update_lock mode
                        use sker_schema::RemotePlaybookSync;
                        let sync_report = syncer.sync(&remote_ref).map_err(|e| {
                            CompileError::SourceUnavailable {
                                source_id: format!("{source_id}: {e}"),
                            }
                        })?;

                        let playbook_source = load_playbook(&sync_report.cached_path)?;
                        let lock_source = LockSource {
                            kind,
                            source_id: source_id.clone(),
                            version,
                            path: format!("remote://{source_id}"),
                            content_hash: sync_report.content_sha256.clone(),
                            remote: Some(RemoteLock {
                                url,
                                ref_name: ref_name_opt,
                                archive_sha256: sync_report.archive_sha256,
                                content_sha256: sync_report.content_sha256,
                            }),
                        };
                        current_sources.push(playbook_source);
                        current_lock_sources.push(lock_source);
                    }
                } else if let Some(rel_path) = path_opt {
                    let src_path = resolve_repo_path(root, &rel_path)?;

                    if !src_path.exists() {
                        return Err(CompileError::SourceUnavailable {
                            source_id: rel_path,
                        });
                    }

                    let kind = kind_opt.unwrap_or(RuleSourceKind::CentralPlaybook);
                    let version = version_opt.unwrap_or_else(|| "working-tree".into());

                    if src_path.is_dir() && src_path.join(PLAYBOOK_CONFIG_FILE).exists() {
                        let manifest_path = resolve_repo_path(&src_path, PLAYBOOK_CONFIG_FILE)?;
                        let m_bytes = fs::read(&manifest_path).map_err(|_| {
                            CompileError::SourceUnavailable {
                                source_id: manifest_path.display().to_string(),
                            }
                        })?;
                        let manifest: Playbook = yaml(&m_bytes, &manifest_path)?;
                        let source_id = source_id_opt.unwrap_or(manifest.playbook_id);
                        let mut rules = Vec::new();
                        let mut all_bytes = m_bytes;
                        for r_rel in manifest.rules {
                            let r_path = resolve_repo_path(&src_path, &r_rel)?;
                            let r_content =
                                fs::read(&r_path).map_err(|_| CompileError::SourceUnavailable {
                                    source_id: r_path.display().to_string(),
                                })?;
                            let rule: RuleEntry = yaml(&r_content, &r_path)?;
                            rule.validate().map_err(|e| CompileError::InvalidEntry {
                                rule_id: Some(rule.rule_id.clone()),
                                detail: e.to_string(),
                            })?;
                            all_bytes.extend_from_slice(&r_content);
                            rules.push(rule);
                        }
                        let hash = sha256_hex(&all_bytes);
                        let lock = SourceLock {
                            kind: kind.clone(),
                            source_id: source_id.clone(),
                            version: version.clone(),
                            content_hash: hash.clone(),
                        };
                        current_sources.push(RuleSource { lock, rules });
                        current_lock_sources.push(LockSource {
                            kind,
                            source_id,
                            version,
                            path: rel_path,
                            content_hash: hash,
                            remote: None,
                        });
                    } else if src_path.is_file() {
                        let content =
                            fs::read(&src_path).map_err(|_| CompileError::SourceUnavailable {
                                source_id: src_path.display().to_string(),
                            })?;
                        let hash = sha256_hex(&content);
                        let rule: RuleEntry = yaml(&content, &src_path)?;
                        rule.validate().map_err(|e| CompileError::InvalidEntry {
                            rule_id: Some(rule.rule_id.clone()),
                            detail: e.to_string(),
                        })?;
                        let source_id = source_id_opt.unwrap_or_else(|| rule.rule_id.clone());
                        let lock = SourceLock {
                            kind: kind.clone(),
                            source_id: source_id.clone(),
                            version: version.clone(),
                            content_hash: hash.clone(),
                        };
                        current_sources.push(RuleSource {
                            lock,
                            rules: vec![rule],
                        });
                        current_lock_sources.push(LockSource {
                            kind,
                            source_id,
                            version,
                            path: rel_path,
                            content_hash: hash,
                            remote: None,
                        });
                    } else {
                        return Err(CompileError::SourceUnavailable {
                            source_id: rel_path,
                        });
                    }
                }
            }
        }
    }

    if !lock_path.exists() || update_lock {
        let lock_file = LockFile {
            schema_version: "sker.sources/v1".into(),
            sources: current_lock_sources,
        };
        let yaml_str = serde_yaml_ng::to_string(&lock_file).map_err(|e| {
            CompileError::BundleSerialization {
                detail: e.to_string(),
            }
        })?;
        fs::write(&lock_path, yaml_str).map_err(|e| CompileError::BundleSerialization {
            detail: format!("writing .sker.lock: {e}"),
        })?;
        return Ok((current_sources, true));
    }

    let lock_bytes = fs::read(&lock_path).map_err(|_| CompileError::SourceUnavailable {
        source_id: lock_path.display().to_string(),
    })?;
    let locked: LockFile = yaml(&lock_bytes, &lock_path)?;
    for curr in &current_lock_sources {
        let Some(matched) = locked
            .sources
            .iter()
            .find(|s| s.source_id == curr.source_id)
        else {
            return Err(CompileError::LockMismatch {
                source_id: format!(
                    "'{}' missing from .sker.lock; run 'sker compile --update-lock' to update",
                    curr.source_id
                ),
            });
        };
        if matched.content_hash != curr.content_hash {
            return Err(CompileError::LockMismatch {
                source_id: format!(
                    "'{}' hash mismatch (locked {}, actual {}); run 'sker compile --update-lock' to update",
                    curr.source_id, matched.content_hash, curr.content_hash
                ),
            });
        }
    }

    Ok((current_sources, true))
}

/// Loads a playbook and all referenced entries, resolving paths beneath `root` only.
pub fn load_playbook(root: impl AsRef<Path>) -> Result<RuleSource, CompileError> {
    let root = root.as_ref();
    let manifest_path = resolve_repo_path(root, PLAYBOOK_CONFIG_FILE)?;
    let bytes = fs::read(&manifest_path).map_err(|_| CompileError::SourceUnavailable {
        source_id: manifest_path.display().to_string(),
    })?;
    let manifest: Playbook = yaml(&bytes, &manifest_path)?;
    if manifest.schema_version != "sker.playbook/v1"
        || manifest.playbook_id.is_empty()
        || manifest.rules.is_empty()
    {
        return Err(CompileError::BundleSerialization {
            detail: "invalid playbook manifest".into(),
        });
    }
    let mut rules = Vec::new();
    let mut all_bytes = bytes;
    for relative in manifest.rules {
        let path = resolve_repo_path(root, &relative)?;
        let content = fs::read(&path).map_err(|_| CompileError::SourceUnavailable {
            source_id: path.display().to_string(),
        })?;
        let rule: RuleEntry = yaml(&content, &path)?;
        rule.validate().map_err(|e| CompileError::InvalidEntry {
            rule_id: Some(rule.rule_id.clone()),
            detail: e.to_string(),
        })?;
        all_bytes.extend_from_slice(&content);
        rules.push(rule);
    }
    Ok(RuleSource {
        lock: SourceLock {
            kind: RuleSourceKind::CentralPlaybook,
            source_id: manifest.playbook_id,
            version: "working-tree".into(),
            content_hash: digest(&all_bytes),
        },
        rules,
    })
}

/// Loads a lock file whose pinned source hashes are checked before parsing rules.
pub fn load_sources(
    root: impl AsRef<Path>,
    lock_path: impl AsRef<Path>,
) -> Result<Vec<RuleSource>, CompileError> {
    let root = root.as_ref();
    let lock_path = lock_path.as_ref();
    let bytes = fs::read(lock_path).map_err(|_| CompileError::SourceUnavailable {
        source_id: lock_path.display().to_string(),
    })?;
    let lock: LockFile = yaml(&bytes, lock_path)?;
    if lock.schema_version != "sker.sources/v1" {
        return Err(CompileError::BundleSerialization {
            detail: "invalid source lock schema".into(),
        });
    }
    lock.sources
        .into_iter()
        .map(|source| {
            let path = if source.path.starts_with("remote://") || source.remote.is_some() {
                if let Some(ref r) = source.remote {
                    let archive_sha256 =
                        HashDigest::new(r.archive_sha256.clone()).map_err(|error| {
                            CompileError::SourceUnavailable {
                                source_id: format!("invalid remote archive hash: {error}"),
                            }
                        })?;
                    default_cache_dir().join(archive_sha256.as_str())
                } else {
                    return Err(CompileError::SourceUnavailable {
                        source_id: source.source_id,
                    });
                }
            } else {
                resolve_repo_path(root, &source.path)?
            };

            if path.is_dir() && path.join(PLAYBOOK_CONFIG_FILE).exists() {
                let playbook_source = load_playbook(&path)?;
                if playbook_source.lock.content_hash != source.content_hash
                    && compute_directory_content_sha256(&path)
                        .map(|h| h != source.content_hash)
                        .unwrap_or(true)
                {
                    return Err(CompileError::LockMismatch {
                        source_id: source.source_id,
                    });
                }
                return Ok(RuleSource {
                    lock: SourceLock {
                        kind: source.kind,
                        source_id: source.source_id,
                        version: source.version,
                        content_hash: source.content_hash,
                    },
                    rules: playbook_source.rules,
                });
            }

            let content = fs::read(&path).map_err(|_| CompileError::SourceUnavailable {
                source_id: source.source_id.clone(),
            })?;
            let is_match = sha256_hex(&content) == source.content_hash
                || digest(&content) == source.content_hash;
            if !is_match {
                return Err(CompileError::LockMismatch {
                    source_id: source.source_id,
                });
            }
            let rules: Vec<RuleEntry> =
                if source.path.ends_with(".yaml") || source.path.ends_with(".yml") {
                    vec![yaml(&content, &path)?]
                } else {
                    serde_yaml_ng::from_slice(&content).map_err(|e| {
                        CompileError::BundleSerialization {
                            detail: e.to_string(),
                        }
                    })?
                };
            Ok(RuleSource {
                lock: SourceLock {
                    kind: source.kind,
                    source_id: source.source_id,
                    version: source.version,
                    content_hash: source.content_hash,
                },
                rules,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sources_sha256_hex() {
        let data = b"sker rules validation";
        let hash = sha256_hex(data);
        assert_eq!(hash.len(), 64);
        assert_eq!(sha256_hex(data), hash);
    }

    #[test]
    fn test_sources_empty_extends() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = std::env::temp_dir().join(format!("sker_sources_test_{unique_id}"));
        fs::create_dir_all(&temp).unwrap();
        fs::write(temp.join(".sker.yaml"), "extends: []\n").unwrap();

        let (sources, ok) = load_federated_sources(&temp, false).unwrap();
        assert!(!ok);
        assert!(sources.is_empty());

        let _ = fs::remove_dir_all(&temp);
    }

    const TEST_RULE: &str =
        include_str!("../../../examples/sample-playbook/rules/go-no-logging.yaml");

    fn test_temp(label: &str) -> PathBuf {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "sker-source-paths-{label}-{}-{unique_id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_test_playbook(root: &Path) {
        fs::create_dir_all(root.join("rules")).unwrap();
        fs::write(root.join("rules/good.yaml"), TEST_RULE).unwrap();
        write_test_manifest(root, "rules/good.yaml");
    }

    fn write_test_manifest(root: &Path, rule_path: &str) {
        fs::write(
            root.join(PLAYBOOK_CONFIG_FILE),
            format!(
                "schema_version: sker.playbook/v1\nplaybook_id: path-test\nrules:\n  - {rule_path}\n"
            ),
        )
        .unwrap();
    }

    #[test]
    fn rejects_absolute_and_parent_extends() {
        let temp = test_temp("extends");
        let repo = temp.join("repo");
        let outside = temp.join("outside");
        fs::create_dir_all(&repo).unwrap();
        write_test_playbook(&outside);

        for (label, declaration) in [
            ("absolute", format!("  - {}\n", outside.display())),
            ("parent", "  - ../outside\n".into()),
            (
                "detailed-absolute",
                format!("  - path: {}\n", outside.display()),
            ),
            ("detailed-parent", "  - path: ../outside\n".into()),
        ] {
            fs::write(repo.join(".sker.yaml"), format!("extends:\n{declaration}")).unwrap();
            assert!(
                load_federated_sources(&repo, true).is_err(),
                "accepted {label} extends"
            );
        }
        let _ = fs::remove_dir_all(temp);
    }

    #[test]
    fn rejects_absolute_and_parent_manifest_rules_and_accepts_relative() {
        let temp = test_temp("rules");
        let repo = temp.join("repo");
        let playbook = repo.join("playbook");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&playbook).unwrap();
        fs::create_dir_all(playbook.join("rules")).unwrap();
        fs::write(playbook.join("rules/good.yaml"), TEST_RULE).unwrap();
        let outside_rule = temp.join("outside.yaml");
        fs::write(&outside_rule, TEST_RULE).unwrap();
        fs::write(repo.join(".sker.yaml"), "extends:\n  - path: playbook\n").unwrap();

        for relative in [outside_rule.display().to_string(), "../outside.yaml".into()] {
            write_test_manifest(&playbook, &relative);
            assert!(load_playbook(&playbook).is_err(), "accepted {relative}");
            assert!(
                load_federated_sources(&repo, true).is_err(),
                "federated loader accepted {relative}"
            );
        }

        write_test_manifest(&playbook, "./rules/good.yaml");
        assert_eq!(load_playbook(&playbook).unwrap().rules.len(), 1);
        assert_eq!(load_federated_sources(&repo, true).unwrap().0.len(), 1);
        let _ = fs::remove_dir_all(temp);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_sources_and_manifest_components() {
        use std::os::unix::fs::symlink;

        let temp = test_temp("symlinks");
        let repo = temp.join("repo");
        let outside = temp.join("outside");
        fs::create_dir_all(&repo).unwrap();
        write_test_playbook(&outside);
        symlink(&outside, repo.join("linked-playbook")).unwrap();
        fs::write(repo.join(".sker.yaml"), "extends:\n  - linked-playbook\n").unwrap();
        assert!(load_federated_sources(&repo, true).is_err());

        fs::remove_file(repo.join("linked-playbook")).unwrap();
        let playbook = repo.join("playbook");
        fs::create_dir_all(playbook.join("rules")).unwrap();
        fs::write(playbook.join("rules/good.yaml"), TEST_RULE).unwrap();
        let outside_manifest = temp.join("outside-sker.yaml");
        fs::copy(outside.join(PLAYBOOK_CONFIG_FILE), &outside_manifest).unwrap();
        symlink(&outside_manifest, playbook.join(PLAYBOOK_CONFIG_FILE)).unwrap();
        assert!(load_playbook(&playbook).is_err());

        fs::remove_file(playbook.join(PLAYBOOK_CONFIG_FILE)).unwrap();
        write_test_manifest(&playbook, "rules/good.yaml");
        fs::remove_dir_all(playbook.join("rules")).unwrap();
        symlink(outside.join("rules"), playbook.join("rules")).unwrap();
        assert!(load_playbook(&playbook).is_err());
        let _ = fs::remove_dir_all(temp);
    }

    #[test]
    fn locked_sources_reject_absolute_and_parent_paths_before_reading() {
        let temp = test_temp("locked-paths");
        let outside_rule = temp.join("outside.yaml");
        fs::write(&outside_rule, TEST_RULE).unwrap();

        for path in [outside_rule.display().to_string(), "../outside.yaml".into()] {
            let lock = LockFile {
                schema_version: "sker.sources/v1".into(),
                sources: vec![LockSource {
                    kind: RuleSourceKind::CentralPlaybook,
                    source_id: "path-test".into(),
                    version: "working-tree".into(),
                    path,
                    content_hash: "0".repeat(64),
                    remote: None,
                }],
            };
            let lock_path = temp.join("lock.yaml");
            fs::write(&lock_path, serde_yaml_ng::to_string(&lock).unwrap()).unwrap();
            assert!(matches!(
                load_sources(&temp, &lock_path),
                Err(CompileError::SourceUnavailable { .. })
            ));
        }
        let _ = fs::remove_dir_all(temp);
    }
}
