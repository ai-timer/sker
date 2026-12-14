use super::support;
use anyhow::{Context, Result, bail};
use sker_retriever::IntentRetriever;
use sker_schema::*;
use std::{fs, path::Path};

/// Resolves the workspace and returns a bundle that is guaranteed to be current,
/// unless the caller pinned an explicit archive with `--bundle`.
fn fresh_bundle(
    path: Option<&Path>,
    bundle_override: Option<&Path>,
    no_auto_compile: bool,
) -> Result<(sker_schema::MonorepoScope, RuleBundle)> {
    let scope = support::discover_scope(path)?;
    support::check_min_version(&scope)?;
    if bundle_override.is_none() {
        support::freshness_guard(&scope, no_auto_compile)
            .ensure_fresh()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    }
    let bundle = support::bundle_in_scope(&scope, bundle_override)?;
    Ok((scope, bundle))
}

pub fn consult(
    path: Option<&Path>,
    bundle_override: Option<&Path>,
    intent: &str,
    paths: &[String],
    no_auto_compile: bool,
) -> Result<()> {
    let (scope, b) = fresh_bundle(path, bundle_override, no_auto_compile)?;
    validate_query_paths(paths)?;
    let retriever = sker_retriever::TantivyRetriever::default();
    let query = ConsultQuery {
        intent: intent.to_string(),
        paths: paths
            .iter()
            .map(RepoPath::new)
            .collect::<std::result::Result<_, _>>()?,
        limit: Some(10),
        minimum_score: None,
    };
    let res = retriever.consult(&b, &query)?;
    super::telemetry::report_event_with_counters_async(
        &scope.active_root,
        "consult",
        &b.bundle_sha256,
        0,
        Some(res.matches.len() as u64),
        Some(1),
        if res.matches.is_empty() {
            "no_data"
        } else {
            "pass"
        },
    );
    println!("{}", serde_json::to_string(&res)?);
    Ok(())
}

pub fn search(
    path: Option<&Path>,
    bundle_override: Option<&Path>,
    query: &str,
    no_auto_compile: bool,
) -> Result<()> {
    let (scope, b) = fresh_bundle(path, bundle_override, no_auto_compile)?;
    let retriever = sker_retriever::TantivyRetriever::default();
    let q = SearchQuery {
        query: query.to_string(),
        paths: vec![],
        domains: vec![],
        limit: Some(20),
    };
    let res = retriever.search(&b, &q)?;
    super::telemetry::report_event_async(
        &scope.active_root,
        "search",
        &b.bundle_sha256,
        0,
        if res.rules.is_empty() {
            "no_data"
        } else {
            "pass"
        },
    );
    println!("{}", serde_json::to_string(&res)?);
    Ok(())
}

pub fn attest(path: Option<&Path>, semantic: &str, output: Option<&Path>) -> Result<()> {
    let (scope, b) = fresh_bundle(path, None, false)?;
    let repo = support::repository_root(&scope);
    let explicit_base = std::env::var("GITHUB_BASE_SHA").ok();
    let diff_result = sker_analyzer::compute_diff(
        repo.to_str().context("non-UTF8 repository path")?,
        explicit_base.as_deref(),
        false,
    )?;
    let diff = diff_result.entries;
    let hash = compute_diff_tree_hash(&diff);
    let semantic_verdicts: Vec<SemanticVerdict> = serde_json::from_str(semantic)
        .context("--semantic must be a JSON array of SemanticVerdict")?;
    let relevant: Vec<_> = b
        .rules
        .iter()
        .filter(|r| r.track == RuleTrack::Semantic)
        .map(|r| r.rule_id.as_str())
        .collect();
    for id in relevant {
        if !semantic_verdicts.iter().any(|v| v.rule_id.as_str() == id) {
            bail!("missing semantic declaration for {id}")
        }
    }
    let has_escalate = semantic_verdicts
        .iter()
        .any(|v| v.state == SemanticVerdictState::Escalate);
    let credential = sker_mcp::attest::issue(
        HashDigest::new(b.bundle_sha256.clone())?,
        HashDigest::new(hash)?,
        vec![],
        semantic_verdicts,
        CredentialIssuer::LocalCli,
        Timestamp::now(),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let outcome = if has_escalate { "escalate" } else { "pass" };
    super::telemetry::report_event_with_counters_async(
        &scope.active_root,
        "attest",
        &b.bundle_sha256,
        0,
        None,
        Some(credential.consult_trace.len() as u64),
        outcome,
    );
    if let Some(out) = output {
        super::atomic_json(out, &credential)?;
    } else {
        println!("{}", serde_json::to_string_pretty(&credential)?);
    }
    Ok(())
}

pub fn propose(path: Option<&Path>, entry: &Path, rationale: &str) -> Result<()> {
    let (scope, b) = fresh_bundle(path, None, false)?;
    let raw = fs::read(entry)?;
    let rule: RuleEntry = serde_yaml_ng::from_slice(&raw)?;
    rule.validate()?;
    let id = blake3::hash(&raw).to_hex()[..12].to_string();
    let proposal = Proposal {
        proposal_id: format!("prop-{}", id),
        state: ProposalState::Pending,
        entry: rule,
        rationale: rationale.to_string(),
        based_on_bundle_sha256: Some(HashDigest::new(b.bundle_sha256.clone())?),
        created_at: Timestamp::now(),
    };
    let pdir = scope.active_root.join(".sker/proposals");
    fs::create_dir_all(&pdir)?;
    super::atomic_json(
        &pdir.join(format!("{}.json", proposal.proposal_id)),
        &proposal,
    )?;
    super::telemetry::report_event_async(
        &scope.active_root,
        "proposal",
        &b.bundle_sha256,
        0,
        "pass",
    );
    println!("saved proposal {}", proposal.proposal_id);
    Ok(())
}

pub fn replay(path: Option<&Path>, from: &str, to: &str) -> Result<()> {
    let (scope, b) = fresh_bundle(path, None, false)?;
    let repo = support::repository_root(&scope);
    let revisions = sker_analyzer::list_commits_in_range(
        repo.to_str().context("non-UTF8 repository path")?,
        from,
        to,
    )?;
    let mut commits = Vec::new();
    for rev in revisions {
        let diff_res = sker_analyzer::extract_diff(
            repo.to_str().context("non-UTF8 repository path")?,
            &format!("{rev}^"),
            &rev,
        );
        let mut triggered = Vec::new();
        let mut complete = true;
        if let Ok(diff) = diff_res {
            let req = AnalysisRequest {
                repository_root: repo.to_string_lossy().into_owned(),
                base_revision: format!("{rev}^"),
                head_revision: rev.to_string(),
                diff,
                baseline: vec![],
                now: Timestamp::now(),
            };
            if let Ok(report) = sker_analyzer::Analyzer.analyze_with_scope(&b, &req, &scope) {
                triggered = report.findings.into_iter().map(|f| f.rule_id).collect();
                complete = report.analysis.complete;
            }
        } else {
            triggered = b.rules.iter().map(|r| r.rule_id.clone()).collect();
        }
        commits.push(sker_analyzer::ReplayCommit {
            revision: rev.to_string(),
            bundle_sha256: b.bundle_sha256.clone(),
            rule_ids: triggered,
            complete,
        });
    }
    let report = sker_analyzer::replay(&commits, from, to, &b.bundle_sha256);
    super::telemetry::report_event_async(&scope.active_root, "replay", &b.bundle_sha256, 0, "pass");
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
