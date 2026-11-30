use sker_schema::{
    AnalysisRequest, BundleMetadata, CaptureError, CaptureInput, CaptureReport, CaptureStatus,
    ConsultMetadata, DiffEntry, DiffStatus, EntryFixture, EntryScope, FixturePolarity,
    FixtureResult, FixtureTrigger, Language, Lifecycle, LifecycleKind, RuleBundle, RuleEntry,
    RuleSeverity, RuleSignal, RuleTrack, compute_bundle_sha256,
};

use super::generalize::GeneralizedPattern;

fn file_extension_for_language(lang: Language) -> &'static str {
    match lang {
        Language::Go => "go",
        Language::Python => "py",
        Language::Typescript => "ts",
        Language::Rust => "rs",
        Language::Yaml | Language::Infra => "yaml",
        Language::Sql => "sql",
        Language::Dockerfile => "dockerfile",
        Language::Hcl => "tf",
        Language::Java => "java",
        Language::Any => "txt",
    }
}

fn default_domain_for_language(lang: Language) -> String {
    match lang {
        Language::Sql => "sql.security".into(),
        Language::Dockerfile => "docker.security".into(),
        Language::Hcl => "infra.security".into(),
        Language::Java => "java.safety".into(),
        Language::Go => "go.safety".into(),
        Language::Python => "py.safety".into(),
        Language::Rust => "rust.safety".into(),
        Language::Typescript => "ts.safety".into(),
        _ => "general.safety".into(),
    }
}

pub fn wrap_fixture_code(lang: Language, code: &str) -> String {
    let trimmed = code.trim();
    match lang {
        Language::Go if !trimmed.contains("package ") => {
            format!("package main\n\nfunc main() {{\n    {}\n}}\n", trimmed)
        }
        Language::Java if !trimmed.contains("class ") => {
            format!(
                "public class FixtureTest {{\n    public void testMethod() {{\n        {}\n    }}\n}}\n",
                trimmed
            )
        }
        Language::Rust if !trimmed.contains("fn ") => {
            format!("fn main() {{\n    {}\n}}\n", trimmed)
        }
        _ => trimmed.to_string(),
    }
}

