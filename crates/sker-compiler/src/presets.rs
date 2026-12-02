use sker_schema::{
    ConflictPolicy, ImportReport, Language, PresetCatalog, PresetError, PresetRuleSummary,
    PresetSummary, RemotePlaybookRef, RemotePlaybookSync, RuleEntry, RuleSourceKind,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::{
    RemoteSyncer,
    fixtures::{validate_fixtures, validate_fixtures_with_roots},
};

struct EmbeddedRuleFile {
    rel_path: &'static str,
    content: &'static str,
}

struct EmbeddedPresetPack {
    pack_id: &'static str,
    aliases: &'static [&'static str],
    language: Language,
    version: &'static str,
    description: &'static str,
    rules: &'static [EmbeddedRuleFile],
    fixtures: &'static [EmbeddedRuleFile],
}

// SQL Preset
const SQL_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/rules/sql-no-drop-table.yaml",
        content: include_str!("../../../presets/preset-sql/rules/sql-no-drop-table.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/rules/sql-injection-defense.yaml",
        content: include_str!("../../../presets/preset-sql/rules/sql-injection-defense.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/rules/sql-limit-required.yaml",
        content: include_str!("../../../presets/preset-sql/rules/sql-limit-required.yaml"),
    },
];

const SQL_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/drop_table_pos.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/drop_table_pos.sql"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/drop_table_neg.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/drop_table_neg.sql"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/injection_pos.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/injection_pos.sql"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/injection_neg.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/injection_neg.sql"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/limit_pos.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/limit_pos.sql"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-sql/fixtures/limit_neg.sql",
        content: include_str!("../../../presets/preset-sql/fixtures/limit_neg.sql"),
    },
];

// Dockerfile Preset
const DOCKERFILE_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/rules/dockerfile-non-root-user.yaml",
        content: include_str!(
            "../../../presets/preset-dockerfile/rules/dockerfile-non-root-user.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/rules/dockerfile-no-latest-tag.yaml",
        content: include_str!(
            "../../../presets/preset-dockerfile/rules/dockerfile-no-latest-tag.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/rules/dockerfile-no-sensitive-secret.yaml",
        content: include_str!(
            "../../../presets/preset-dockerfile/rules/dockerfile-no-sensitive-secret.yaml"
        ),
    },
];

