use std::path::{Component, Path, PathBuf};

use sker_schema::{EntryScope, Exemption, MonorepoScope, normalize_repo_path};

use crate::rules::{glob, path_matches};

/// Matching basis for a single analysis or micro-check run.
///
/// Rule scopes, exemptions, and detector references are authored relative to
/// the `.sker.yaml` directory that declared them, so a file path is compared
/// against every known root (active root, ancestor config layers, declared
/// source roots) instead of a single repository root.
#[derive(Debug, Clone)]
pub(crate) struct ScopeBasis {
    repository_root: PathBuf,
    roots: Vec<PathBuf>,
}

/// A file path expressed relative to every root of a [`ScopeBasis`].
#[derive(Debug, Clone)]
pub(crate) struct ResolvedPath {
    candidates: Vec<String>,
}

impl ScopeBasis {
    pub(crate) fn from_repository_root(repository_root: &str) -> Self {
        let repository_root = normalize(Path::new(repository_root));
        Self {
            roots: vec![repository_root.clone()],
            repository_root,
        }
    }

    pub(crate) fn from_scope(scope: &MonorepoScope, repository_root: &str) -> Self {
        let repository_root = normalize(Path::new(repository_root));
        let mut roots = Vec::new();
        push_root(&mut roots, normalize(&scope.active_root));
        for layer in &scope.config_chain {
            push_root(&mut roots, normalize(&layer.root_dir));
        }
        for root in &scope.source_roots {
            push_root(&mut roots, normalize(root));
        }
        if let Some(git_root) = &scope.git_root {
            push_root(&mut roots, normalize(git_root));
        }
        push_root(&mut roots, repository_root.clone());
        Self {
            repository_root,
            roots,
        }
    }

    pub(crate) fn resolve(&self, path: &str) -> ResolvedPath {
        let absolute = self.absolute(path);
        let mut candidates = Vec::new();
        for root in &self.roots {
            let relative = if root.as_os_str().is_empty() {
                Some(absolute.as_path())
            } else {
                absolute.strip_prefix(root).ok()
            };
            let Some(relative) = relative else {
                continue;
            };
            let relative = to_slash(relative);
            if !relative.is_empty() && !candidates.contains(&relative) {
                candidates.push(relative);
            }
        }
        if candidates.is_empty() {
            candidates.push(path.replace('\\', "/"));
        }
        ResolvedPath { candidates }
    }

    /// Reads a detector file referenced by a rule, resolving the reference
    /// against every known root. An unresolvable reference is an error so a
    /// missing detector can never silently disable a rule.
    pub(crate) fn read_detector(&self, reference: &str) -> Result<String, String> {
        let normalized = normalize_repo_path(reference).map_err(|error| error.to_string())?;
        let mut attempted = Vec::new();
        for root in &self.roots {
            let candidate = root.join(&normalized);
            match std::fs::read_to_string(&candidate) {
                Ok(content) => return Ok(content),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    attempted.push(candidate.display().to_string());
                }
                Err(error) => {
                    return Err(format!("reading detector {}: {error}", candidate.display()));
                }
            }
        }
        Err(format!(
            "detector '{reference}' not found under any source root: {}",
            attempted.join(", ")
        ))
    }

    pub(crate) fn same_path(&self, left: &str, right: &str) -> bool {
        self.absolute(left) == self.absolute(right)
    }

    fn absolute(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            normalize(path)
        } else {
            normalize(&self.repository_root.join(path))
        }
    }
}

impl ResolvedPath {
    pub(crate) fn scope_matches(&self, scope: &EntryScope) -> bool {
        self.candidates
            .iter()
            .any(|candidate| path_matches(&scope.include_paths, &scope.exclude_paths, candidate))
    }

    pub(crate) fn is_exempt(&self, exemptions: &[Exemption]) -> bool {
        exemptions.iter().any(|exemption| {
            exemption.paths.iter().any(|pattern| {
                self.candidates
                    .iter()
                    .any(|candidate| glob(pattern, candidate))
            })
        })
    }
}

