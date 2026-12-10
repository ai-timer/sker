use sker_schema::{
    AgentConfig, MAX_L1_GUIDANCE_TOKENS, RuleBundle, count_guidance_tokens, normalize_repo_path,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
const START: &str = "<!-- sker:managed:start -->";
const END: &str = "<!-- sker:managed:end -->";

fn normalize_projection_path(relative: &str) -> std::io::Result<String> {
    normalize_repo_path(relative)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string()))
}

fn projection_path(root: &Path, relative: &str) -> std::io::Result<PathBuf> {
    let normalized = normalize_projection_path(relative)?;
    let target = root.join(&normalized);
    let canonical_root = fs::canonicalize(root)?;
    let mut current = root.to_path_buf();
    for component in Path::new(&normalized).components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("projection path contains a symlink: {}", current.display()),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(target),
            Err(error) => return Err(error),
        }
    }
    let canonical_target = fs::canonicalize(&target)?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("projection path escapes repository root: {relative}"),
        ));
    }
    Ok(target)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    pub agents_md: String,
    pub claude_md: String,
    pub skills: BTreeMap<String, String>,
}
fn managed_block(bundle: &RuleBundle) -> String {
    let mut lines = vec![
        START.to_string(),
        "1. Read the matched rule and its scope.".to_string(),
        "2. Apply the rule, then run its positive and negative fixtures.".to_string(),
        "Before changing code: run `sker consult` for the relevant paths.".to_string(),
        "After changes: run `sker check` and resolve deterministic BLOCK findings.".to_string(),
    ];
    for rule in bundle
        .rules
        .iter()
        .filter(|r| r.tags.iter().any(|t| t == "pinned_to_l1"))
        .take(3)
    {
        lines.push(format!("- pinned_to_l1: {} — {}", rule.rule_id, rule.title));
    }
    lines.push(END.into());
    lines.join("\n")
}
fn replace_managed(existing: &str, block: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(START), existing.find(END))
        && end >= start
    {
        let after = end + END.len();
        return format!("{}{}{}", &existing[..start], block, &existing[after..]);
    }
    if existing.is_empty() {
        block.into()
    } else {
        format!("{}\n\n{}", existing.trim_end(), block)
    }
}
pub fn project_guidance(
    bundle: &RuleBundle,
    root: impl AsRef<Path>,
) -> Result<Projection, std::io::Error> {
    let block = managed_block(bundle);
    if count_guidance_tokens(&block) > MAX_L1_GUIDANCE_TOKENS {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("managed guidance exceeds {MAX_L1_GUIDANCE_TOKENS} tokens"),
        ));
    }
    let root = root.as_ref();
    let agents = fs::read_to_string(root.join("AGENTS.md")).unwrap_or_default();
    let claude = fs::read_to_string(root.join("CLAUDE.md")).unwrap_or_default();
    let agents_md = replace_managed(&agents, &block);
    let claude_md = replace_managed(&claude, &block);
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for rule in &bundle.rules {
        groups
            .entry(rule.domain.clone())
            .or_default()
            .push(format!("# {}\n\n{}\n", rule.rule_id, rule.description));
    }
    let skills = groups
        .into_iter()
        .map(|(domain, content)| {
            let relative = normalize_projection_path(&format!(
                ".agents/skills/sker-{}/SKILL.md",
                domain.replace(['/', '.', '_'], "-")
            ))?;
            Ok((relative, content.join("\n")))
        })
        .collect::<Result<BTreeMap<String, String>, std::io::Error>>()?;
    Ok(Projection {
        agents_md,
        claude_md,
        skills,
    })
}