const DOCKERFILE_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/user_root_pos.dockerfile",
        content: include_str!(
            "../../../presets/preset-dockerfile/fixtures/user_root_pos.dockerfile"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/user_root_neg.dockerfile",
        content: include_str!(
            "../../../presets/preset-dockerfile/fixtures/user_root_neg.dockerfile"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/latest_tag_pos.dockerfile",
        content: include_str!(
            "../../../presets/preset-dockerfile/fixtures/latest_tag_pos.dockerfile"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/latest_tag_neg.dockerfile",
        content: include_str!(
            "../../../presets/preset-dockerfile/fixtures/latest_tag_neg.dockerfile"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/secret_pos.dockerfile",
        content: include_str!("../../../presets/preset-dockerfile/fixtures/secret_pos.dockerfile"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-dockerfile/fixtures/secret_neg.dockerfile",
        content: include_str!("../../../presets/preset-dockerfile/fixtures/secret_neg.dockerfile"),
    },
];

// HCL / Terraform Preset
const HCL_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/rules/hcl-security-group-open-world.yaml",
        content: include_str!(
            "../../../presets/preset-hcl/rules/hcl-security-group-open-world.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/rules/hcl-no-plaintext-credentials.yaml",
        content: include_str!(
            "../../../presets/preset-hcl/rules/hcl-no-plaintext-credentials.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/rules/hcl-s3-no-public-read-write.yaml",
        content: include_str!("../../../presets/preset-hcl/rules/hcl-s3-no-public-read-write.yaml"),
    },
];

const HCL_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/sg_open_pos.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/sg_open_pos.tf"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/sg_open_neg.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/sg_open_neg.tf"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/creds_pos.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/creds_pos.tf"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/creds_neg.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/creds_neg.tf"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/s3_public_pos.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/s3_public_pos.tf"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-hcl/fixtures/s3_public_neg.tf",
        content: include_str!("../../../presets/preset-hcl/fixtures/s3_public_neg.tf"),
    },
];

// Java Preset
const JAVA_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/rules/java-no-unsafe-deserialization.yaml",
        content: include_str!(
            "../../../presets/preset-java/rules/java-no-unsafe-deserialization.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/rules/java-no-unsalted-md5.yaml",
        content: include_str!("../../../presets/preset-java/rules/java-no-unsalted-md5.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/rules/java-no-xxe-injection.yaml",
        content: include_str!("../../../presets/preset-java/rules/java-no-xxe-injection.yaml"),
    },
];

const JAVA_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/deserialization_pos.java",
        content: include_str!("../../../presets/preset-java/fixtures/deserialization_pos.java"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/deserialization_neg.java",
        content: include_str!("../../../presets/preset-java/fixtures/deserialization_neg.java"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/hash_pos.java",
        content: include_str!("../../../presets/preset-java/fixtures/hash_pos.java"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/hash_neg.java",
        content: include_str!("../../../presets/preset-java/fixtures/hash_neg.java"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/xxe_pos.java",
        content: include_str!("../../../presets/preset-java/fixtures/xxe_pos.java"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-java/fixtures/xxe_neg.java",
        content: include_str!("../../../presets/preset-java/fixtures/xxe_neg.java"),
    },
];

// Go Preset
const GO_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/rules/go-no-http-default-get.yaml",
        content: include_str!("../../../presets/preset-go/rules/go-no-http-default-get.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/rules/go-no-exec-shell-c.yaml",
        content: include_str!("../../../presets/preset-go/rules/go-no-exec-shell-c.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/rules/go-no-tls-insecure-skip-verify.yaml",
        content: include_str!(
            "../../../presets/preset-go/rules/go-no-tls-insecure-skip-verify.yaml"
        ),
    },
];

const GO_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/http_get_pos.go",
        content: include_str!("../../../presets/preset-go/fixtures/http_get_pos.go"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/http_get_neg.go",
        content: include_str!("../../../presets/preset-go/fixtures/http_get_neg.go"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/exec_shell_pos.go",
        content: include_str!("../../../presets/preset-go/fixtures/exec_shell_pos.go"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/exec_shell_neg.go",
        content: include_str!("../../../presets/preset-go/fixtures/exec_shell_neg.go"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/tls_skip_pos.go",
        content: include_str!("../../../presets/preset-go/fixtures/tls_skip_pos.go"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-go/fixtures/tls_skip_neg.go",
        content: include_str!("../../../presets/preset-go/fixtures/tls_skip_neg.go"),
    },
];

// Python Preset
const PYTHON_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/rules/py-no-eval.yaml",
        content: include_str!("../../../presets/preset-python/rules/py-no-eval.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/rules/py-no-yaml-unsafe-load.yaml",
        content: include_str!("../../../presets/preset-python/rules/py-no-yaml-unsafe-load.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/rules/py-no-pickle-loads.yaml",
        content: include_str!("../../../presets/preset-python/rules/py-no-pickle-loads.yaml"),
    },
];

const PYTHON_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/eval_pos.py",
        content: include_str!("../../../presets/preset-python/fixtures/eval_pos.py"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/eval_neg.py",
        content: include_str!("../../../presets/preset-python/fixtures/eval_neg.py"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/yaml_load_pos.py",
        content: include_str!("../../../presets/preset-python/fixtures/yaml_load_pos.py"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/yaml_load_neg.py",
        content: include_str!("../../../presets/preset-python/fixtures/yaml_load_neg.py"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/pickle_pos.py",
        content: include_str!("../../../presets/preset-python/fixtures/pickle_pos.py"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-python/fixtures/pickle_neg.py",
        content: include_str!("../../../presets/preset-python/fixtures/pickle_neg.py"),
    },
];

// TypeScript Preset
const TYPESCRIPT_RULES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/rules/ts-no-eval.yaml",
        content: include_str!("../../../presets/preset-typescript/rules/ts-no-eval.yaml"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/rules/ts-no-innerhtml-assignment.yaml",
        content: include_str!(
            "../../../presets/preset-typescript/rules/ts-no-innerhtml-assignment.yaml"
        ),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/rules/ts-no-as-any.yaml",
        content: include_str!("../../../presets/preset-typescript/rules/ts-no-as-any.yaml"),
    },
];

const TYPESCRIPT_FIXTURES: &[EmbeddedRuleFile] = &[
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/eval_pos.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/eval_pos.ts"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/eval_neg.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/eval_neg.ts"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/innerhtml_pos.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/innerhtml_pos.ts"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/innerhtml_neg.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/innerhtml_neg.ts"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/as_any_pos.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/as_any_pos.ts"),
    },
    EmbeddedRuleFile {
        rel_path: "presets/preset-typescript/fixtures/as_any_neg.ts",
        content: include_str!("../../../presets/preset-typescript/fixtures/as_any_neg.ts"),
    },
];

const ALL_PACKS: &[EmbeddedPresetPack] = &[
    EmbeddedPresetPack {
        pack_id: "preset-go",
        aliases: &["go", "preset-go", "golang"],
        language: Language::Go,
        version: "0.2.1",
        description: "Standard Go rules for HTTP client timeouts, shell execution safety, and TLS verification",
        rules: GO_RULES,
        fixtures: GO_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-python",
        aliases: &["python", "preset-python", "py"],
        language: Language::Python,
        version: "0.2.1",
        description: "Standard Python rules for eval() prohibition, safe YAML loading, and pickle deserialization",
        rules: PYTHON_RULES,
        fixtures: PYTHON_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-typescript",
        aliases: &["typescript", "preset-typescript", "ts"],
        language: Language::Typescript,
        version: "0.2.1",
        description: "Standard TypeScript rules for eval() prohibition, XSS-safe DOM updates, and type-safe casts",
        rules: TYPESCRIPT_RULES,
        fixtures: TYPESCRIPT_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-java",
        aliases: &["java", "preset-java"],
        language: Language::Java,
        version: "0.2.1",
        description: "Standard Java rules for unsafe deserialization, weak MD5 hashing, and XML external entity injection",
        rules: JAVA_RULES,
        fixtures: JAVA_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-sql",
        aliases: &["sql", "preset-sql"],
        language: Language::Sql,
        version: "0.2.1",
        description: "Standard SQL rules for injection prevention, drop table interception, and unbounded queries",
        rules: SQL_RULES,
        fixtures: SQL_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-dockerfile",
        aliases: &["dockerfile", "preset-dockerfile", "docker"],
        language: Language::Dockerfile,
        version: "0.2.1",
        description: "Standard Dockerfile security rules for non-root execution, immutable tags, and secret leaks",
        rules: DOCKERFILE_RULES,
        fixtures: DOCKERFILE_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-hcl",
        aliases: &["hcl", "preset-hcl", "terraform", "preset-terraform", "tf"],
        language: Language::Hcl,
        version: "0.2.1",
        description: "Standard Terraform/HCL rules for open security groups, plaintext credentials, and public S3 buckets",
        rules: HCL_RULES,
        fixtures: HCL_FIXTURES,
    },
];

/// Detailed view of a single rule inside a preset pack, including raw YAML and fixtures.
#[derive(Debug, Clone)]
pub struct PresetRuleDetails {
    pub rule: RuleEntry,
    pub raw_yaml: String,
    pub fixtures: Vec<(String, String)>,
}

/// Detailed view of an embedded preset pack for `sker rule template show`.
#[derive(Debug, Clone)]
pub struct PresetPackDetails {
    pub pack_id: String,
    pub language: Language,
    pub version: String,
    pub description: String,
    pub rules: Vec<PresetRuleDetails>,
}

fn find_pack(pack_id: &str) -> Result<&'static EmbeddedPresetPack, PresetError> {
    let norm = pack_id.trim().to_ascii_lowercase();
    ALL_PACKS
        .iter()
        .find(|p| p.aliases.iter().any(|a| a.eq_ignore_ascii_case(&norm)))
        .ok_or_else(|| PresetError::UnknownPack {
            pack_id: pack_id.to_string(),
        })
}

fn filter_rules_by_only(
    rules: Vec<RuleEntry>,
    only: Option<&[String]>,
) -> Result<Vec<RuleEntry>, PresetError> {
    let Some(ids) = only else {
        return Ok(rules);
    };
    let requested: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if requested.is_empty() {
        return Ok(rules);
    }
    let filtered: Vec<RuleEntry> = rules
        .into_iter()
        .filter(|r| {
            requested
                .iter()
                .any(|id| id == &r.rule_id || id == &r.rule_id.replace('.', "-"))
        })
        .collect();
    for req in &requested {
        if !filtered
            .iter()
            .any(|r| req == &r.rule_id || req == &r.rule_id.replace('.', "-"))
        {
            return Err(PresetError::ImportIo {
                detail: format!("rule '{req}' not found in requested pack/source"),
            });
        }
    }
    Ok(filtered)
}

fn apply_import_plan(
    pack_id: &str,
    parsed_rules: Vec<RuleEntry>,
    fixtures: &[(String, String)],
    repo_root: &Path,
    on_conflict: ConflictPolicy,
    dry_run: bool,
) -> Result<ImportReport, PresetError> {
    let rules_dir = repo_root.join(".sker/rules");
    if !dry_run {
        fs::create_dir_all(&rules_dir).map_err(|e| PresetError::ImportIo {
            detail: format!("creating {}: {e}", rules_dir.display()),
        })?;
        for (rel_path, content) in fixtures {
            let dest = repo_root.join(rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| PresetError::ImportIo {
                    detail: format!("creating fixture dir {}: {e}", parent.display()),
                })?;
            }
            fs::write(&dest, content).map_err(|e| PresetError::ImportIo {
                detail: format!("writing fixture {}: {e}", dest.display()),
            })?;
        }
    }

    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let mut renamed = Vec::new();

    for mut rule in parsed_rules {
        let target_filename = format!("{}.yaml", rule.rule_id);
        let target_path = rules_dir.join(&target_filename);

        if target_path.exists() {
            match on_conflict {
                ConflictPolicy::Skip => {
                    skipped.push(rule.rule_id);
                }
                ConflictPolicy::Rename => {
                    let original_id = rule.rule_id.clone();
                    let mut new_id = format!("{original_id}-imported");
                    let mut counter = 2;
                    while rules_dir.join(format!("{new_id}.yaml")).exists() {
                        new_id = format!("{original_id}-imported-{counter}");
                        counter += 1;
                    }
                    rule.rule_id = new_id.clone();
                    if !dry_run {
                        let yaml_str =
                            serde_yaml_ng::to_string(&rule).map_err(|e| PresetError::ImportIo {
                                detail: format!("serializing renamed rule {new_id}: {e}"),
                            })?;
                        let new_target = rules_dir.join(format!("{new_id}.yaml"));
                        fs::write(&new_target, yaml_str).map_err(|e| PresetError::ImportIo {
                            detail: format!("writing {}: {e}", new_target.display()),
                        })?;
                    }
                    renamed.push((original_id, new_id));
                }
            }
        } else {
            if !dry_run {
                let yaml_str =
                    serde_yaml_ng::to_string(&rule).map_err(|e| PresetError::ImportIo {
                        detail: format!("serializing rule {}: {e}", rule.rule_id),
                    })?;
                fs::write(&target_path, yaml_str).map_err(|e| PresetError::ImportIo {
                    detail: format!("writing {}: {e}", target_path.display()),
                })?;
            }
            imported.push(rule.rule_id);
        }
    }

    Ok(ImportReport {
        pack_id: pack_id.to_string(),
        imported_rule_ids: imported,
        skipped_rule_ids: skipped,
        renamed_rule_ids: renamed,
        dry_run,
    })
}

/// Embedded catalog providing offline listing and regression-verified importing of preset packs.
#[derive(Debug, Default, Clone)]
pub struct EmbeddedPresetCatalog;

impl EmbeddedPresetCatalog {
    pub fn new() -> Self {
        Self
    }

    /// Inspect full rule metadata, YAML, and fixture contents for a preset pack.
    pub fn inspect(&self, pack_id: &str) -> Result<PresetPackDetails, PresetError> {
        let pack = find_pack(pack_id)?;
        let mut rules = Vec::new();
        for r_file in pack.rules {
            let rule: RuleEntry =
                serde_yaml_ng::from_str(r_file.content).map_err(|e| PresetError::ImportIo {
                    detail: format!("failed to parse embedded rule {}: {e}", r_file.rel_path),
                })?;
            let fixture_paths: HashSet<&str> =
                rule.fixtures.iter().map(|f| f.path.as_str()).collect();
            let fixtures = pack
                .fixtures
                .iter()
                .filter(|f| fixture_paths.contains(f.rel_path))
                .map(|f| (f.rel_path.to_string(), f.content.to_string()))
                .collect();
            rules.push(PresetRuleDetails {
                rule,
                raw_yaml: r_file.content.to_string(),
                fixtures,
            });
        }
        Ok(PresetPackDetails {
            pack_id: pack.pack_id.to_string(),
            language: pack.language,
            version: pack.version.to_string(),
            description: pack.description.to_string(),
            rules,
        })
    }

    /// Import a preset pack with optional `--only` rule filter and `--dry-run` preview.
    pub fn import_with_options(
        &self,
        pack_id: &str,
        repo_root: &Path,
        on_conflict: ConflictPolicy,
        only: Option<&[String]>,
        dry_run: bool,
    ) -> Result<ImportReport, PresetError> {
        let pack = find_pack(pack_id)?;

        let mut parsed_rules = Vec::new();
        for r_file in pack.rules {
            let rule: RuleEntry =
                serde_yaml_ng::from_str(r_file.content).map_err(|e| PresetError::ImportIo {
                    detail: format!("failed to parse embedded rule {}: {e}", r_file.rel_path),
                })?;
            parsed_rules.push(rule);
        }

        let selected_rules = filter_rules_by_only(parsed_rules, only)?;

        // Before importing, every selected rule must pass fixture regression validation!
        validate_fixtures(&selected_rules).map_err(|e| match e {
            sker_schema::CompileError::FixtureFailure { rule_id, .. } => {
                PresetError::FixtureRegression { rule_id }
            }
            other => PresetError::ImportIo {
                detail: other.to_string(),
            },
        })?;

        let selected_fixture_paths: HashSet<String> = selected_rules
            .iter()
            .flat_map(|r| r.fixtures.iter().map(|f| f.path.clone()))
            .collect();
        let fixtures: Vec<(String, String)> = pack
            .fixtures
            .iter()
            .filter(|f| selected_fixture_paths.contains(f.rel_path))
            .map(|f| (f.rel_path.to_string(), f.content.to_string()))
            .collect();

        apply_import_plan(
            pack.pack_id,
            selected_rules,
            &fixtures,
            repo_root,
            on_conflict,
            dry_run,
        )
    }
}

fn collect_yaml_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), PresetError> {
    let entries = fs::read_dir(dir).map_err(|e| PresetError::ImportIo {
        detail: format!("reading {}: {e}", dir.display()),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| PresetError::ImportIo {
            detail: format!("reading entry in {}: {e}", dir.display()),
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_yaml_files(&path, out)?;
        } else if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("yaml" | "yml")
        ) {
            out.push(path);
        }
    }
    Ok(())
}

/// Import rules from a local directory or a remote HTTPS/file `.tar.gz` playbook archive.
pub fn import_from_source(
    from: &str,
    pack: &str,
    repo_root: &Path,
    on_conflict: ConflictPolicy,
    only: Option<&[String]>,
    dry_run: bool,
) -> Result<ImportReport, PresetError> {
    let source_root = if from.starts_with("https://")
        || from.starts_with("http://")
        || from.starts_with("file://")
        || from.ends_with(".tar.gz")
        || from.ends_with(".tgz")
    {
        let url = if from.starts_with("https://")
            || from.starts_with("http://")
            || from.starts_with("file://")
        {
            from.to_string()
        } else {
            let abs = fs::canonicalize(from).map_err(|e| PresetError::ImportIo {
                detail: format!("resolving archive path {from}: {e}"),
            })?;
            format!("file://{}", abs.display())
        };
        let remote_ref = RemotePlaybookRef {
            source_id: "template-import".to_string(),
            kind: RuleSourceKind::CentralPlaybook,
            url,
            ref_name: None,
            token_env: None,
            version: None,
            subpath: None,
        };
        let syncer = RemoteSyncer::new();
        let report = syncer
            .sync(&remote_ref)
            .map_err(|e| PresetError::ImportIo {
                detail: format!("fetching external playbook {from}: {e}"),
            })?;
        report.cached_path
    } else {
        let path = PathBuf::from(from);
        if !path.is_dir() {
            return Err(PresetError::ImportIo {
                detail: format!("source path does not exist or is not a directory: {from}"),
            });
        }
        path
    };

    let pack_norm = pack.trim().to_ascii_lowercase();
    let candidate_dirs: Vec<PathBuf> = if pack_norm == "all" || pack_norm == "*" {
        vec![source_root.clone()]
    } else {
        let mut dirs = Vec::new();
        for rel in [
            format!("presets/preset-{pack_norm}/rules"),
            format!("presets/{pack_norm}/rules"),
            format!("preset-{pack_norm}/rules"),
            format!("{pack_norm}/rules"),
            "rules".to_string(),
        ] {
            let p = source_root.join(&rel);
            if p.is_dir() {
                dirs.push(p);
            }
        }
        if dirs.is_empty() {
            dirs.push(source_root.clone());
        }
        dirs
    };

    let mut yaml_files = Vec::new();
    for dir in &candidate_dirs {
        collect_yaml_files(dir, &mut yaml_files)?;
        if !yaml_files.is_empty() {
            break;
        }
    }
    yaml_files.sort();

    let mut parsed_rules = Vec::new();
    for file in yaml_files {
        let raw = fs::read_to_string(&file).map_err(|e| PresetError::ImportIo {
            detail: format!("reading {}: {e}", file.display()),
        })?;
        if let Ok(rule) = serde_yaml_ng::from_str::<RuleEntry>(&raw)
            && rule.schema_version == "sker.entry/v1"
        {
            parsed_rules.push(rule);
        }
    }
    if parsed_rules.is_empty() {
        return Err(PresetError::ImportIo {
            detail: format!("no valid sker.entry/v1 rules found in {from} for pack '{pack}'"),
        });
    }

    let selected_rules = filter_rules_by_only(parsed_rules, only)?;
    let mut rule_roots = BTreeMap::new();
    for r in &selected_rules {
        rule_roots.insert(r.rule_id.clone(), source_root.clone());
    }
    validate_fixtures_with_roots(&selected_rules, &rule_roots).map_err(|e| match e {
        sker_schema::CompileError::FixtureFailure { rule_id, .. } => {
            PresetError::FixtureRegression { rule_id }
        }
        other => PresetError::ImportIo {
            detail: other.to_string(),
        },
    })?;

    let mut fixtures = Vec::new();
    let mut seen_fixtures = HashSet::new();
    for rule in &selected_rules {
        for f in &rule.fixtures {
            if seen_fixtures.insert(f.path.clone()) {
                let src = source_root.join(&f.path);
                if src.is_file() {
                    let content = fs::read_to_string(&src).map_err(|e| PresetError::ImportIo {
                        detail: format!("reading fixture {}: {e}", src.display()),
                    })?;
                    fixtures.push((f.path.clone(), content));
                }
            }
        }
    }

    apply_import_plan(
        pack,
        selected_rules,
        &fixtures,
        repo_root,
        on_conflict,
        dry_run,
    )
}

impl PresetCatalog for EmbeddedPresetCatalog {
    fn list(&self) -> Vec<PresetSummary> {
        ALL_PACKS
            .iter()
            .map(|pack| {
                let mut entries = Vec::new();
                let mut rules = Vec::new();
                for r in pack.rules {
                    match serde_yaml_ng::from_str::<RuleEntry>(r.content) {
                        Ok(e) => {
                            entries.push(e.rule_id.clone());
                            rules.push(PresetRuleSummary {
                                rule_id: e.rule_id,
                                title: e.title,
                                severity: e.severity,
                            });
                        }
                        Err(err) => {
                            eprintln!(
                                "Warning: failed to parse embedded preset rule {}: {err}",
                                r.rel_path
                            );
                        }
                    }
                }

                PresetSummary {
                    pack_id: pack.pack_id.to_string(),
                    language: pack.language,
                    version: pack.version.to_string(),
                    rule_count: pack.rules.len(),
                    description: pack.description.to_string(),
                    entries,
                    rules,
                }
            })
            .collect()
    }

    fn import(
        &self,
        pack_id: &str,
        repo_root: &Path,
        on_conflict: ConflictPolicy,
    ) -> Result<ImportReport, PresetError> {
        self.import_with_options(pack_id, repo_root, on_conflict, None, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_catalog_list() {
        let catalog = EmbeddedPresetCatalog::new();
        let list = catalog.list();
        assert_eq!(list.len(), 7);
        let ids: Vec<_> = list.iter().map(|p| p.pack_id.as_str()).collect();
        assert!(ids.contains(&"preset-go"));
        assert!(ids.contains(&"preset-python"));
        assert!(ids.contains(&"preset-typescript"));
        assert!(ids.contains(&"preset-java"));
        assert!(ids.contains(&"preset-sql"));
        assert!(ids.contains(&"preset-dockerfile"));
        assert!(ids.contains(&"preset-hcl"));
    }

    #[test]
    fn test_all_seven_presets_pass_validate_fixtures() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo_root = std::env::temp_dir().join(format!("sker_all_presets_{unique_id}"));
        fs::create_dir_all(&repo_root).unwrap();

        let catalog = EmbeddedPresetCatalog::new();
        for summary in catalog.list() {
            let report = match catalog.import(&summary.pack_id, &repo_root, ConflictPolicy::Skip) {
                Ok(r) => r,
                Err(e) => {
                    let pack = ALL_PACKS
                        .iter()
                        .find(|p| p.pack_id == summary.pack_id)
                        .unwrap();
                    let rules: Vec<RuleEntry> = pack
                        .rules
                        .iter()
                        .map(|r| serde_yaml_ng::from_str(r.content).unwrap())
                        .collect();
                    let detail = validate_fixtures(&rules);
                    panic!(
                        "pack {} failed: {e}; validate_fixtures={detail:?}",
                        summary.pack_id
                    );
                }
            };
            assert_eq!(report.imported_rule_ids.len(), 3);
        }

        let _ = fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn test_embedded_catalog_import_and_conflict_handling() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo_root = std::env::temp_dir().join(format!("sker_preset_test_{unique_id}"));
        fs::create_dir_all(&repo_root).unwrap();

        let catalog = EmbeddedPresetCatalog::new();

        // Import using alias "terraform"
        let report = catalog
            .import("terraform", &repo_root, ConflictPolicy::Skip)
            .unwrap();
        assert_eq!(report.pack_id, "preset-hcl");
        assert_eq!(report.imported_rule_ids.len(), 3);
        assert_eq!(report.skipped_rule_ids.len(), 0);

        // Second import with ConflictPolicy::Skip -> all skipped
        let report_skip = catalog
            .import("hcl", &repo_root, ConflictPolicy::Skip)
            .unwrap();
        assert_eq!(report_skip.imported_rule_ids.len(), 0);
        assert_eq!(report_skip.skipped_rule_ids.len(), 3);

        // Third import with ConflictPolicy::Rename -> renamed
        let report_rename = catalog
            .import("preset-hcl", &repo_root, ConflictPolicy::Rename)
            .unwrap();
        assert_eq!(report_rename.renamed_rule_ids.len(), 3);

        let _ = fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn test_inspect_only_and_dry_run() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo_root = std::env::temp_dir().join(format!("sker_preset_opt_{unique_id}"));
        fs::create_dir_all(&repo_root).unwrap();

        let catalog = EmbeddedPresetCatalog::new();
        let details = catalog.inspect("go").unwrap();
        assert_eq!(details.pack_id, "preset-go");
        assert_eq!(details.rules.len(), 3);
        assert!(details.rules.iter().all(|r| !r.fixtures.is_empty()));

        // Dry run should not create .sker/rules
        let only = vec!["go.no-http-default-get".to_string()];
        let dry = catalog
            .import_with_options("go", &repo_root, ConflictPolicy::Skip, Some(&only), true)
            .unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.imported_rule_ids, vec!["go.no-http-default-get"]);
        assert!(!repo_root.join(".sker/rules").exists());

        // Real import with --only should only write 1 rule
        let real = catalog
            .import_with_options("go", &repo_root, ConflictPolicy::Skip, Some(&only), false)
            .unwrap();
        assert!(!real.dry_run);
        assert_eq!(real.imported_rule_ids, vec!["go.no-http-default-get"]);
        assert!(
            repo_root
                .join(".sker/rules/go.no-http-default-get.yaml")
                .exists()
        );
        assert!(
            !repo_root
                .join(".sker/rules/go.no-exec-shell-c.yaml")
                .exists()
        );

        let _ = fs::remove_dir_all(&repo_root);
    }

    #[test]
    fn test_import_from_local_source() {
        let unique_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo_root = std::env::temp_dir().join(format!("sker_preset_from_{unique_id}"));
        fs::create_dir_all(&repo_root).unwrap();

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../");
        let only = vec!["py.no-eval".to_string()];
        let report = import_from_source(
            manifest_dir.to_str().unwrap(),
            "python",
            &repo_root,
            ConflictPolicy::Skip,
            Some(&only),
            false,
        )
        .unwrap();
        assert_eq!(report.imported_rule_ids, vec!["py.no-eval"]);
        assert!(repo_root.join(".sker/rules/py.no-eval.yaml").exists());

        let _ = fs::remove_dir_all(&repo_root);
    }
}
