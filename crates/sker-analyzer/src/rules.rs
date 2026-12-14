use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::{Go, Python, Rust, SupportLang, Tsx, Yaml};
use globset::Glob;
use sker_schema::{
    AnalysisError, AnalysisRequest, AnalysisSummary, BaselineItem, CheckFinding, CheckReport,
    CheckStatus, FindingDisposition, MonorepoScope, RuleBundle, RuleEntry, RuleSeverity, RuleTrack,
    Timestamp, compute_diff_tree_hash,
};

use crate::baseline::MatchAnchor;
use crate::scope::{ResolvedPath, ScopeBasis};

pub(crate) const DEADLINE_EXCEEDED_DETAIL: &str = "analysis deadline exceeded";

pub(crate) fn check_deadline(
    deadline: Option<std::time::Instant>,
    rule_id: impl Into<String>,
) -> Result<(), AnalysisError> {
    if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
        return Err(AnalysisError::RuleEvaluation {
            rule_id: rule_id.into(),
            detail: DEADLINE_EXCEEDED_DETAIL.into(),
        });
    }
    Ok(())
}

pub(crate) fn is_deadline_exceeded(error: &AnalysisError) -> bool {
    matches!(
        error,
        AnalysisError::RuleEvaluation { detail, .. }
            if detail == DEADLINE_EXCEEDED_DETAIL
    )
}

/// Analyze without a time budget, preserving the existing production entry point.
pub(crate) fn analyze(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
) -> Result<CheckReport, AnalysisError> {
    analyze_with_deadline(bundle, request, None)
}

/// Analyze with a cooperative deadline checked between units of rule work.
pub(crate) fn analyze_with_deadline(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    deadline: Option<std::time::Instant>,
) -> Result<CheckReport, AnalysisError> {
    analyze_with_basis(
        bundle,
        request,
        &ScopeBasis::from_repository_root(&request.repository_root),
        deadline,
    )
}

