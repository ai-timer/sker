use super::find_repo;
use anyhow::Result;
use sker_compiler::{EmbeddedPresetCatalog, import_from_source};
use sker_schema::{ConflictPolicy, PresetCatalog};
use std::path::Path;

fn normalize_pack(pack: &str) -> String {
    let normalized = pack.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "terraform" | "tf" | "preset-terraform" => "hcl".to_string(),
        other => other.to_string(),
    }
}

pub fn list() -> Result<()> {
    let presets = EmbeddedPresetCatalog::new().list();
    println!("{}", serde_json::to_string_pretty(&presets)?);
    Ok(())
}

pub fn show(pack: &str, rule_id: Option<&str>, yaml: bool, fixtures: bool) -> Result<()> {
    let pack = normalize_pack(pack);
    let details = EmbeddedPresetCatalog::new()
        .inspect(&pack)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let rules: Vec<_> = if let Some(target_id) = rule_id {
        let filtered: Vec<_> = details
            .rules
            .into_iter()
            .filter(|r| {
                r.rule.rule_id == target_id || r.rule.rule_id.replace('.', "-") == target_id
            })
            .collect();
        if filtered.is_empty() {
            anyhow::bail!("rule '{target_id}' not found in pack '{}'", details.pack_id);
        }
        filtered
    } else {
        details.rules
    };

    println!(
        "{} ({:?}, v{}, {} rules)",
        details.pack_id,
        details.language,
        details.version,
        rules.len()
    );
    println!("{}", details.description);
    println!();

    for entry in rules {
        println!(
            "[{:?}] {} ({})",
            entry.rule.severity, entry.rule.rule_id, entry.rule.title
        );
        println!("  Statement: {}", entry.rule.description);
        if let Some(ref rationale) = entry.rule.rationale {
            println!("  Rationale: {rationale}");
        }
        if !entry.rule.scope.include_paths.is_empty() {
            println!("  Scope:     {}", entry.rule.scope.include_paths.join(", "));
        }
        if let Some(ref alts) = entry.rule.compliant_alternatives
            && !alts.is_empty()
        {
            println!("  Alternatives:");
            for alt in alts {
                println!("    - {alt}");
            }
        }
        if yaml {
            println!("  --- YAML ---");
            for line in entry.raw_yaml.lines() {
                println!("  {line}");
            }
        }
        if fixtures && !entry.fixtures.is_empty() {
            println!("  --- Fixtures ---");
            for (path, content) in &entry.fixtures {
                println!("  # {path}");
                for line in content.lines() {
                    println!("  {line}");
                }
            }
        }
        println!();
    }

    Ok(())
}

pub fn import(
    repo: &Path,
    pack: &str,
    conflict: &str,
    only: Option<&[String]>,
    dry_run: bool,
    from: Option<&str>,
) -> Result<()> {
    let repo = find_repo(repo)?;
    let pack = normalize_pack(pack);
    let policy = match conflict {
        "skip" => ConflictPolicy::Skip,
        "rename" => ConflictPolicy::Rename,
        _ => unreachable!("clap validates --conflict"),
    };

    let report = if let Some(source) = from {
        import_from_source(source, &pack, &repo, policy, only, dry_run)
            .map_err(|error| anyhow::anyhow!("{error}"))?
    } else {
        EmbeddedPresetCatalog::new()
            .import_with_options(&pack, &repo, policy, only, dry_run)
            .map_err(|error| anyhow::anyhow!("{error}"))?
    };

    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_exposes_hcl_as_the_canonical_template() {
        let presets = EmbeddedPresetCatalog::new().list();
        assert!(presets.iter().any(|preset| preset.pack_id == "preset-hcl"));
        assert!(
            !presets
                .iter()
                .any(|preset| preset.pack_id == "preset-terraform")
        );
    }
}