fn push_root(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if !roots.contains(&root) {
        roots.push(root);
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn to_slash(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(segment) => Some(segment.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::ScopedConfigLayer;

    fn scope() -> MonorepoScope {
        MonorepoScope {
            git_root: Some(PathBuf::from("/repo")),
            active_root: PathBuf::from("/repo/apps/web"),
            config_chain: vec![
                ScopedConfigLayer {
                    root_dir: PathBuf::from("/repo"),
                    config_path: PathBuf::from("/repo/.sker.yaml"),
                    is_ancestor: true,
                },
                ScopedConfigLayer {
                    root_dir: PathBuf::from("/repo/apps/web"),
                    config_path: PathBuf::from("/repo/apps/web/.sker.yaml"),
                    is_ancestor: false,
                },
            ],
            source_roots: vec![PathBuf::from("/repo"), PathBuf::from("/repo/apps/web")],
        }
    }

    #[test]
    fn resolve_yields_one_candidate_per_root() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");
        let resolved = basis.resolve("apps/web/src/main.go");

        assert_eq!(
            resolved.candidates,
            vec![
                "src/main.go".to_string(),
                "apps/web/src/main.go".to_string()
            ]
        );
    }

    #[test]
    fn resolve_keeps_the_raw_path_when_no_root_contains_it() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");
        let resolved = basis.resolve("/elsewhere/src/main.go");

        assert_eq!(
            resolved.candidates,
            vec!["/elsewhere/src/main.go".to_string()]
        );
    }

    #[test]
    fn default_basis_resolves_relative_paths_unchanged() {
        let basis = ScopeBasis::from_repository_root(".");
        let resolved = basis.resolve("services/payments/main.go");

        assert_eq!(
            resolved.candidates,
            vec!["services/payments/main.go".to_string()]
        );
    }

    #[test]
    fn ancestor_and_subpackage_scopes_both_match_the_same_file() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");
        let resolved = basis.resolve("apps/web/src/main.go");
        let ancestor = EntryScope {
            include_paths: vec!["apps/web/**/*.go".into()],
            exclude_paths: vec![],
        };
        let subpackage = EntryScope {
            include_paths: vec!["src/**/*.go".into()],
            exclude_paths: vec![],
        };

        assert!(resolved.scope_matches(&ancestor));
        assert!(resolved.scope_matches(&subpackage));
    }

    #[test]
    fn exclusions_and_exemptions_apply_within_the_matching_root() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");
        let resolved = basis.resolve("apps/web/src/main.go");
        let scoped_out_by_ancestor = EntryScope {
            include_paths: vec!["apps/**/*.go".into()],
            exclude_paths: vec!["apps/web/**".into()],
        };
        let exempted = vec![Exemption {
            exemption_id: "generated".into(),
            paths: vec!["src/generated/**".into()],
            reason: "generated code".into(),
            expires_at: "2099-01-01T00:00:00Z".parse().unwrap(),
            approved_by: "owner".into(),
        }];

        assert!(!resolved.scope_matches(&scoped_out_by_ancestor));
        assert!(!resolved.is_exempt(&exempted));
    }

    #[test]
    fn same_path_compares_absolute_resolutions() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");

        assert!(basis.same_path("apps/web/src/main.go", "./apps/web/src/main.go"));
        assert!(basis.same_path("/repo/apps/web/src/main.go", "apps/web/src/main.go"));
        assert!(!basis.same_path("src/main.go", "apps/web/src/main.go"));
    }

    #[test]
    fn read_detector_reports_every_attempted_root_when_missing() {
        let basis = ScopeBasis::from_scope(&scope(), "/repo");
        let error = basis.read_detector("detectors/missing.yaml").unwrap_err();
        let normalized_error = error.replace('\\', "/");

        assert!(
            normalized_error.contains("detectors/missing.yaml"),
            "{error}"
        );
        assert!(
            normalized_error.contains("/repo/apps/web/detectors/missing.yaml"),
            "{error}"
        );
        assert!(
            normalized_error.contains("/repo/detectors/missing.yaml"),
            "{error}"
        );
    }
}