pub(crate) fn analyze_with_basis(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    basis: &ScopeBasis,
    deadline: Option<std::time::Instant>,
) -> Result<CheckReport, AnalysisError> {
    check_deadline(deadline, "<analysis>")?;

    let mut findings_with_anchor = Vec::new();
    let mut unsupported = Vec::new();
    let mut changed = 0;
    let mut warnings = Vec::new();

    // Check review_by for all rules in bundle
    for rule in &bundle.rules {
        check_deadline(deadline, &rule.rule_id)?;
        if let Some(ref rev) = rule.lifecycle.review_by {
            let is_past = rev.is_overdue_at(request.now);
            if is_past {
                warnings.push(format!(
                    "Rule '{}' review date {} has passed",
                    rule.rule_id, rev
                ));
            }
        }
    }

    for file in &request.diff {
        check_deadline(deadline, &file.path)?;
        let lines: Vec<_> = file
            .added_lines
            .iter()
            .chain(&file.modified_lines)
            .copied()
            .collect();
        changed += lines.len() as u64;
        if lines.is_empty() {
            continue;
        }
        let src = String::from_utf8_lossy(&file.new_blob);
        let path = basis.resolve(&file.path);
        let ctx = CheckFileContext {
            file,
            lines: &lines,
            bundle,
            basis,
            path,
            now: request.now,
            deadline,
        };
        let ext = file.path.rsplit('.').next().unwrap_or("");
        let found = if is_dockerfile(&file.path) {
            check_dockerfile_file(&src, &ctx, &mut findings_with_anchor, &mut warnings)?
        } else {
            match ext {
                "go" => check_lang(Go, &src, &ctx, &mut findings_with_anchor, &mut warnings)?,
                "py" => check_lang(Python, &src, &ctx, &mut findings_with_anchor, &mut warnings)?,
                "ts" | "tsx" | "js" | "jsx" => {
                    check_lang(Tsx, &src, &ctx, &mut findings_with_anchor, &mut warnings)?
                }
                "yaml" | "yml" => {
                    check_lang(Yaml, &src, &ctx, &mut findings_with_anchor, &mut warnings)?
                }
                "rs" => check_lang(Rust, &src, &ctx, &mut findings_with_anchor, &mut warnings)?,
                "tf" | "hcl" => check_lang(
                    ast_grep_language::Hcl,
                    &src,
                    &ctx,
                    &mut findings_with_anchor,
                    &mut warnings,
                )?,
                "java" => check_lang(
                    ast_grep_language::Java,
                    &src,
                    &ctx,
                    &mut findings_with_anchor,
                    &mut warnings,
                )?,
                "sql" => check_sql_file(&src, &ctx, &mut findings_with_anchor, &mut warnings)?,
                // No AST parser for this extension: only report unsupported when an
                // active deterministic rule actually scopes the file (and no
                // exemption covers it). Unscoped files (LICENSE, ...)
                // must never make the analysis incomplete.
                _ => {
                    let mut scoped = false;
                    for rule in &bundle.rules {
                        check_deadline(deadline, &rule.rule_id)?;
                        if rule.track == RuleTrack::Deterministic
                            && ctx.path.scope_matches(&rule.scope)
                            && !ctx.path.is_exempt(&rule.exemptions)
                        {
                            scoped = true;
                            break;
                        }
                    }
                    !scoped
                }
            }
        };
        check_deadline(deadline, &file.path)?;
        if !found {
            unsupported.push(file.path.clone());
        }
    }

    check_deadline(deadline, "<signals>")?;
    for sig_finding in crate::signals::extract(bundle, request, basis, deadline)? {
        check_deadline(deadline, &sig_finding.rule_id)?;
        let msg = sig_finding.message.clone();
        findings_with_anchor.push((
            sig_finding,
            MatchAnchor {
                syntax_anchor: None,
                symbol: None,
                norm: crate::baseline::normalize(&msg),
                hash: blake3::hash(msg.as_bytes()).to_hex().to_string(),
            },
        ));
    }
    check_deadline(deadline, "<signals>")?;

    check_deadline(deadline, "<baseline>")?;
    crate::baseline::apply(&mut findings_with_anchor, &request.baseline, basis);
    check_deadline(deadline, "<baseline>")?;

    let mut findings: Vec<CheckFinding> =
        findings_with_anchor.into_iter().map(|(f, _)| f).collect();

    findings.sort_by(|a, b| {
        (&a.path, a.start_line, &a.rule_id).cmp(&(&b.path, b.start_line, &b.rule_id))
    });
    check_deadline(deadline, "<analysis>")?;

    let complete = unsupported.is_empty();
    let has_deterministic_block = findings.iter().any(|f| {
        f.track == RuleTrack::Deterministic
            && f.severity == RuleSeverity::Block
            && f.disposition == FindingDisposition::Blocked
    });
    check_deadline(deadline, "<analysis>")?;

    let status = if has_deterministic_block {
        CheckStatus::Blocked
    } else if complete {
        CheckStatus::Passed
    } else {
        CheckStatus::Incomplete
    };

    let diff_tree_hash = compute_diff_tree_hash(&request.diff);
    check_deadline(deadline, "<analysis>")?;

    Ok(CheckReport {
        schema_version: "sker.check-report/v1".into(),
        status,
        bundle_sha256: if bundle.bundle_sha256.is_empty() {
            String::new()
        } else {
            bundle.bundle_sha256.clone()
        },
        diff_tree_hash,
        changed_line_count: changed,
        findings,
        analysis: AnalysisSummary {
            complete,
            unsupported_paths: unsupported,
            warnings,
        },
    })
}

pub fn generate_baseline(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
) -> Result<Vec<BaselineItem>, AnalysisError> {
    generate_baseline_with_basis(
        bundle,
        request,
        &ScopeBasis::from_repository_root(&request.repository_root),
    )
}

pub fn generate_baseline_with_scope(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    scope: &MonorepoScope,
) -> Result<Vec<BaselineItem>, AnalysisError> {
    generate_baseline_with_basis(
        bundle,
        request,
        &ScopeBasis::from_scope(scope, &request.repository_root),
    )
}