pub fn synthesize_and_verify(
    input: &CaptureInput,
    pat_info: &GeneralizedPattern,
) -> Result<CaptureReport, CaptureError> {
    let ext = file_extension_for_language(pat_info.target_language);
    let domain = input
        .domain
        .clone()
        .unwrap_or_else(|| default_domain_for_language(pat_info.target_language));

    let sanitized_slug: String = input
        .intent
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let sanitized_slug = sanitized_slug.trim_matches('-');
    let slug = if sanitized_slug.is_empty() {
        "rule"
    } else if sanitized_slug.len() > 30 {
        &sanitized_slug[..30]
    } else {
        sanitized_slug
    };

    let rule_id = format!("{}.{}", domain, slug);
    let title = input.title.clone().unwrap_or_else(|| {
        if input.intent.len() < 5 {
            format!("Prevent {}", input.intent)
        } else {
            input.intent.clone()
        }
    });

    let positive_path = format!("fixtures/positive.{ext}");
    let negative_path = format!("fixtures/negative.{ext}");

    let include_path = if pat_info.target_language == Language::Dockerfile {
        "**/Dockerfile*".to_string()
    } else {
        format!("**/*.{ext}")
    };

    let entry = RuleEntry {
        schema_version: "sker.entry/v1".into(),
        rule_id: rule_id.clone(),
        version: "1.0.0".into(),
        title: title.clone(),
        domain,
        description: input.intent.clone(),
        rationale: None,
        severity: RuleSeverity::Block,
        track: RuleTrack::Deterministic,
        scope: EntryScope {
            include_paths: vec![include_path],
            exclude_paths: vec![],
        },
        signals: vec![RuleSignal {
            signal_id: "sig_captured".into(),
            languages: vec![pat_info.target_language],
            description: input.intent.clone(),
            pattern: pat_info.pattern.clone(),
            detector: pat_info.detector_yaml.clone(),
            engine: Some(pat_info.engine),
        }],
        detector: pat_info.detector_yaml.clone(),
        detector_content: pat_info.detector_yaml.clone(),
        exemptions: vec![],
        overrides: vec![],
        fixtures: vec![
            EntryFixture {
                fixture_id: "positive_01".into(),
                polarity: FixturePolarity::Positive,
                path: positive_path.clone(),
                expected: FixtureTrigger::Trigger,
            },
            EntryFixture {
                fixture_id: "negative_01".into(),
                polarity: FixturePolarity::Negative,
                path: negative_path.clone(),
                expected: FixtureTrigger::NoTrigger,
            },
        ],
        compliant_alternatives: Some(vec![pat_info.compliant_snippet.trim().to_string()]),
        lifecycle: Lifecycle {
            kind: LifecycleKind::Ordinary,
            cooldown_hours: Some(24),
            hotfix_expires_at: None,
            review_by: None,
        },
        consult: ConsultMetadata {
            synonyms: input.synonyms.clone().unwrap_or_default(),
            keywords: vec![],
        },
        tags: vec!["captured".into()],
    };

    entry.validate().map_err(|e| CaptureError::SchemaInvalid {
        detail: e.to_string(),
    })?;

    // In-memory bidirectional regression test
    let sources = vec![];
    let digest = compute_bundle_sha256(&sources, std::slice::from_ref(&entry)).map_err(|e| {
        CaptureError::SchemaInvalid {
            detail: format!("computing bundle digest: {e}"),
        }
    })?;
    let now = sker_schema::Timestamp::now();
    let repo_root = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into());
    let bundle = RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: digest.clone(),
        bundle_sha256: digest,
        sources,
        rules: vec![entry.clone()],
        metadata: BundleMetadata {
            created_at: now,
            compiler_version: "0.2.0".into(),
        },
    };

    // 1. Positive test: must trigger
    let pos_code = wrap_fixture_code(pat_info.target_language, &input.snippet);
    let pos_lines_count = pos_code.matches('\n').count() as u32 + 1;
    let pos_lines: Vec<u32> = (1..=pos_lines_count).collect();
    let pos_diff = DiffEntry {
        path: positive_path.clone(),
        status: DiffStatus::Added,
        old_mode: None,
        new_mode: None,
        old_blob: vec![],
        new_blob: pos_code.as_bytes().to_vec(),
        added_lines: pos_lines,
        modified_lines: vec![],
    };
    let pos_req = AnalysisRequest {
        repository_root: repo_root.clone(),
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![pos_diff],
        baseline: vec![],
        now,
    };
    let pos_report =
        crate::rules::analyze(&bundle, &pos_req).map_err(|_| CaptureError::RegressionFailed {
            rule_id: rule_id.clone(),
            fixture_id: "positive_01".into(),
        })?;
    let pos_triggered = pos_report
        .findings
        .iter()
        .any(|f| f.rule_id == rule_id && f.disposition == sker_schema::FindingDisposition::Blocked);

    let pos_result = FixtureResult {
        fixture_id: "positive_01".into(),
        triggered: pos_triggered,
        passed: pos_triggered,
        message: if pos_triggered {
            None
        } else {
            Some("Positive fixture failed to trigger rule BLOCK".into())
        },
    };

    // 2. Negative test: must NOT trigger
    let neg_code = wrap_fixture_code(pat_info.target_language, &pat_info.compliant_snippet);
    let neg_lines_count = neg_code.matches('\n').count() as u32 + 1;
    let neg_lines: Vec<u32> = (1..=neg_lines_count).collect();
    let neg_diff = DiffEntry {
        path: negative_path.clone(),
        status: DiffStatus::Added,
        old_mode: None,
        new_mode: None,
        old_blob: vec![],
        new_blob: neg_code.as_bytes().to_vec(),
        added_lines: neg_lines,
        modified_lines: vec![],
    };
    let neg_req = AnalysisRequest {
        repository_root: repo_root,
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![neg_diff],
        baseline: vec![],
        now,
    };
    let neg_report =
        crate::rules::analyze(&bundle, &neg_req).map_err(|_| CaptureError::RegressionFailed {
            rule_id: rule_id.clone(),
            fixture_id: "negative_01".into(),
        })?;
    let neg_triggered = neg_report.findings.iter().any(|f| f.rule_id == rule_id);

    let neg_result = FixtureResult {
        fixture_id: "negative_01".into(),
        triggered: neg_triggered,
        passed: !neg_triggered,
        message: if !neg_triggered {
            None
        } else {
            Some("Negative fixture unexpectedly triggered rule".into())
        },
    };

    let all_passed = pos_result.passed && neg_result.passed;
    if !all_passed {
        return Ok(CaptureReport {
            status: CaptureStatus::RegressionFailed,
            entry: None,
            fixture_results: vec![pos_result, neg_result],
            reason: "Regression gate failed: positive must trigger and negative must be clean"
                .into(),
        });
    }

    Ok(CaptureReport {
        status: CaptureStatus::PreviewOnly,
        entry: Some(entry),
        fixture_results: vec![pos_result, neg_result],
        reason: "Proposal generated and verified by in-memory regression testing".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::generalize::generalize_pattern;
    use sker_schema::CaptureExpected;

    #[test]
    fn test_positive_and_negative_regression_sql() {
        let input = CaptureInput {
            language: Language::Sql,
            intent: "Drop table protection".into(),
            snippet: "DROP TABLE accounts;".into(),
            expected: CaptureExpected::Forbid,
            domain: Some("sql.safety".into()),
            title: Some("Avoid drop table".into()),
            synonyms: None,
        };
        let pattern_info = generalize_pattern(&input).expect("generalize");
        let report = synthesize_and_verify(&input, &pattern_info).expect("synthesize");
        assert_eq!(report.status, CaptureStatus::PreviewOnly);
        assert!(report.entry.is_some());
        assert_eq!(report.fixture_results.len(), 2);
        assert!(report.fixture_results[0].passed);
        assert!(report.fixture_results[1].passed);
    }

    #[test]
    fn test_positive_and_negative_regression_go() {
        let input = CaptureInput {
            language: Language::Go,
            intent: "Avoid printing raw secrets".into(),
            snippet: "fmt.Printf(\"%s\", secret)".into(),
            expected: CaptureExpected::Forbid,
            domain: Some("go.logging".into()),
            title: Some("Do not log secrets".into()),
            synonyms: None,
        };
        let pattern_info = generalize_pattern(&input).expect("generalize");
        let report = synthesize_and_verify(&input, &pattern_info).expect("synthesize");
        assert_eq!(report.status, CaptureStatus::PreviewOnly);
        assert!(report.entry.is_some());
        assert!(report.fixture_results.iter().all(|r| r.passed));
    }
}
