use super::{atomic_json, support};
use anyhow::{Context, Result, bail};
use sker_compiler::{HydrationContext, RemoteSyncer};
use sker_schema::Timestamp;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn run(
    repo: Option<&Path>,
    playbook: Option<&Path>,
    out: Option<&Path>,
    update_lock: bool,
    check: bool,
) -> Result<()> {
    if check {
        if playbook.is_some() || out.is_some() || update_lock {
            bail!(
                "--check is read-only and cannot be combined with --playbook, --out or --update-lock"
            );
        }
        return run_drift_check(repo);
    }
    match playbook {
        Some(playbook) => run_playbook(repo, playbook, out, update_lock),
        None => run_scope(repo, out, update_lock),
    }
}

/// Read-only CI gate: reports bundle staleness and projection drift without
/// writing anything. Exit code 0 is fresh, 1 is drift, 2 is an invalid workspace.
fn run_drift_check(repo: Option<&Path>) -> Result<()> {
    let scope = support::discover_scope(repo)?;
    support::check_min_version(&scope)?;
    let drift =
        sker_schema::AutoCompiler::check_projection_drift(&support::auto_compiler(), &scope)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    if drift.is_empty() {
        println!("sker compile --check: bundle and projections are up to date");
        return Ok(());
    }
    for path in &drift {
        eprintln!("sker compile --check: drift detected: {path}");
    }
    std::process::exit(1);
}

fn run_scope(repo: Option<&Path>, out: Option<&Path>, update_lock: bool) -> Result<()> {
    let scope = support::discover_scope(repo)?;
    support::check_min_version(&scope)?;
    let root = scope.active_root.clone();

    // `.sker.lock` is only (re)generated on request, or when it does not exist yet.
    if update_lock || !root.join(".sker.lock").exists() {
        sker_compiler::load_federated_sources(&root, update_lock)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    }

    let syncer = RemoteSyncer::new();
    let hydration = HydrationContext::new(&syncer, true);
    let collected = sker_compiler::collect_scope_sources(&scope, &hydration)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let sker_compiler::ScopeSources {
        mut sources,
        ancestor_source_ids,
        source_roots,
        ..
    } = collected;

    let mut detector_roots: Vec<PathBuf> = scope.source_roots.clone();
    detector_roots.extend(source_roots.values().cloned());
    for source in &mut sources {
        for rule in &mut source.rules {
            support::embed_detector(rule, None, &detector_roots)?;
        }
    }

    let request = sker_schema::CompileRequest {
        sources,
        compiler_version: support::CLI_VERSION.into(),
    };
    let bundle = sker_compiler::compile_with_layers(&request, &ancestor_source_ids, &source_roots)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let target_dir = match out {
        Some(out) => {
            fs::create_dir_all(out)?;
            out.to_path_buf()
        }
        None => {
            let directory = scope.bundle_dir();
            fs::create_dir_all(&directory)?;
            directory
        }
    };
    atomic_json(&target_dir.join("bundle.json"), &bundle)?;
    let fingerprint = sker_compiler::compute_source_fingerprint(&scope)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    sker_compiler::write_bundle_artifacts(&bundle, &target_dir, &fingerprint)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    let agents = super::agent::get_configured_agents(&root);
    sker_compiler::write_projections(&bundle, &root, &agents)?;

    warn_lifecycle(&bundle);

    println!(
        "compiled {} rules; bundle: {}; sha256: {}",
        bundle.rules.len(),
        target_dir.join("bundle.rkyv").display(),
        bundle.bundle_sha256
    );
    super::telemetry::report_event_async(&root, "compile", &bundle.bundle_sha256, 0, "pass");
    Ok(())
}

/// Legacy single-playbook compilation: the playbook directory is the only source.
fn run_playbook(
    repo: Option<&Path>,
    playbook: &Path,
    out: Option<&Path>,
    update_lock: bool,
) -> Result<()> {
    let root = super::find_repo(repo.unwrap_or(Path::new(".")))?;
    let src = super::find_repo(playbook)?;

    let (mut sources, _has_federated) = sker_compiler::load_federated_sources(&root, update_lock)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let mut source_roots = std::collections::BTreeMap::<String, PathBuf>::new();
    let lock_path = root.join(".sker.lock");
    if lock_path.exists() {
        let lock: sker_compiler::LockFile = serde_yaml_ng::from_slice(
            &fs::read(&lock_path).with_context(|| format!("reading {}", lock_path.display()))?,
        )
        .with_context(|| format!("parsing {}", lock_path.display()))?;
        for locked in lock.sources {
            if !sources
                .iter()
                .any(|source| source.lock.source_id == locked.source_id)
            {
                continue;
            }
            let source_root = if let Some(remote) = locked.remote {
                sker_compiler::default_cache_dir().join(remote.archive_sha256)
            } else {
                let path = root.join(locked.path);
                if path.is_file() {
                    path.parent().unwrap_or(&root).to_path_buf()
                } else {
                    path
                }
            };
            source_roots.insert(locked.source_id, source_root);
        }
    }

    let local_rules = support::load_rules(&src)?;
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
    source_roots.insert("repository".into(), src.clone());

    let req = sker_schema::CompileRequest {
        sources,
        compiler_version: support::CLI_VERSION.into(),
    };
    let bundle = sker_compiler::compile_with_source_roots(&req, &source_roots)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let target_dir = if let Some(o) = out {
        fs::create_dir_all(o)?;
        o.to_path_buf()
    } else {
        let d = src.join(".sker");
        fs::create_dir_all(&d)?;
        d
    };
    atomic_json(&target_dir.join("bundle.json"), &bundle)?;
    let rkyv_path = target_dir.join("bundle.rkyv");
    sker_compiler::publish_bundle(&bundle, &rkyv_path)?;
    fs::write(
        target_dir.join("bundle.sha256"),
        format!("{}\n", bundle.bundle_sha256),
    )?;
    let agents = super::agent::get_configured_agents(&src);
    sker_compiler::write_projections(&bundle, &src, &agents)?;

    warn_lifecycle(&bundle);

    println!(
        "compiled {} rules; bundle: {}; sha256: {}",
        bundle.rules.len(),
        rkyv_path.display(),
        bundle.bundle_sha256
    );
    super::telemetry::report_event_async(&src, "compile", &bundle.bundle_sha256, 0, "pass");
    Ok(())
}

fn warn_lifecycle(bundle: &sker_schema::RuleBundle) {
    let now = Timestamp::now();
    for rule in &bundle.rules {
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
}