fn generate_baseline_with_basis(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    basis: &ScopeBasis,
) -> Result<Vec<BaselineItem>, AnalysisError> {
    let mut items = Vec::new();
    for file in &request.diff {
        let ext = file.path.rsplit('.').next().unwrap_or("");
        let path = basis.resolve(&file.path);
        if is_dockerfile(&file.path) {
            collect_baseline_dockerfile(file, bundle, basis, &path, request.now, &mut items)?;
        } else {
            match ext {
                "go" => {
                    collect_baseline_lang(Go, file, bundle, basis, &path, request.now, &mut items)?
                }
                "py" => collect_baseline_lang(
                    Python,
                    file,
                    bundle,
                    basis,
                    &path,
                    request.now,
                    &mut items,
                )?,
                "ts" | "tsx" | "js" | "jsx" => {
                    collect_baseline_lang(Tsx, file, bundle, basis, &path, request.now, &mut items)?
                }
                "yaml" | "yml" => collect_baseline_lang(
                    Yaml,
                    file,
                    bundle,
                    basis,
                    &path,
                    request.now,
                    &mut items,
                )?,
                "rs" => collect_baseline_lang(
                    Rust,
                    file,
                    bundle,
                    basis,
                    &path,
                    request.now,
                    &mut items,
                )?,
                "tf" | "hcl" => collect_baseline_lang(
                    ast_grep_language::Hcl,
                    file,
                    bundle,
                    basis,
                    &path,
                    request.now,
                    &mut items,
                )?,
                "java" => collect_baseline_lang(
                    ast_grep_language::Java,
                    file,
                    bundle,
                    basis,
                    &path,
                    request.now,
                    &mut items,
                )?,
                "sql" => collect_baseline_sql(file, bundle, basis, &path, request.now, &mut items)?,
                _ => {}
            }
        }
    }
    items.sort_by(|a, b| a.identity().cmp(&b.identity()));
    items.dedup_by(|a, b| a.identity() == b.identity());
    Ok(items)
}

struct CheckFileContext<'a> {
    file: &'a sker_schema::DiffEntry,
    lines: &'a [u32],
    bundle: &'a RuleBundle,
    basis: &'a ScopeBasis,
    path: ResolvedPath,
    now: Timestamp,
    deadline: Option<std::time::Instant>,
}

