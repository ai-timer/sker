use anyhow::{Context, Result, bail};
use sker_compiler::{MonorepoDiscoverer, WorkspaceAutoCompiler};
use sker_mcp::BundleFreshnessGuard;
use sker_schema::{
    AutoCompileOutcome, AutoCompilePolicy, MonorepoScope, RuleBundle, RuleEntry,
    WorkspaceDiscoverer,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn find_repo(path: &Path) -> Result<PathBuf> {
    let p = fs::canonicalize(path)
        .with_context(|| format!("repository not found: {}", path.display()))?;
    if p.is_file()
        && let Some(parent) = p.parent()
    {
        return Ok(parent.to_path_buf());
    }
    if !p.is_dir() {
        bail!("repository path is not a directory")
    };
    Ok(p)
}

/// Resolves the active workspace by walking upward from `--repo` (or the current
/// directory) to the `.git` boundary, so a monorepo sub-package inherits the
/// configuration chain of its ancestors.
pub fn discover_scope(explicit_repo: Option<&Path>) -> Result<MonorepoScope> {
    let cwd = std::env::current_dir().context("resolving the current working directory")?;
    MonorepoDiscoverer
        .discover_scope(&cwd, explicit_repo)
        .map_err(|error| anyhow::anyhow!("{error}"))
}

pub fn check_min_version(scope: &MonorepoScope) -> Result<()> {
    MonorepoDiscoverer
        .check_min_version(scope, CLI_VERSION)
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Directory that Git operations and diff paths are relative to: the repository
/// boundary when one exists, otherwise the active workspace root.
pub fn repository_root(scope: &MonorepoScope) -> PathBuf {
    scope
        .git_root
        .clone()
        .unwrap_or_else(|| scope.active_root.clone())
}

pub fn auto_compiler() -> WorkspaceAutoCompiler {
    WorkspaceAutoCompiler::new(CLI_VERSION)
}

pub fn auto_compile_policy(no_auto_compile: bool) -> AutoCompilePolicy {
    AutoCompilePolicy {
        enabled: !no_auto_compile,
        allow_remote_hydration: true,
        // Auto-Compile never rewrites Git-tracked projections.
        mutate_projections: false,
    }
}

pub fn freshness_guard(scope: &MonorepoScope, no_auto_compile: bool) -> Arc<BundleFreshnessGuard> {
    Arc::new(BundleFreshnessGuard::new(
        Arc::new(auto_compiler()),
        Arc::new(MonorepoDiscoverer),
        scope.clone(),
        auto_compile_policy(no_auto_compile),
        CLI_VERSION,
    ))
}

/// Discovers the active workspace and brings its bundle up to date.
pub fn prepare(
    path: Option<&Path>,
    no_auto_compile: bool,
) -> Result<(MonorepoScope, AutoCompileOutcome)> {
    let scope = discover_scope(path)?;
    let outcome = freshness_guard(&scope, no_auto_compile)
        .ensure_fresh()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok((scope, outcome))
}

pub fn load_rules(repo: &Path) -> Result<Vec<RuleEntry>> {
    let mut files = Vec::new();
    let rules = repo.join(".sker/rules");
    if rules.exists() {
        collect_rules(&rules, &mut files)?;
    }
    let playbook = repo.join(sker_schema::PLAYBOOK_CONFIG_FILE);
    if playbook.exists() {
        let cfg: serde_yaml_ng::Value = serde_yaml_ng::from_slice(
            &fs::read(&playbook).with_context(|| format!("reading {}", playbook.display()))?,
        )?;
        if let Some(list) = cfg.get("rules").and_then(|v| v.as_sequence()) {
            for p in list {
                if let Some(s) = p.as_str() {
                    let rule_path = repo.join(s);
                    if !files.contains(&rule_path) {
                        files.push(rule_path);
                    }
                }
            }
        }
    }
    let roots = [repo.to_path_buf()];
    let mut out = Vec::new();
    for f in files {
        let b = fs::read(&f).with_context(|| format!("reading {}", f.display()))?;
        let mut entry: RuleEntry = serde_yaml_ng::from_slice(&b)
            .with_context(|| format!("parsing rule {}", f.display()))?;
        embed_detector(&mut entry, Some(&f), &roots)?;
        out.push(entry);
    }
    Ok(out)
}

/// Embeds the detector file a rule references so the compiled bundle stays
/// self-contained.
///
/// A declared detector that resolves nowhere is a hard error: silently dropping
/// it would publish a bundle that enforces something other than what the
/// repository declares.
pub fn embed_detector(
    entry: &mut RuleEntry,
    rule_file: Option<&Path>,
    roots: &[PathBuf],
) -> Result<()> {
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
    if is_inline_detector(reference) {
        entry.detector_content = Some(reference.to_string());
        return Ok(());
    }

    let mut candidates = Vec::new();
    if let Some(directory) = rule_file.and_then(Path::parent) {
        candidates.push(directory.join(reference));
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join(reference));
        }
    }
    for root in roots {
        candidates.push(root.join(reference));
        candidates.push(root.join(".sker/detectors").join(reference));
        if let Some(name) = Path::new(reference).file_name() {
            candidates.push(root.join(".sker/detectors").join(name));
        }
    }

    for candidate in &candidates {
        if candidate.is_file() {
            let content = fs::read_to_string(candidate)
                .with_context(|| format!("reading detector {}", candidate.display()))?;
            entry.detector_content = Some(content);
            return Ok(());
        }
    }

    bail!(
        "rule '{}' declares detector '{}' but no detector file exists; searched: {}",
        entry.rule_id,
        reference,
        candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn is_inline_detector(reference: &str) -> bool {
    reference.contains('\n')
        || (reference.contains(':')
            && !reference.ends_with(".yaml")
            && !reference.ends_with(".yml"))
}

fn collect_rules(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect_rules(&p, files)?
        } else if p.extension().is_some_and(|x| x == "yaml" || x == "yml") {
            files.push(p)
        }
    }
    files.sort();
    Ok(())
}
pub fn bundle(repo: &Path) -> Result<RuleBundle> {
    bundle_with_override(repo, None)
}

