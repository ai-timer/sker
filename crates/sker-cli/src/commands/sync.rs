use super::find_repo;
use anyhow::Result;
use std::path::Path;

pub fn sync(repo: &Path) -> Result<()> {
    let repo = find_repo(repo)?;
    let (sources, has_federated) = sker_compiler::load_federated_sources(&repo, true)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    if !has_federated {
        anyhow::bail!("no federated rule sources configured in .sker.yaml");
    }
    let lock = repo.join(".sker.lock");
    println!(
        "synchronized {} source(s); lock: {}",
        sources.len(),
        lock.display()
    );
    Ok(())
}

pub fn prune_cache(repo: &Path) -> Result<()> {
    let repo = find_repo(repo)?;
    let removed = sker_compiler::RemoteSyncer::new()
        .prune_cache_for(&repo)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    println!("pruned {} cached archive(s)", removed.len());
    Ok(())
}