/// Writes the generated guidance for each enabled integration below a repository root.
///
/// `AGENTS.md` is always projected; every additional enabled agent contributes its
/// declared `rules_file`. Managed blocks are replaced idempotently.
pub fn write_projections(
    bundle: &RuleBundle,
    root: impl AsRef<Path>,
    agents: &[AgentConfig],
) -> Result<Projection, std::io::Error> {
    let root = root.as_ref();
    let projection = project_guidance(bundle, root)?;
    let block = managed_block(bundle);

    let mut targets: Vec<String> = vec!["AGENTS.md".into()];
    for agent in agents {
        let rules_file = agent.rules_file();
        if !targets.iter().any(|t| t == &rules_file) {
            targets.push(rules_file);
        }
    }

    let targets: Vec<_> = targets
        .iter()
        .map(|relative| Ok((relative.clone(), projection_path(root, relative)?)))
        .collect::<Result<_, std::io::Error>>()?;

    let mut agents_md = String::new();
    let mut claude_md = fs::read_to_string(root.join("CLAUDE.md")).unwrap_or_default();
    for (rel, path) in targets {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let prior = fs::read_to_string(&path).unwrap_or_default();
        let updated = replace_managed(&prior, &block);
        fs::write(&path, &updated)?;
        if rel == "AGENTS.md" {
            agents_md = updated;
        } else if rel == "CLAUDE.md" {
            claude_md = updated;
        }
    }

    // Exact delta cleanup: only clean up obsolete `sker-*` skill directories
    let active_skill_dirs: std::collections::BTreeSet<String> = bundle
        .rules
        .iter()
        .map(|r| format!("sker-{}", r.domain.replace(['/', '.', '_'], "-")))
        .collect();

    for skills_dir_rel in [".agents/skills", ".agent/skills"] {
        let dir = projection_path(root, skills_dir_rel)?;
        let Ok(metadata) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("skills directory contains a symlink: {}", dir.display()),
            ));
        }
        if metadata.is_dir()
            && let Ok(entries) = fs::read_dir(&dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                {
                    // Strictly clean up sker-* directories not in active set, leave other third-party skills intact
                    if name.starts_with("sker-") && !active_skill_dirs.contains(name) {
                        fs::remove_dir_all(&path)?;
                    }
                }
            }
        }
    }

    for (relative, content) in &projection.skills {
        let path = projection_path(root, relative)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)?;
    }
    Ok(Projection {
        agents_md,
        claude_md,
        skills: projection.skills,
    })
}

/// Reads the agents enabled by a repository's `.sker.yaml`.
///
/// Defaults to the universal preset when the file is absent, unreadable or lists
/// no recognised agent.
pub fn read_configured_agents(repo_root: &Path) -> Vec<AgentConfig> {
    let config_path = repo_root.join(sker_schema::REPOSITORY_CONFIG_FILE);
    let fallback = || vec![AgentConfig::Preset("universal".into())];
    let Ok(bytes) = fs::read(&config_path) else {
        return fallback();
    };
    let Ok(document) = serde_yaml_ng::from_slice::<serde_yaml_ng::Value>(&bytes) else {
        return fallback();
    };
    let Some(sequence) = document
        .get("agents")
        .or_else(|| document.get("integrations"))
        .or_else(|| document.get("hosts"))
        .and_then(|value| value.as_sequence())
    else {
        return fallback();
    };
    let agents: Vec<AgentConfig> = sequence
        .iter()
        .filter_map(|item| serde_yaml_ng::from_value::<AgentConfig>(item.clone()).ok())
        .collect();
    if agents.is_empty() {
        return fallback();
    }
    agents
}