pub fn bundle_in_scope(
    scope: &MonorepoScope,
    bundle_override: Option<&Path>,
) -> Result<RuleBundle> {
    bundle_with_override(&scope.active_root, bundle_override)
}

pub fn bundle_with_override(repo: &Path, bundle_override: Option<&Path>) -> Result<RuleBundle> {
    if let Some(path) = bundle_override {
        let archive = if path.is_dir() {
            path.join("bundle.rkyv")
        } else {
            path.to_path_buf()
        };
        let bytes = fs::read(&archive)
            .with_context(|| format!("reading bundle archive {}", archive.display()))?;
        return sker_schema::validate_bundle_archive(&bytes)
            .map_err(|error| anyhow::anyhow!("corrupt bundle archive: {error}"));
    }
    sker_schema::load_verified_bundle(repo)
        .map_err(|error| anyhow::anyhow!("{error}; run `sker compile`"))
}
pub fn atomic_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("report");
    let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let data = serde_json::to_vec_pretty(value)?;
    let result = (|| {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok::<_, anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
pub fn load_baseline(repo: &Path) -> Result<Vec<sker_schema::BaselineItem>> {
    let p = repo.join(".sker/baseline.json");
    if !p.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sker-support-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create workspace");
        fs::canonicalize(&root).expect("canonical workspace")
    }

    fn rule_yaml(detector: Option<&str>) -> String {
        let mut yaml = String::from(
            "schema_version: sker.entry/v1\n\
             rule_id: test.detector\n\
             version: 1.0.0\n\
             title: Detector resolution test rule\n\
             domain: test.detector\n\
             description: Rule used by the fail-closed detector tests.\n\
             severity: WARN\n\
             track: semantic\n\
             scope:\n\
             \x20 include_paths:\n\
             \x20   - \"**/*.go\"\n\
             signals: []\n\
             exemptions: []\n\
             overrides: []\n\
             fixtures: []\n\
             lifecycle:\n\
             \x20 kind: ordinary\n\
             \x20 cooldown_hours: 24\n\
             consult:\n\
             \x20 synonyms: []\n\
             \x20 keywords: [detector]\n\
             tags: []\n",
        );
        if let Some(detector) = detector {
            yaml.push_str(&format!("detector: {detector}\n"));
        }
        yaml
    }

    #[test]
    fn load_rules_fails_closed_when_a_declared_detector_is_missing() {
        let root = workspace("missing-detector");
        fs::create_dir_all(root.join(".sker/rules")).expect("rules dir");
        fs::write(
            root.join(".sker/rules/rule.yaml"),
            rule_yaml(Some("detectors/missing.yaml")),
        )
        .expect("rule");

        let error = load_rules(&root).expect_err("a declared detector must never be dropped");
        let message = format!("{error:#}");
        assert!(message.contains("detectors/missing.yaml"), "{message}");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn load_rules_embeds_a_detector_resolved_from_the_detectors_directory() {
        let root = workspace("embedded-detector");
        fs::create_dir_all(root.join(".sker/rules")).expect("rules dir");
        fs::create_dir_all(root.join(".sker/detectors")).expect("detectors dir");
        fs::write(
            root.join(".sker/rules/rule.yaml"),
            rule_yaml(Some("detectors/present.yaml")),
        )
        .expect("rule");
        fs::write(
            root.join(".sker/detectors/present.yaml"),
            "id: present\nlanguage: Go\nrule:\n  pattern: fmt.Printf($$$)\n",
        )
        .expect("detector");

        let rules = load_rules(&root).expect("rules");
        assert_eq!(rules.len(), 1);
        assert!(
            rules[0]
                .detector_content
                .as_deref()
                .is_some_and(|content| content.contains("id: present")),
            "detector content must be embedded"
        );

        let _ = fs::remove_dir_all(root);
    }
}
