use super::find_repo;
use anyhow::Result;
use sker_compiler::EmbeddedPresetCatalog;
use sker_schema::{ConflictPolicy, PresetCatalog};
use std::path::Path;

pub fn list() -> Result<()> {
    let presets = EmbeddedPresetCatalog::new().list();
    println!("{}", serde_json::to_string_pretty(&presets)?);
    Ok(())
}

pub fn import(repo: &Path, pack: &str, conflict: &str) -> Result<()> {
    let repo = find_repo(repo)?;
    let normalized = pack.trim().to_ascii_lowercase();
    let pack = match normalized.as_str() {
        "terraform" | "tf" | "preset-terraform" => "hcl",
        other => other,
    };
    let policy = match conflict {
        "skip" => ConflictPolicy::Skip,
        "rename" => ConflictPolicy::Rename,
        _ => unreachable!("clap validates --conflict"),
    };
    let report = EmbeddedPresetCatalog::new()
        .import(pack, &repo, policy)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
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
