use sker_compiler::{EmbeddedPresetCatalog, validate_fixtures};
use sker_schema::{ConflictPolicy, PresetCatalog, RuleEntry};
use std::fs;

#[test]
fn test_all_preset_packs_pass_fixture_validation() {
    let catalog = EmbeddedPresetCatalog::new();
    let summaries = catalog.list();
    assert_eq!(summaries.len(), 7);

    let packs = [
        "go",
        "python",
        "typescript",
        "sql",
        "dockerfile",
        "hcl",
        "java",
    ];
    for pack_id in packs {
        let temp_dir = std::env::temp_dir().join(format!(
            "sker_validate_{}_{}",
            pack_id,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&temp_dir).unwrap();

        let report = catalog
            .import(pack_id, &temp_dir, ConflictPolicy::Skip)
            .unwrap_or_else(|e| panic!("failed to import {pack_id}: {e}"));
        assert_eq!(report.imported_rule_ids.len(), 3);
        assert_eq!(report.skipped_rule_ids.len(), 0);

        // Load all imported rule files and validate them again directly
        let rules_dir = temp_dir.join(".sker/rules");
        let mut rules = Vec::new();
        for entry in fs::read_dir(&rules_dir).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|ext| ext == "yaml" || ext == "yml")
            {
                let content = fs::read(&path).unwrap();
                let rule: RuleEntry = serde_yaml_ng::from_slice(&content).unwrap();
                rules.push(rule);
            }
        }
        assert_eq!(rules.len(), 3);
        validate_fixtures(&rules).unwrap();

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

#[test]
fn test_preset_terraform_alias_and_conflict_skip_rename() {
    let catalog = EmbeddedPresetCatalog::new();
    let unique_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("sker_alias_test_{unique_id}"));
    fs::create_dir_all(&temp_dir).unwrap();

    // 1. "terraform" alias maps to "preset-hcl"
    let report1 = catalog
        .import("terraform", &temp_dir, ConflictPolicy::Skip)
        .unwrap();
    assert_eq!(report1.pack_id, "preset-hcl");
    assert_eq!(report1.imported_rule_ids.len(), 3);

    // 2. Re-importing with Skip -> all 3 skipped
    let report2 = catalog
        .import("hcl", &temp_dir, ConflictPolicy::Skip)
        .unwrap();
    assert_eq!(report2.imported_rule_ids.len(), 0);
    assert_eq!(report2.skipped_rule_ids.len(), 3);

    // 3. Re-importing with Rename -> all 3 renamed with -imported suffix
    let report3 = catalog
        .import("preset-hcl", &temp_dir, ConflictPolicy::Rename)
        .unwrap();
    assert_eq!(report3.renamed_rule_ids.len(), 3);
    for (orig, renamed) in &report3.renamed_rule_ids {
        assert_eq!(renamed, &format!("{orig}-imported"));
        assert!(
            temp_dir
                .join(".sker/rules")
                .join(format!("{renamed}.yaml"))
                .exists()
        );
    }

    let _ = fs::remove_dir_all(&temp_dir);
}
