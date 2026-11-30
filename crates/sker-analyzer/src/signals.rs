use ast_grep_core::{Language, tree_sitter::LanguageExt};
use ast_grep_language::{Go, Hcl, Java, Python, Rust, SupportLang, Tsx, Yaml};
use sker_schema::{
    AnalysisError, AnalysisRequest, CheckFinding, FindingDisposition, RuleBundle, RuleSeverity,
    RuleTrack,
};
use std::time::Instant;

pub(crate) fn extract(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    deadline: Option<Instant>,
) -> Result<Vec<CheckFinding>, AnalysisError> {
    let mut out = Vec::new();
    for file in &request.diff {
        crate::rules::check_deadline(deadline, &file.path)?;
        let ext = file.path.rsplit('.').next().unwrap_or("");
        let src = String::from_utf8_lossy(&file.new_blob);
        if crate::rules::is_dockerfile(&file.path) {
            scan_dockerfile(&src, file, bundle, &mut out, deadline)?;
        } else {
            match ext {
                "go" => scan(Go, &src, file, bundle, &mut out, deadline)?,
                "py" => scan(Python, &src, file, bundle, &mut out, deadline)?,
                "ts" | "tsx" | "js" | "jsx" => scan(Tsx, &src, file, bundle, &mut out, deadline)?,
                "yaml" | "yml" => scan(Yaml, &src, file, bundle, &mut out, deadline)?,
                "rs" => scan(Rust, &src, file, bundle, &mut out, deadline)?,
                "tf" | "hcl" => scan(Hcl, &src, file, bundle, &mut out, deadline)?,
                "java" => scan(Java, &src, file, bundle, &mut out, deadline)?,
                "sql" => scan_sql(&src, file, bundle, &mut out, deadline)?,
                _ => (),
            }
        }
        crate::rules::check_deadline(deadline, &file.path)?;
    }
    Ok(out)
}

fn scan<L>(
    lang: L,
    src: &str,
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError>
where
    L: Language + LanguageExt + Clone,
{
    let root = lang.ast_grep(src);
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !crate::rules::path_matches(
                &rule.scope.include_paths,
                &rule.scope.exclude_paths,
                &file.path,
            )
            || rule
                .exemptions
                .iter()
                .any(|e| e.paths.iter().any(|p| crate::rules::glob(p, &file.path)))
        {
            continue;
        }
        let det_yaml = rule.detector_content.as_deref().or_else(|| {
            let det = rule.detector.as_deref()?;
            if det.contains('\n')
                || (det.contains(':') && !det.ends_with(".yaml") && !det.ends_with(".yml"))
            {
                Some(det)
            } else {
                None
            }
        });
        if let Some(yaml) = det_yaml {
            crate::rules::check_deadline(deadline, &rule.rule_id)?;
            if let Ok(configs) =
                ast_grep_config::from_yaml_string::<SupportLang>(yaml, &Default::default())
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
    src: &str,
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError> {
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !crate::rules::path_matches(
                &rule.scope.include_paths,
                &rule.scope.exclude_paths,
                &file.path,
            )
            || rule
                .exemptions
                .iter()
                .any(|e| e.paths.iter().any(|p| crate::rules::glob(p, &file.path)))
        {
            continue;
        }
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = rule.detector_content.as_deref().or_else(|| {
            let det = rule.detector.as_deref()?;
            if det.contains('\n')
                || (det.contains(':') && !det.ends_with(".yaml") && !det.ends_with(".yml"))
            {
                Some(det)
            } else {
                None
            }
        });
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let violations =
            crate::lang::sql::check_sql_rules_with_deadline(src, pattern, det_yaml, deadline)?;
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
    src: &str,
    file: &sker_schema::DiffEntry,
    bundle: &RuleBundle,
    out: &mut Vec<CheckFinding>,
    deadline: Option<Instant>,
) -> Result<(), AnalysisError> {
    for rule in &bundle.rules {
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        if rule.track != RuleTrack::Semantic
            || !crate::rules::path_matches(
                &rule.scope.include_paths,
                &rule.scope.exclude_paths,
                &file.path,
            )
            || rule
                .exemptions
                .iter()
                .any(|e| e.paths.iter().any(|p| crate::rules::glob(p, &file.path)))
        {
            continue;
        }
        let pattern = rule
            .signals
            .iter()
            .map(|s| s.pattern.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("");
        let det_yaml = rule.detector_content.as_deref().or_else(|| {
            let det = rule.detector.as_deref()?;
            if det.contains('\n')
                || (det.contains(':') && !det.ends_with(".yaml") && !det.ends_with(".yml"))
            {
                Some(det)
            } else {
                None
            }
        });
        crate::rules::check_deadline(deadline, &rule.rule_id)?;
        let violations = crate::lang::dockerfile::check_dockerfile_rules(src, pattern, det_yaml);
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
