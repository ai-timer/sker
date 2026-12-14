use ast_grep_core::{Language, tree_sitter::LanguageExt};
use ast_grep_language::{Go, Hcl, Java, Python, Rust, SupportLang, Tsx, Yaml};
use sker_schema::{
    AnalysisError, AnalysisRequest, CheckFinding, FindingDisposition, RuleBundle, RuleSeverity,
    RuleTrack,
};
use std::time::Instant;

use crate::scope::{ResolvedPath, ScopeBasis};

pub(crate) fn extract(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    basis: &ScopeBasis,
    deadline: Option<Instant>,
) -> Result<Vec<CheckFinding>, AnalysisError> {
    let mut out = Vec::new();
    for file in &request.diff {
        crate::rules::check_deadline(deadline, &file.path)?;
        let ext = file.path.rsplit('.').next().unwrap_or("");
        let path = basis.resolve(&file.path);
        if crate::rules::is_dockerfile(&file.path) {
            scan_dockerfile(file, bundle, basis, &path, &mut out, deadline)?;
        } else {
            match ext {
                "go" => scan(Go, file, bundle, basis, &path, &mut out, deadline)?,
                "py" => scan(Python, file, bundle, basis, &path, &mut out, deadline)?,
                "ts" | "tsx" | "js" | "jsx" => {
                    scan(Tsx, file, bundle, basis, &path, &mut out, deadline)?
                }
                "yaml" | "yml" => scan(Yaml, file, bundle, basis, &path, &mut out, deadline)?,
                "rs" => scan(Rust, file, bundle, basis, &path, &mut out, deadline)?,
                "tf" | "hcl" => scan(Hcl, file, bundle, basis, &path, &mut out, deadline)?,
                "java" => scan(Java, file, bundle, basis, &path, &mut out, deadline)?,
                "sql" => scan_sql(file, bundle, basis, &path, &mut out, deadline)?,
                _ => (),
            }
        }
        crate::rules::check_deadline(deadline, &file.path)?;
    }
    Ok(out)
}

fn scan<L>(
    lang: L,
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError>
where
    L: Language + LanguageExt + Clone,
{
    let src = String::from_utf8_lossy(&file.new_blob);
    let root = lang.ast_grep(&src);
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !path.scope_matches(&rule.scope)
            || path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let det_yaml = crate::rules::detector_yaml(rule, basis)?;
        if let Some(yaml) = det_yaml {
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            if let Ok(configs) =
                ast_grep_config::from_yaml_string::<SupportLang>(&yaml, &Default::default())
            {
                for config in configs {
                    crate::rules::check_deadline(deadline, &rule.rule_id)?;
                    if let Ok(matcher) = config.get_matcher(&Default::default()) {
                        crate::rules::check_deadline(deadline, &rule.rule_id)?;
                        for node in root.root().find_all(matcher) {
                            crate::rules::check_deadline(deadline, &rule.rule_id)?;
                            let line = node.start_pos().line() as u32 + 1;
                            if file.added_lines.contains(&line)
                                || file.modified_lines.contains(&line)
                            {
                                out.push(CheckFinding {
                                    rule_id: rule.rule_id.clone(),
                                    path: file.path.clone(),
                                    start_line: line,
                                    end_line: node.end_pos().line() as u32 + 1,
                                    track: RuleTrack::Semantic,
                                    severity: rule.severity,
                                    disposition: FindingDisposition::PendingSemantic,
                                    message: "pending semantic judgment".into(),
                                    alternatives: if rule.severity == RuleSeverity::Block {
                                        rule.compliant_alternatives.clone().unwrap_or_default()
                                    } else {
                                        Vec::new()
                                    },
                                    baseline_anchor: None,
                                });
                            }
                        }
                    }
                }
            }
        }

        for sig in &rule.signals {
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            if sig.pattern.is_empty() {
                continue;
            }
            let ext = file.path.rsplit('.').next().unwrap_or("");
            if !sig.languages.iter().any(|l| {
                matches!(l, sker_schema::Language::Any)
                    || matches!(
                        (l, ext),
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
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            let pattern = ast_grep_core::Pattern::new(&sig.pattern, lang.clone());
            for node in root.root().find_all(pattern) {
                crate::rules::check_deadline(deadline, &rule.rule_id)?;
                let line = node.start_pos().line() as u32 + 1;
                if file.added_lines.contains(&line) || file.modified_lines.contains(&line) {
                    out.push(CheckFinding {
                        rule_id: rule.rule_id.clone(),
                        path: file.path.clone(),
                        start_line: line,
                        end_line: node.end_pos().line() as u32 + 1,
                        track: RuleTrack::Semantic,
                        severity: rule.severity,
                        disposition: FindingDisposition::PendingSemantic,
                        message: "pending semantic judgment".into(),
                        alternatives: if rule.severity == RuleSeverity::Block {
                            rule.compliant_alternatives.clone().unwrap_or_default()
                        } else {
                            Vec::new()
                        },
                        baseline_anchor: None,
                    });
                }
            }
        }
    }
    crate::rules::check_deadline(deadline, &file.path)?;
    Ok(())
}

fn scan_sql(
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError> {
    let src = String::from_utf8_lossy(&file.new_blob);
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !path.scope_matches(&rule.scope)
            || path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let det_yaml = crate::rules::detector_yaml(rule, basis)?;
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let violations = crate::lang::sql::check_sql_rules_with_deadline(
            &src,
            pattern,
            det_yaml.as_deref(),
            deadline,
        )?;
        for v in violations {
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            if file.added_lines.contains(&v.start_line)
                || file.modified_lines.contains(&v.start_line)
            {
                out.push(CheckFinding {
                    rule_id: rule.rule_id.clone(),
                    path: file.path.clone(),
                    start_line: v.start_line,
                    end_line: v.end_line,
                    track: RuleTrack::Semantic,
                    severity: rule.severity,
                    disposition: FindingDisposition::PendingSemantic,
                    message: "pending semantic judgment".into(),
                    alternatives: if rule.severity == RuleSeverity::Block {
                        rule.compliant_alternatives.clone().unwrap_or_default()
                    } else {
                        Vec::new()
                    },
                    baseline_anchor: None,
                });
            }
        }
    }
    crate::rules::check_deadline(deadline, &file.path)?;
    Ok(())
}

fn scan_dockerfile(
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    basis: &ScopeBasis,
    path: &ResolvedPath,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError> {
    let src = String::from_utf8_lossy(&file.new_blob);
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !path.scope_matches(&rule.scope)
            || path.is_exempt(&rule.exemptions)
        {
            continue;
        }
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let det_yaml = crate::rules::detector_yaml(rule, basis)?;
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let violations =
            crate::lang::dockerfile::check_dockerfile_rules(&src, pattern, det_yaml.as_deref());
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        for v in violations {
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            if file.added_lines.contains(&v.start_line)
                || file.modified_lines.contains(&v.start_line)
            {
                out.push(CheckFinding {
                    rule_id: rule.rule_id.clone(),
                    path: file.path.clone(),
                    start_line: v.start_line,
                    end_line: v.end_line,
                    track: RuleTrack::Semantic,
                    severity: rule.severity,
                    disposition: FindingDisposition::PendingSemantic,
                    message: "pending semantic judgment".into(),
                    alternatives: if rule.severity == RuleSeverity::Block {
                        rule.compliant_alternatives.clone().unwrap_or_default()
                    } else {
                        Vec::new()
                    },
                    baseline_anchor: None,
                });
            }
        }
    }
    crate::rules::check_deadline(deadline, &file.path)?;
    Ok(())
}
