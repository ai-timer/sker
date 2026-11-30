use super::{atomic_json, bundle, find_repo, load_baseline};
use crate::BaselineCommand;
use anyhow::{Context, Result};
use sker_schema::{AnalysisRequest, DiffEntry, DiffStatus, Timestamp};
use std::{fs, path::Path};

pub fn run(path: &Path, op: BaselineCommand) -> Result<()> {
    let repo = find_repo(path)?;
    let file = repo.join(".sker/baseline.json");
    let mut items = load_baseline(&repo)?;
    match op {
        BaselineCommand::List => println!("{}", serde_json::to_string_pretty(&items)?),
        BaselineCommand::Freeze | BaselineCommand::Update | BaselineCommand::Prune => {
            let b = bundle(&repo)?;
            let tracked = sker_analyzer::get_tracked_files(
                repo.to_str().context("non-UTF8 repository path")?,
            )?;
            let mut diff = Vec::new();
            for path in tracked {
                let content = fs::read(repo.join(&path))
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
                repository_root: repo.to_string_lossy().into_owned(),
                base_revision: "<empty-tree>".into(),
                head_revision: "WORKTREE".into(),
                diff,
                baseline: items.clone(),
                now: Timestamp::now(),
            };
            let new_items = sker_analyzer::generate_baseline(&b, &req)?;
            match op {
                BaselineCommand::Freeze => {
                    items = new_items;
                }
                BaselineCommand::Update => {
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
                _ => {}
            }
            items.sort_by(|a, b| a.identity().cmp(&b.identity()));
            items.dedup_by(|a, b| a.identity() == b.identity());
            fs::create_dir_all(repo.join(".sker"))?;
            atomic_json(&file, &items)?;
            println!(
                "wrote {} stable baseline anchors to {}",
                items.len(),
                file.display()
            );
        }
    }
    Ok(())
}