/// Reports every projection path whose on-disk content differs from what
/// `write_projections` would produce, without writing anything.
pub fn detect_projection_drift(
    bundle: &RuleBundle,
    root: impl AsRef<Path>,
    agents: &[AgentConfig],
) -> Result<Vec<String>, std::io::Error> {
    let root = root.as_ref();
    let projection = project_guidance(bundle, root)?;
    let block = managed_block(bundle);

    let mut targets: Vec<String> = vec!["AGENTS.md".into()];
    for agent in agents {
        let rules_file = agent.rules_file();
        if !targets.iter().any(|target| target == &rules_file) {
            targets.push(rules_file);
        }
    }

    let mut drift = Vec::new();
    for relative in targets {
        let path = projection_path(root, &relative)?;
        let existing = fs::read_to_string(&path).unwrap_or_default();
        if replace_managed(&existing, &block) != existing {
            drift.push(relative);
        }
    }

    for (relative, content) in &projection.skills {
        let path = projection_path(root, relative)?;
        match fs::read_to_string(&path) {
            Ok(existing) if &existing == content => {}
            _ => drift.push(relative.clone()),
        }
    }

    let active_skill_dirs: std::collections::BTreeSet<String> = bundle
        .rules
        .iter()
        .map(|rule| format!("sker-{}", rule.domain.replace(['/', '.', '_'], "-")))
        .collect();
    for skills_dir_rel in [".agents/skills", ".agent/skills"] {
        let dir = projection_path(root, skills_dir_rel)?;
        let Ok(metadata) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("skills directory contains a symlink: {}", dir.display()),
            ));
        }
        if !metadata.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir)?.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name.starts_with("sker-") && !active_skill_dirs.contains(name) {
                drift.push(format!("{skills_dir_rel}/{name}"));
            }
        }
    }

    drift.sort();
    drift.dedup();
    Ok(drift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleMetadata, RuleBundle, RuleEntry};

    fn make_test_bundle(domains: &[&str]) -> RuleBundle {
        let rules = domains
            .iter()
            .enumerate()
            .map(|(i, &d)| RuleEntry {
                schema_version: "sker.entry/v1".into(),
                rule_id: format!("test.rule.{i}"),
                version: "1.0.0".into(),
                title: format!("Test Rule {i}"),
                domain: d.into(),
                description: format!("Description for rule {i}"),
                rationale: None,
                severity: sker_schema::RuleSeverity::Block,
                track: sker_schema::RuleTrack::Deterministic,
                scope: sker_schema::EntryScope {
                    include_paths: vec!["**/*".into()],
                    exclude_paths: vec![],
                },
                signals: vec![],
                detector: None,
                detector_content: None,
                exemptions: vec![],
                overrides: vec![],
                fixtures: vec![],
                compliant_alternatives: Some(vec![]),
                lifecycle: sker_schema::Lifecycle {
                    kind: sker_schema::LifecycleKind::Ordinary,
                    cooldown_hours: Some(24),
                    hotfix_expires_at: None,
                    review_by: None,
                },
                consult: sker_schema::ConsultMetadata {
                    synonyms: vec![],
                    keywords: vec![],
                },
                tags: vec![],
            })
            .collect();

        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules,
            metadata: BundleMetadata {
                created_at: "2026-11-21T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_projections_rejects_symlinked_output_ancestors() {
        use std::os::unix::fs::symlink;

        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = std::env::temp_dir().join(format!(
            "sker-test-proj-symlinks-{}-{unique_id}",
            std::process::id()
        ));
        let repo = temp.join("repo");
        let outside = temp.join("outside");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, repo.join(".custom")).unwrap();
        let bundle = make_test_bundle(&["safe-domain"]);
        let agents = [sker_schema::AgentConfig::Custom(
            sker_schema::CustomAgentConfig {
                name: "custom".into(),
                rules_file: ".custom/rules.md".into(),
                mcp_file: None,
            },
        )];

        let error = write_projections(&bundle, &repo, &agents).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!outside.join("rules.md").exists());
        assert!(!repo.join("AGENTS.md").exists());

        let outside_skills = outside.join("skills");
        fs::create_dir_all(outside_skills.join("sker-obsolete")).unwrap();
        fs::write(outside_skills.join("sker-obsolete/SKILL.md"), "untouched").unwrap();
        fs::create_dir_all(repo.join(".agents")).unwrap();
        symlink(&outside_skills, repo.join(".agents/skills")).unwrap();
        assert!(write_projections(&bundle, &repo, &[]).is_err());
        assert_eq!(
            fs::read_to_string(outside_skills.join("sker-obsolete/SKILL.md")).unwrap(),
            "untouched"
        );
        let _ = fs::remove_dir_all(temp);
    }

    #[test]
    fn write_projections_rejects_escaping_custom_rule_paths_before_writing() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = std::env::temp_dir().join(format!(
            "sker-test-proj-paths-{}-{unique_id}",
            std::process::id()
        ));
        let repo = temp.join("repo");
        let outside = temp.join("escaped.md");
        fs::create_dir_all(&repo).unwrap();
        fs::write(&outside, "untouched").unwrap();
        let bundle = make_test_bundle(&["safe-domain"]);

        for rules_file in [outside.display().to_string(), "../escaped.md".into()] {
            let agents = [sker_schema::AgentConfig::Custom(
                sker_schema::CustomAgentConfig {
                    name: "custom".into(),
                    rules_file,
                    mcp_file: None,
                },
            )];
            let error = write_projections(&bundle, &repo, &agents).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
            assert!(!repo.join("AGENTS.md").exists());
        }

        let agents = [sker_schema::AgentConfig::Custom(
            sker_schema::CustomAgentConfig {
                name: "custom".into(),
                rules_file: ".custom/rules.md".into(),
                mcp_file: None,
            },
        )];
        write_projections(&bundle, &repo, &agents).unwrap();
        assert!(repo.join(".custom/rules.md").exists());
        let _ = fs::remove_dir_all(temp);
    }

    #[test]
    fn projection_drift_is_reported_without_writing() {
        let temp =
            std::env::temp_dir().join(format!("sker-test-projection-drift-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        let bundle = make_test_bundle(&["active-domain"]);
        write_projections(&bundle, &temp, &[]).unwrap();
        assert_eq!(
            detect_projection_drift(&bundle, &temp, &[]).unwrap(),
            Vec::<String>::new()
        );

        let agents_md = temp.join("AGENTS.md");
        fs::write(&agents_md, "hand edited\n").unwrap();
        assert_eq!(
            detect_projection_drift(&bundle, &temp, &[]).unwrap(),
            vec!["AGENTS.md".to_string()]
        );
        assert_eq!(fs::read_to_string(&agents_md).unwrap(), "hand edited\n");

        fs::create_dir_all(temp.join(".agents/skills/sker-obsolete-domain")).unwrap();
        let mut drift = detect_projection_drift(&bundle, &temp, &[]).unwrap();
        drift.sort();
        assert_eq!(
            drift,
            vec![
                ".agents/skills/sker-obsolete-domain".to_string(),
                "AGENTS.md".to_string(),
            ]
        );
        assert!(temp.join(".agents/skills/sker-obsolete-domain").is_dir());

        let _ = fs::remove_dir_all(temp);
    }

    #[test]
    fn write_projections_cleans_only_obsolete_sker_skills_and_preserves_others() {
        let temp = std::env::temp_dir().join(format!("sker-test-proj-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();

        let skills_dir = temp.join(".agents/skills");
        fs::create_dir_all(skills_dir.join("user-custom")).unwrap();
        fs::write(
            skills_dir.join("user-custom/SKILL.md"),
            "# User Custom Skill",
        )
        .unwrap();

        fs::create_dir_all(skills_dir.join("sker-obsolete-domain")).unwrap();
        fs::write(
            skills_dir.join("sker-obsolete-domain/SKILL.md"),
            "# Obsolete Sker Skill",
        )
        .unwrap();

        let bundle = make_test_bundle(&["active-domain"]);
        let agents = [
            AgentConfig::Preset("universal".into()),
            AgentConfig::Preset("antigravity".into()),
        ];
        write_projections(&bundle, &temp, &agents).unwrap();

        assert!(
            skills_dir.join("user-custom/SKILL.md").exists(),
            "Non-sker user skills must be preserved"
        );
        assert!(
            !skills_dir.join("sker-obsolete-domain").exists(),
            "Obsolete sker-* skills must be deleted"
        );
        assert!(
            skills_dir.join("sker-active-domain/SKILL.md").exists(),
            "Active sker-* skills must be generated"
        );
        assert!(
            temp.join(".agent/rules/sker.md").exists(),
            "Antigravity rules must be projected"
        );

        let _ = fs::remove_dir_all(temp);
    }
}
