use super::{atomic_json, find_repo, load_baseline, support};
use crate::BaselineCommand;
use anyhow::{Context, Result};
use sker_schema::{AnalysisRequest, DiffEntry, DiffStatus, Timestamp};
use std::{fs, path::Path};

pub fn run(path: &Path, op: BaselineCommand) -> Result<()> {
    if matches!(op, BaselineCommand::List) {
        // Listing the frozen snapshot needs neither a workspace nor a bundle.
        let repo = find_repo(path)?;
        let items = load_baseline(&repo)?;
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    let scope = support::discover_scope(Some(path))?;
    support::check_min_version(&scope)?;
    support::freshness_guard(&scope, false)
        .ensure_fresh()
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let active_root = scope.active_root.clone();
    let git_root = support::repository_root(&scope);
    let file = active_root.join(".sker/baseline.json");
    let mut items = load_baseline(&active_root)?;
    let b = support::bundle_in_scope(&scope, None)?;

    let tracked =
        sker_analyzer::get_tracked_files(git_root.to_str().context("non-UTF8 repository path")?)?;
    let mut diff = Vec::new();
    for path in tracked {
        let content = fs::read(git_root.join(&path))
            .with_context(|| format!("reading tracked file {path}"))?;
        let lines = content.split(|b| *b == b'\n').count() as u32;
        diff.push(DiffEntry {
            path,
            status: DiffStatus::Added,
            old_mode: None,
            new_mode: Some(0o100644),
            old_blob: vec![],
            new_blob: content,
            added_lines: (1..=lines).collect(),
            modified_lines: vec![],
        });
    }
    let req = AnalysisRequest {
        repository_root: git_root.to_string_lossy().into_owned(),
        base_revision: "<empty-tree>".into(),
        head_revision: "WORKTREE".into(),
        diff,
        baseline: items.clone(),
        now: Timestamp::now(),
    };
    let new_items = sker_analyzer::generate_baseline_with_scope(&b, &req, &scope)?;
    match op {
        BaselineCommand::Freeze | BaselineCommand::Update => {
            items = new_items;
        }
        BaselineCommand::Prune => {
            let prior_count = items.len();
            items.retain(|item| {
                new_items.iter().any(|curr| {
                    curr.repository_path == item.repository_path
                        && curr.rule_id == item.rule_id
                        && curr.normalized_fragment == item.normalized_fragment
                })
            });
            println!(
                "pruned {} resolved baseline item(s)",
                prior_count.saturating_sub(items.len())
            );
        }
        BaselineCommand::List => {}
    }
    items.sort_by(|a, b| a.identity().cmp(&b.identity()));
    items.dedup_by(|a, b| a.identity() == b.identity());
    fs::create_dir_all(active_root.join(".sker"))?;
    atomic_json(&file, &items)?;
    println!(
        "wrote {} stable baseline anchors to {}",
        items.len(),
        file.display()
    );
    Ok(())
}
