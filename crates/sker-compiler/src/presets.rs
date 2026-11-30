use sker_schema::{
    ConflictPolicy, ImportReport, Language, PresetCatalog, PresetError, PresetSummary, RuleEntry,
};
use std::{fs, path::Path};

use crate::fixtures::validate_fixtures;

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

const ALL_PACKS: &[EmbeddedPresetPack] = &[
    EmbeddedPresetPack {
        pack_id: "preset-sql",
        aliases: &["sql", "preset-sql"],
        language: Language::Sql,
        version: "0.2.0",
        description: "Standard SQL rules for injection prevention, drop table interception, and unbounded queries",
        rules: SQL_RULES,
        fixtures: SQL_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-dockerfile",
        aliases: &["dockerfile", "preset-dockerfile", "docker"],
        language: Language::Dockerfile,
        version: "0.2.0",
        description: "Standard Dockerfile security rules for non-root execution, immutable tags, and secret leaks",
        rules: DOCKERFILE_RULES,
        fixtures: DOCKERFILE_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-hcl",
        aliases: &["hcl", "preset-hcl", "terraform", "preset-terraform", "tf"],
        language: Language::Hcl,
        version: "0.2.0",
        description: "Standard Terraform/HCL rules for open security groups, plaintext credentials, and public S3 buckets",
        rules: HCL_RULES,
        fixtures: HCL_FIXTURES,
    },
    EmbeddedPresetPack {
        pack_id: "preset-java",
        aliases: &["java", "preset-java"],
        language: Language::Java,
        version: "0.2.0",
        description: "Standard Java rules for unsafe deserialization, weak MD5 hashing, and XML external entity injection",
        rules: JAVA_RULES,
        fixtures: JAVA_FIXTURES,
    },
];

/// Embedded catalog providing offline listing and regression-verified importing of preset packs.
#[derive(Debug, Default, Clone)]
pub struct EmbeddedPresetCatalog;

impl EmbeddedPresetCatalog {
    pub fn new() -> Self {
        Self
    }
}

impl PresetCatalog for EmbeddedPresetCatalog {
    fn list(&self) -> Vec<PresetSummary> {
        ALL_PACKS
            .iter()
            .map(|pack| {
                let entries = pack
                    .rules
                    .iter()
                    .filter_map(|r| {
                        let rule: Result<RuleEntry, _> = serde_yaml_ng::from_str(r.content);
                        match rule {
                            Ok(e) => Some(e.rule_id),
                            Err(err) => {
                                eprintln!(
                                    "Warning: failed to parse embedded preset rule {}: {err}",
                                    r.rel_path
                                );
                                None
                            }
                        }
                    })
                    .collect();

                PresetSummary {
                    pack_id: pack.pack_id.to_string(),
                    language: pack.language,
                    version: pack.version.to_string(),
                    rule_count: pack.rules.len(),
                    description: pack.description.to_string(),
                    entries,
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
        let norm = pack_id.trim().to_ascii_lowercase();
        let pack = ALL_PACKS
            .iter()
            .find(|p| p.aliases.iter().any(|a| a.eq_ignore_ascii_case(&norm)))
            .ok_or_else(|| PresetError::UnknownPack {
                pack_id: pack_id.to_string(),
            })?;

        // Parse all rules in the pack
        let mut parsed_rules = Vec::new();
        for r_file in pack.rules {
            let rule: RuleEntry =
                serde_yaml_ng::from_str(r_file.content).map_err(|e| PresetError::ImportIo {
                    detail: format!("failed to parse embedded rule {}: {e}", r_file.rel_path),
                })?;
            parsed_rules.push(rule);
        }

        // Before importing, every rule must pass fixture regression validation!
        validate_fixtures(&parsed_rules).map_err(|e| match e {
            sker_schema::CompileError::FixtureFailure { rule_id, .. } => {
                PresetError::FixtureRegression { rule_id }
            }
            other => PresetError::ImportIo {
                detail: other.to_string(),
            },
        })?;

        let rules_dir = repo_root.join(".sker/rules");
        fs::create_dir_all(&rules_dir).map_err(|e| PresetError::ImportIo {
            detail: format!("creating {}: {e}", rules_dir.display()),
        })?;

        // Write fixtures to repo_root
        for f_file in pack.fixtures {
            let dest = repo_root.join(f_file.rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| PresetError::ImportIo {
                    detail: format!("creating fixture dir {}: {e}", parent.display()),
                })?;
            }
            fs::write(&dest, f_file.content).map_err(|e| PresetError::ImportIo {
                detail: format!("writing fixture {}: {e}", dest.display()),
            })?;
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
                        let yaml_str =
                            serde_yaml_ng::to_string(&rule).map_err(|e| PresetError::ImportIo {
                                detail: format!("serializing renamed rule {new_id}: {e}"),
                            })?;
                        let new_target = rules_dir.join(format!("{new_id}.yaml"));
                        fs::write(&new_target, yaml_str).map_err(|e| PresetError::ImportIo {
                            detail: format!("writing {}: {e}", new_target.display()),
                        })?;
                        renamed.push((original_id, new_id));
                    }
                }
            } else {
                let yaml_str =
                    serde_yaml_ng::to_string(&rule).map_err(|e| PresetError::ImportIo {
                        detail: format!("serializing rule {}: {e}", rule.rule_id),
                    })?;
                fs::write(&target_path, yaml_str).map_err(|e| PresetError::ImportIo {
                    detail: format!("writing {}: {e}", target_path.display()),
                })?;
                imported.push(rule.rule_id);
            }
        }

        Ok(ImportReport {
            pack_id: pack.pack_id.to_string(),
            imported_rule_ids: imported,
            skipped_rule_ids: skipped,
            renamed_rule_ids: renamed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_catalog_list() {
        let catalog = EmbeddedPresetCatalog::new();
        let list = catalog.list();
        assert_eq!(list.len(), 4);
        let ids: Vec<_> = list.iter().map(|p| p.pack_id.as_str()).collect();
        assert!(ids.contains(&"preset-sql"));
        assert!(ids.contains(&"preset-dockerfile"));
        assert!(ids.contains(&"preset-hcl"));
        assert!(ids.contains(&"preset-java"));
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
}