fn check_lang<L>(
    lang: L,
    src: &str,
    ctx: &CheckFileContext<'_>,
    out: &mut Vec<(CheckFinding, MatchAnchor)>,
    warnings: &mut Vec<String>,
) -> Result<bool, AnalysisError>
where
    L: ast_grep_core::Language + LanguageExt + Clone,
{
    let file = ctx.file;
    let lines = ctx.lines;
    let bundle = ctx.bundle;
    let now = ctx.now;
    let deadline = ctx.deadline;
    check_deadline(deadline, &file.path)?;
    let root = lang.ast_grep(src);
    check_deadline(deadline, &file.path)?;
    for rule in &bundle.rules {
        check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Deterministic
            || !ctx.path.scope_matches(&rule.scope)
            || ctx.path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        let is_expired_hotfix = rule.lifecycle.kind == sker_schema::LifecycleKind::IncidentHotfix
            && rule
                .lifecycle
                .hotfix_expires_at
                .is_some_and(|exp| exp < now);
        if is_expired_hotfix && let Some(exp) = rule.lifecycle.hotfix_expires_at {
            let msg = format!(
                "Rule '{}' incident hotfix expired at {}; BLOCK disposition suppressed",
                rule.rule_id, exp
            );
            if !warnings.contains(&msg) {
                warnings.push(msg);
            }
        }

        let mut matched_spans = std::collections::HashSet::new();

        // 1. Try detector YAML via ast-grep-config
        check_deadline(deadline, &rule.rule_id)?;
        let det_yaml = detector_yaml(rule, ctx.basis)?;
        check_deadline(deadline, &rule.rule_id)?;
        if let Some(yaml) = det_yaml
            && let Ok(configs) =
                ast_grep_config::from_yaml_string::<SupportLang>(&yaml, &Default::default())
        {
            check_deadline(deadline, &rule.rule_id)?;
            for config in configs {
                check_deadline(deadline, &rule.rule_id)?;
                let clang = config.language;
                let cgrep = clang.ast_grep(src);
                check_deadline(deadline, &rule.rule_id)?;
                if let Ok(matcher) = config.get_matcher(&Default::default()) {
                    check_deadline(deadline, &rule.rule_id)?;
                    for n in cgrep.root().find_all(matcher) {
                        check_deadline(deadline, &rule.rule_id)?;
                        let start = n.start_pos().line() as u32 + 1;
                        let end = n.end_pos().line() as u32 + 1;
                        if !lines.iter().any(|l| *l >= start && *l <= end) {
                            continue;
                        }
                        matched_spans.insert((start, end));
                        let syntax_anchor = Some(n.kind().to_string());
                        let symbol = enclosing_symbol(&n);
                        let (norm, hash) = normalized_fragment(&n);

                        let disposition =
                            if rule.severity == RuleSeverity::Block && !is_expired_hotfix {
                                FindingDisposition::Blocked
                            } else {
                                FindingDisposition::Warning
                            };

                        out.push((
                            CheckFinding {
                                rule_id: rule.rule_id.clone(),
                                path: file.path.clone(),
                                start_line: start,
                                end_line: end,
                                track: rule.track,
                                severity: rule.severity,
                                disposition,
                                message: rule.title.clone(),
                                alternatives: rule
                                    .compliant_alternatives
                                    .clone()
                                    .unwrap_or_default(),
                                baseline_anchor: None,
                            },
                            MatchAnchor {
                                syntax_anchor,
                                symbol,
                                norm,
                                hash,
                            },
                        ));
                    }
                }
            }
        }

        check_deadline(deadline, &rule.rule_id)?;

        // 2. Fallback / supplementary signals[].pattern
        for sig in &rule.signals {
            check_deadline(deadline, &rule.rule_id)?;
            if sig.pattern.is_empty() {
                continue;
            }
            if !sig.languages.iter().any(|l| {
                matches!(l, sker_schema::Language::Any)
                    || matches!(
                        (l, file.path.rsplit('.').next().unwrap_or("")),
                        (sker_schema::Language::Go, "go")
                            | (sker_schema::Language::Python, "py")
                            | (
                                sker_schema::Language::Typescript,
                                "ts" | "tsx" | "js" | "jsx"
                            )
                            | (
                                sker_schema::Language::Yaml | sker_schema::Language::Infra,
                                "yaml" | "yml"
                            )
                            | (sker_schema::Language::Rust, "rs")
                            | (sker_schema::Language::Hcl, "tf" | "hcl")
                            | (sker_schema::Language::Java, "java")
                    )
            }) {
                continue;
            }
            check_deadline(deadline, &rule.rule_id)?;
            let pattern = ast_grep_core::Pattern::new(&sig.pattern, lang.clone());
            check_deadline(deadline, &rule.rule_id)?;
            for n in root.root().find_all(pattern) {
                check_deadline(deadline, &rule.rule_id)?;
                let start = n.start_pos().line() as u32 + 1;
                let end = n.end_pos().line() as u32 + 1;
                if matched_spans.contains(&(start, end)) {
                    continue;
                }
                if !lines.iter().any(|l| *l >= start && *l <= end) {
                    continue;
                }
                matched_spans.insert((start, end));
                let syntax_anchor = Some(n.kind().to_string());
                let symbol = enclosing_symbol(&n);
                let (norm, hash) = normalized_fragment(&n);

                let disposition = if rule.severity == RuleSeverity::Block && !is_expired_hotfix {
                    FindingDisposition::Blocked
                } else {
                    FindingDisposition::Warning
                };

                out.push((
                    CheckFinding {
                        rule_id: rule.rule_id.clone(),
                        path: file.path.clone(),
                        start_line: start,
                        end_line: end,
                        track: rule.track,
                        severity: rule.severity,
                        disposition,
                        message: rule.title.clone(),
                        alternatives: rule.compliant_alternatives.clone().unwrap_or_default(),
                        baseline_anchor: None,
                    },
                    MatchAnchor {
                        syntax_anchor,
                        symbol,
                        norm,
                        hash,
                    },
                ));
            }
        }
    }
    check_deadline(deadline, &file.path)?;
    Ok(true)
}

