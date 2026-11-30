use super::{atomic_json, find_repo};
use anyhow::Result;
use sker_schema::Timestamp;
use std::path::Path;

pub fn run(
    repo: &Path,
    playbook: Option<&Path>,
    out: Option<&Path>,
    update_lock: bool,
) -> Result<()> {
    let root = find_repo(repo)?;
    let src = if let Some(pb) = playbook {
        find_repo(pb)?
    } else {
        root.clone()
    };

    let (mut sources, _has_federated) = sker_compiler::load_federated_sources(&root, update_lock)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let local_rules = super::support::load_rules(&src)?;
    let local_hash = sker_schema::compute_bundle_sha256(&[], &local_rules)?;
    let local_lock = sker_schema::SourceLock {
        kind: sker_schema::RuleSourceKind::RepositoryLocal,
        source_id: "repository".into(),
        version: "working-tree".into(),
        content_hash: local_hash,
    };
    sources.push(sker_schema::RuleSource {
        lock: local_lock,
        rules: local_rules,
    });

    let req = sker_schema::CompileRequest {
        sources,
        compiler_version: env!("CARGO_PKG_VERSION").into(),
    };
    let b = sker_compiler::compile(&req).map_err(|e| anyhow::anyhow!("{e}"))?;

    let target_dir = if let Some(o) = out {
        std::fs::create_dir_all(o)?;
        o.to_path_buf()
    } else {
        let d = src.join(".sker");
        std::fs::create_dir_all(&d)?;
        d
    };
    atomic_json(&target_dir.join("bundle.json"), &b)?;
    let rkyv_path = target_dir.join("bundle.rkyv");
    sker_compiler::publish_bundle(&b, &rkyv_path)?;
    std::fs::write(
        target_dir.join("bundle.sha256"),
        format!("{}\n", b.bundle_sha256),
    )?;
    let agents = super::agent::get_configured_agents(&src);
    sker_compiler::write_projections(&b, &src, &agents)?;

    // Lifecycle warnings for rules
    let now = Timestamp::now();
    for rule in &b.rules {
        if let Some(review_by) = rule.lifecycle.review_by
            && review_by.is_overdue_at(now)
        {
            eprintln!(
                "warning: rule '{}' review date {} has passed",
                rule.rule_id, review_by
            );
        }
        if rule.lifecycle.kind == sker_schema::LifecycleKind::IncidentHotfix
            && rule
                .lifecycle
                .hotfix_expires_at
                .is_some_and(|expires_at| expires_at < now)
        {
            eprintln!(
                "warning: rule '{}' incident hotfix expired at {}",
                rule.rule_id,
                rule.lifecycle
                    .hotfix_expires_at
                    .map(|value| value.to_string())
                    .unwrap_or_default()
            );
        }
    }

    println!(
        "compiled {} rules; bundle: {}; sha256: {}",
        b.rules.len(),
        rkyv_path.display(),
        b.bundle_sha256
    );
    super::telemetry::report_event_async(&src, "compile", &b.bundle_sha256, 0, "pass");
    Ok(())
}