fn collect_baseline_lang<L>(
    lang: L,
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    now: Timestamp,
    out: &mut Vec<BaselineItem>,
) -> Result<(), AnalysisError>
where
    L: ast_grep_core::Language + LanguageExt + Clone,
{
    let src = String::from_utf8_lossy(&file.new_blob);
    let root = lang.ast_grep(&src);
    for rule in bundle.rules.iter().filter(|r| {
        r.track == RuleTrack::Deterministic
            && path.scope_matches(&r.scope)
            && !path.is_exempt(&r.exemptions)
    }) {
        let mut matched_spans = std::collections::HashSet::new();

        // 1. Try detector_content
        let det_yaml = detector_yaml(rule, basis)?;
        if let Some(yaml) = det_yaml
            && let Ok(configs) =
                ast_grep_config::from_yaml_string::<SupportLang>(&yaml, &Default::default())
        {
            for config in configs {
                let clang = config.language;
                let cgrep = clang.ast_grep(&src);
                if let Ok(matcher) = config.get_matcher(&Default::default()) {
                    for n in cgrep.root().find_all(matcher) {
                        let start = n.start_pos().line() as u32 + 1;
                        let end = n.end_pos().line() as u32 + 1;
                        matched_spans.insert((start, end));
                        let syntax_anchor = Some(n.kind().to_string());
                        let symbol = enclosing_symbol(&n);
                        let (_norm, hash) = normalized_fragment(&n);
                        out.push(BaselineItem {
                            repository_path: file.path.clone(),
                            rule_id: rule.rule_id.clone(),
                            syntax_anchor,
                            symbol,
                            normalized_fragment: hash,
                            line_hint: Some(start),
                            exception: None,
                            audit: vec![format!("frozen at {now}")],
                        });
                    }
                }
            }
        }

        // 2. Signals
        for sig in &rule.signals {
            if !sig.languages.iter().any(|l| {
                matches!(l, sker_schema::Language::Any)
                    || matches!(
                        (l, file.path.rsplit('.').next().unwrap_or("")),
                        (sker_schema::Language::Go, "go")
                            | (sker_schema::Language::Python, "py")
                            | (
                                sker_schema::Language::Typescript,
                                "ts" | "tsx" | "js" | "jsx"
                            )
                            | (
                                sker_schema::Language::Yaml | sker_schema::Language::Infra,
                                "yaml" | "yml"
                            )
                            | (sker_schema::Language::Rust, "rs")
                            | (sker_schema::Language::Hcl, "tf" | "hcl")
                            | (sker_schema::Language::Java, "java")
                    )
            }) {
                continue;
            }
            let pattern = ast_grep_core::Pattern::new(&sig.pattern, lang.clone());
            for n in root.root().find_all(pattern) {
                let start = n.start_pos().line() as u32 + 1;
                let end = n.end_pos().line() as u32 + 1;
                if matched_spans.contains(&(start, end)) {
                    continue;
                }
                matched_spans.insert((start, end));
                let syntax_anchor = Some(n.kind().to_string());
                let symbol = enclosing_symbol(&n);
                let (_norm, hash) = normalized_fragment(&n);
                out.push(BaselineItem {
                    repository_path: file.path.clone(),
                    rule_id: rule.rule_id.clone(),
                    syntax_anchor,
                    symbol,
                    normalized_fragment: hash,
                    line_hint: Some(start),
                    exception: None,
                    audit: vec![format!("frozen at {now}")],
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn enclosing_symbol<D: ast_grep_core::Doc>(
    n: &ast_grep_core::Node<D>,
) -> Option<String> {
    for a in n.ancestors() {
        let kind = a.kind();
        if kind.contains("function")
            || kind.contains("method")
            || kind.contains("class")
            || kind.contains("type")
            || kind.contains("fn")
            || kind.contains("def")
        {
            if let Some(name_node) = a.field("name") {
                let text = name_node.text().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
            for child in a.children() {
                if child.kind().contains("identifier") || child.kind() == "name" {
                    let text = child.text().to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn normalized_fragment<D: ast_grep_core::Doc>(
    n: &ast_grep_core::Node<D>,
) -> (String, String) {
    let norm = n.text().split_whitespace().collect::<Vec<_>>().join(" ");
    let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
    (norm, hash)
}

pub(crate) fn glob(p: &str, path: &str) -> bool {
    Glob::new(p)
        .ok()
        .is_some_and(|g| g.compile_matcher().is_match(path))
}
pub(crate) fn path_matches(include: &[String], exclude: &[String], path: &str) -> bool {
    include.iter().any(|p| glob(p, path)) && !exclude.iter().any(|p| glob(p, path))
}

pub fn is_dockerfile(path: &str) -> bool {
    let filename = path.rsplit('/').next().unwrap_or(path);
    filename.eq_ignore_ascii_case("Dockerfile")
        || filename.starts_with("Dockerfile.")
        || path.ends_with(".dockerfile")
}

fn check_sql_file(
    src: &str,
    ctx: &CheckFileContext<'_>,
    out: &mut Vec<(CheckFinding, MatchAnchor)>,
    warnings: &mut Vec<String>,
) -> Result<bool, AnalysisError> {
    let file = ctx.file;
    let lines = ctx.lines;
    let bundle = ctx.bundle;
    let now = ctx.now;
    let deadline = ctx.deadline;
    check_deadline(deadline, &file.path)?;
    for rule in &bundle.rules {
        check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Deterministic
            || !ctx.path.scope_matches(&rule.scope)
            || ctx.path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        let is_expired_hotfix = rule.lifecycle.kind == sker_schema::LifecycleKind::IncidentHotfix
            && rule
                .lifecycle
                .hotfix_expires_at
                .is_some_and(|exp| exp < now);
        if is_expired_hotfix && let Some(exp) = rule.lifecycle.hotfix_expires_at {
            let msg = format!(
                "Rule '{}' incident hotfix expired at {}; BLOCK disposition suppressed",
                rule.rule_id, exp
            );
            if !warnings.contains(&msg) {
                warnings.push(msg);
            }
        }

        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = detector_yaml(rule, ctx.basis)?;

        check_deadline(deadline, &rule.rule_id)?;
        let violations = crate::lang::sql::check_sql_rules_with_deadline(
            src,
            pattern,
            det_yaml.as_deref(),
            deadline,
        )?;
        check_deadline(deadline, &rule.rule_id)?;
        for v in violations {
            check_deadline(deadline, &rule.rule_id)?;
            if !lines.iter().any(|l| *l >= v.start_line && *l <= v.end_line) {
                continue;
            }
            let norm = v.statement.split_whitespace().collect::<Vec<_>>().join(" ");
            let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
            let disposition = if rule.severity == RuleSeverity::Block && !is_expired_hotfix {
                FindingDisposition::Blocked
            } else {
                FindingDisposition::Warning
            };

            out.push((
                CheckFinding {
                    rule_id: rule.rule_id.clone(),
                    path: file.path.clone(),
                    start_line: v.start_line,
                    end_line: v.end_line,
                    track: rule.track,
                    severity: rule.severity,
                    disposition,
                    message: format!("{}: {}", rule.title, v.message),
                    alternatives: rule.compliant_alternatives.clone().unwrap_or_default(),
                    baseline_anchor: None,
                },
                MatchAnchor {
                    syntax_anchor: Some("sql_statement".into()),
                    symbol: None,
                    norm,
                    hash,
                },
            ));
        }
    }
    check_deadline(deadline, &file.path)?;
    Ok(true)
}

fn check_dockerfile_file(
    src: &str,
    ctx: &CheckFileContext<'_>,
    out: &mut Vec<(CheckFinding, MatchAnchor)>,
    warnings: &mut Vec<String>,
) -> Result<bool, AnalysisError> {
    let file = ctx.file;
    let lines = ctx.lines;
    let bundle = ctx.bundle;
    let now = ctx.now;
    let deadline = ctx.deadline;
    check_deadline(deadline, &file.path)?;
    for rule in &bundle.rules {
        check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Deterministic
            || !ctx.path.scope_matches(&rule.scope)
            || ctx.path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        let is_expired_hotfix = rule.lifecycle.kind == sker_schema::LifecycleKind::IncidentHotfix
            && rule
                .lifecycle
                .hotfix_expires_at
                .is_some_and(|exp| exp < now);
        if is_expired_hotfix && let Some(exp) = rule.lifecycle.hotfix_expires_at {
            let msg = format!(
                "Rule '{}' incident hotfix expired at {}; BLOCK disposition suppressed",
                rule.rule_id, exp
            );
            if !warnings.contains(&msg) {
                warnings.push(msg);
            }
        }

        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = detector_yaml(rule, ctx.basis)?;

        check_deadline(deadline, &rule.rule_id)?;
        let violations =
            crate::lang::dockerfile::check_dockerfile_rules(src, pattern, det_yaml.as_deref());
        check_deadline(deadline, &rule.rule_id)?;
        for v in violations {
            check_deadline(deadline, &rule.rule_id)?;
            if !lines.iter().any(|l| *l >= v.start_line && *l <= v.end_line) {
                continue;
            }
            let norm = v
                .instruction
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
            let disposition = if rule.severity == RuleSeverity::Block && !is_expired_hotfix {
                FindingDisposition::Blocked
            } else {
                FindingDisposition::Warning
            };

            out.push((
                CheckFinding {
                    rule_id: rule.rule_id.clone(),
                    path: file.path.clone(),
                    start_line: v.start_line,
                    end_line: v.end_line,
                    track: rule.track,
                    severity: rule.severity,
                    disposition,
                    message: format!("{}: {}", rule.title, v.message),
                    alternatives: rule.compliant_alternatives.clone().unwrap_or_default(),
                    baseline_anchor: None,
                },
                MatchAnchor {
                    syntax_anchor: Some("dockerfile_instruction".into()),
                    symbol: None,
                    norm,
                    hash,
                },
            ));
        }
    }
    check_deadline(deadline, &file.path)?;
    Ok(true)
}

fn collect_baseline_sql(
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    now: Timestamp,
    out: &mut Vec<BaselineItem>,
) -> Result<(), AnalysisError> {
    let src = String::from_utf8_lossy(&file.new_blob);
    for rule in bundle.rules.iter().filter(|r| {
        r.track == RuleTrack::Deterministic
            && path.scope_matches(&r.scope)
            && !path.is_exempt(&r.exemptions)
    }) {
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = detector_yaml(rule, basis)?;
        let violations = crate::lang::sql::check_sql_rules(&src, pattern, det_yaml.as_deref());
        for v in violations {
            let norm = v.statement.split_whitespace().collect::<Vec<_>>().join(" ");
            let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
            out.push(BaselineItem {
                repository_path: file.path.clone(),
                rule_id: rule.rule_id.clone(),
                syntax_anchor: Some("sql_statement".into()),
                symbol: None,
                normalized_fragment: hash,
                line_hint: Some(v.start_line),
                exception: None,
                audit: vec![format!("frozen at {now}")],
            });
        }
    }
    Ok(())
}

fn collect_baseline_dockerfile(
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    now: Timestamp,
    out: &mut Vec<BaselineItem>,
) -> Result<(), AnalysisError> {
    let src = String::from_utf8_lossy(&file.new_blob);
    for rule in bundle.rules.iter().filter(|r| {
        r.track == RuleTrack::Deterministic
            && path.scope_matches(&r.scope)
            && !path.is_exempt(&r.exemptions)
    }) {
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = detector_yaml(rule, basis)?;
        let violations =
            crate::lang::dockerfile::check_dockerfile_rules(&src, pattern, det_yaml.as_deref());
        for v in violations {
            let norm = v
                .instruction
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
            out.push(BaselineItem {
                repository_path: file.path.clone(),
                rule_id: rule.rule_id.clone(),
                syntax_anchor: Some("dockerfile_instruction".into()),
                symbol: None,
                normalized_fragment: hash,
                line_hint: Some(v.start_line),
                exception: None,
                audit: vec![format!("frozen at {now}")],
            });
        }
    }
    Ok(())
}

/// Resolves the detector YAML of a rule: inlined content first, then inline
/// YAML in `detector`, then a detector file resolved against every basis root.
pub(crate) fn detector_yaml(
    rule: &RuleEntry,
    basis: &ScopeBasis,
) -> Result<Option<String>, AnalysisError> {
    if let Some(content) = rule.detector_content.as_deref() {
        return Ok(Some(content.to_string()));
    }
    let Some(reference) = rule.detector.as_deref() else {
        return Ok(None);
    };
    if is_inline_detector_yaml(reference) {
        return Ok(Some(reference.to_string()));
    }
    basis
        .read_detector(reference)
        .map(Some)
        .map_err(|detail| AnalysisError::RuleEvaluation {
            rule_id: rule.rule_id.clone(),
            detail,
        })
}

fn is_inline_detector_yaml(value: &str) -> bool {
    value.contains('\n')
        || (value.contains(':') && !value.ends_with(".yaml") && !value.ends_with(".yml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::*;
    use std::time::{Duration, Instant};

    fn test_rule(rule_id: &str) -> RuleEntry {
        RuleEntry {
            schema_version: "sker.entry/v1".into(),
            rule_id: rule_id.into(),
            version: "1".into(),
            title: "avoid println".into(),
            domain: "logging".into(),
            description: "Use structured logging instead".into(),
            rationale: None,
            severity: RuleSeverity::Warn,
            track: RuleTrack::Deterministic,
            scope: EntryScope {
                include_paths: vec!["**/*.rs".into()],
                exclude_paths: vec![],
            },
            signals: vec![RuleSignal {
                signal_id: "println".into(),
                languages: vec![Language::Rust],
                description: "println macro".into(),
                pattern: "println!($$$ARGS)".into(),
                engine: None,
                detector: None,
            }],
            detector: None,
            detector_content: None,
            exemptions: vec![],
            overrides: vec![],
            fixtures: vec![],
            compliant_alternatives: Some(vec!["Use a structured logger".into()]),
            lifecycle: Lifecycle {
                kind: LifecycleKind::Ordinary,
                cooldown_hours: Some(24),
                hotfix_expires_at: None,
                review_by: None,
            },
            consult: ConsultMetadata {
                synonyms: vec![],
                keywords: vec![],
            },
            tags: vec![],
        }
    }

    fn test_bundle() -> RuleBundle {
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules: vec![test_rule("rust.first"), test_rule("rust.later")],
            metadata: BundleMetadata {
                created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        }
    }

    fn test_request() -> AnalysisRequest {
        AnalysisRequest {
            repository_root: ".".into(),
            base_revision: "base".into(),
            head_revision: "head".into(),
            diff: vec![DiffEntry {
                path: "src/main.rs".into(),
                status: DiffStatus::Modified,
                old_mode: Some(0o100644),
                new_mode: Some(0o100644),
                old_blob: vec![],
                new_blob: b"fn main() {\n    println!(\"first\");\n    println!(\"second\");\n}\n"
                    .to_vec(),
                added_lines: vec![2, 3],
                modified_lines: vec![],
            }],
            baseline: vec![],
            now: "2026-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn expired_deadline_stops_before_any_rule_is_evaluated() {
        let deadline = Instant::now() - Duration::from_secs(1);
        let error =
            analyze_with_deadline(&test_bundle(), &test_request(), Some(deadline)).unwrap_err();

        assert!(is_deadline_exceeded(&error));
        assert!(matches!(
            error,
            AnalysisError::RuleEvaluation { rule_id, detail }
                if rule_id == "<analysis>" && detail == DEADLINE_EXCEEDED_DETAIL
        ));
    }

    #[test]
    fn file_rule_loop_does_not_emit_findings_after_deadline() {
        let request = test_request();
        let bundle = test_bundle();
        let file = &request.diff[0];
        let basis = ScopeBasis::from_repository_root(&request.repository_root);
        let ctx = CheckFileContext {
            file,
            lines: &file.added_lines,
            bundle: &bundle,
            basis: &basis,
            path: basis.resolve(&file.path),
            now: request.now,
            deadline: Some(Instant::now() - Duration::from_secs(1)),
        };
        let mut findings = Vec::new();
        let mut warnings = Vec::new();

        let error =
            check_lang(Rust, "fn main() {}", &ctx, &mut findings, &mut warnings).unwrap_err();

        assert!(is_deadline_exceeded(&error));
        assert!(findings.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn no_deadline_preserves_all_rule_findings() {
        let bundle = test_bundle();
        let request = test_request();
        let report = analyze(&bundle, &request).unwrap();
        let explicit_unlimited = analyze_with_deadline(&bundle, &request, None).unwrap();
        let future_deadline = analyze_with_deadline(
            &bundle,
            &request,
            Some(Instant::now() + Duration::from_secs(60)),
        )
        .unwrap();

        assert_eq!(report, explicit_unlimited);
        assert_eq!(report, future_deadline);
        assert_eq!(report.findings.len(), 4);
        assert_eq!(report.findings[0].rule_id, "rust.first");
        assert_eq!(report.findings[1].rule_id, "rust.later");
    }

    #[test]
    fn deadline_classification_does_not_hide_other_rule_errors() {
        let timeout = check_deadline(Some(Instant::now()), "rust.first").unwrap_err();
        let engine_error = AnalysisError::RuleEvaluation {
            rule_id: "rust.first".into(),
            detail: "matcher compilation failed".into(),
        };

        assert!(is_deadline_exceeded(&timeout));
        assert!(!is_deadline_exceeded(&engine_error));
        assert!(check_deadline(None, "rust.first").is_ok());
    }
}
