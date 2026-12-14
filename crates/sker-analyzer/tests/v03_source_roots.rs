use std::path::{Path, PathBuf};

use sker_analyzer::microcheck::FastMicroChecker;
use sker_analyzer::{Analyzer, generate_baseline, generate_baseline_with_scope};
use sker_schema::{
    AnalysisRequest, AutoCompileOutcome, BundleMetadata, CheckReport, ConsultMetadata,
    DegradedReason, DiffAnalyzer, DiffEntry, DiffStatus, EntryFixture, EntryScope, Exemption,
    FindingDisposition, FixturePolarity, FixtureTrigger, Language, Lifecycle, LifecycleKind,
    MicroCheckRequest, MicroCheckResult, MicroCheckVerdict, MicroChecker, MonorepoScope,
    ParserEngine, RuleBundle, RuleEntry, RuleSeverity, RuleSignal, RuleTrack, ScopedConfigLayer,
    compute_bundle_sha256,
};

const MICROCHECK_BUDGET_MS: u64 = 30;
const TEST_FUNCTIONAL_BUDGET_MS: u64 = 5_000;

fn base_rule(rule_id: &str, include: &[&str], exclude: &[&str], exempt: &[&str]) -> RuleEntry {
    RuleEntry {
        schema_version: "sker.entry/v1".into(),
        rule_id: rule_id.into(),
        version: "1.0.0".into(),
        title: format!("Rule {rule_id}"),
        domain: "sql.safety".into(),
        description: format!("Description for {rule_id}"),
        rationale: None,
        severity: RuleSeverity::Block,
        track: RuleTrack::Deterministic,
        scope: EntryScope {
            include_paths: include.iter().map(|path| (*path).to_string()).collect(),
            exclude_paths: exclude.iter().map(|path| (*path).to_string()).collect(),
        },
        signals: vec![],
        detector: None,
        detector_content: None,
        exemptions: exempt
            .iter()
            .map(|path| Exemption {
                exemption_id: "legacy".into(),
                paths: vec![(*path).to_string()],
                reason: "frozen legacy migrations".into(),
                expires_at: "2099-01-01T00:00:00Z".parse().unwrap(),
                approved_by: "owner".into(),
            })
            .collect(),
        overrides: vec![],
        fixtures: vec![
            EntryFixture {
                fixture_id: "pos".into(),
                polarity: FixturePolarity::Positive,
                path: "pos.sql".into(),
                expected: FixtureTrigger::Trigger,
            },
            EntryFixture {
                fixture_id: "neg".into(),
                polarity: FixturePolarity::Negative,
                path: "neg.sql".into(),
                expected: FixtureTrigger::NoTrigger,
            },
        ],
        compliant_alternatives: Some(vec!["compliant alternative".into()]),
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

fn sql_rule(rule_id: &str, include: &[&str], exclude: &[&str], exempt: &[&str]) -> RuleEntry {
    let mut rule = base_rule(rule_id, include, exclude, exempt);
    rule.signals = vec![RuleSignal {
        signal_id: "drop".into(),
        languages: vec![Language::Sql],
        description: "drop statement".into(),
        pattern: "DROP TABLE".into(),
        detector: None,
        engine: Some(ParserEngine::Sqlparser),
    }];
    rule
}

fn bundle(rules: Vec<RuleEntry>) -> RuleBundle {
    let digest = compute_bundle_sha256(&[], &rules).unwrap();
    RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: digest.clone(),
        bundle_sha256: digest,
        sources: vec![],
        rules,
        metadata: BundleMetadata {
            created_at: "2026-12-01T00:00:00Z".parse().unwrap(),
            compiler_version: "0.3.0-test".into(),
        },
    }
}

fn request(repository_root: &str, path: &str, content: &str) -> AnalysisRequest {
    let line_count = content.matches('\n').count() as u32 + 1;
    AnalysisRequest {
        repository_root: repository_root.into(),
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![DiffEntry {
            path: path.into(),
            status: DiffStatus::Added,
            old_mode: None,
            new_mode: None,
            old_blob: vec![],
            new_blob: content.as_bytes().to_vec(),
            added_lines: (1..=line_count).collect(),
            modified_lines: vec![],
        }],
        baseline: vec![],
        now: "2026-12-01T00:00:00Z".parse().unwrap(),
    }
}

fn scope(git_root: &Path, active_root: &Path) -> MonorepoScope {
    MonorepoScope {
        git_root: Some(git_root.to_path_buf()),
        active_root: active_root.to_path_buf(),
        config_chain: vec![
            ScopedConfigLayer {
                root_dir: git_root.to_path_buf(),
                config_path: git_root.join(".sker.yaml"),
                is_ancestor: true,
            },
            ScopedConfigLayer {
                root_dir: active_root.to_path_buf(),
                config_path: active_root.join(".sker.yaml"),
                is_ancestor: false,
            },
        ],
        source_roots: vec![git_root.to_path_buf(), active_root.to_path_buf()],
    }
}

fn rule_ids(report: &CheckReport) -> Vec<String> {
    let mut ids: Vec<String> = report
        .findings
        .iter()
        .map(|finding| finding.rule_id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn microcheck_request(file_path: &str, content: &str, budget_ms: u64) -> MicroCheckRequest {
    MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: file_path.into(),
        content: Some(content.into()),
        repo_root: Some("/repo".into()),
        budget_ms: Some(budget_ms),
    }
}

#[test]
fn source_roots_match_ancestor_and_subpackage_rules_for_the_same_file() {
    let bundle = bundle(vec![
        sql_rule("sql.ancestor-no-drop", &["apps/web/**/*.sql"], &[], &[]),
        sql_rule("sql.subpackage-no-drop", &["migrations/*.sql"], &[], &[]),
    ]);
    let scope = scope(Path::new("/repo"), Path::new("/repo/apps/web"));
    let request = request(
        "/repo",
        "apps/web/migrations/001.sql",
        "DROP TABLE users;\n",
    );

    let scoped = Analyzer
        .analyze_with_scope(&bundle, &request, &scope)
        .expect("scoped analyze");
    assert_eq!(
        rule_ids(&scoped),
        vec![
            "sql.ancestor-no-drop".to_string(),
            "sql.subpackage-no-drop".to_string()
        ]
    );

    let unscoped = Analyzer.analyze(&bundle, &request).expect("analyze");
    assert_eq!(
        rule_ids(&unscoped),
        vec!["sql.ancestor-no-drop".to_string()]
    );
}

#[test]
fn source_roots_apply_exclusions_and_exemptions_from_the_declaring_root() {
    let bundle = bundle(vec![
        sql_rule(
            "sql.ancestor-no-drop",
            &["apps/**/*.sql"],
            &["apps/web/generated/*"],
            &[],
        ),
        sql_rule(
            "sql.subpackage-no-drop",
            &["migrations/*.sql"],
            &[],
            &["migrations/legacy/*"],
        ),
    ]);
    let scope = scope(Path::new("/repo"), Path::new("/repo/apps/web"));

    let generated = Analyzer
        .analyze_with_scope(
            &bundle,
            &request("/repo", "apps/web/generated/001.sql", "DROP TABLE users;\n"),
            &scope,
        )
        .expect("generated analyze");
    assert!(rule_ids(&generated).is_empty(), "{:?}", generated.findings);

    let legacy = Analyzer
        .analyze_with_scope(
            &bundle,
            &request(
                "/repo",
                "apps/web/migrations/legacy/001.sql",
                "DROP TABLE users;\n",
            ),
            &scope,
        )
        .expect("legacy analyze");
    assert_eq!(
        rule_ids(&legacy),
        vec!["sql.ancestor-no-drop".to_string()],
        "the sub-package exemption must suppress only the sub-package rule"
    );

    let plain = Analyzer
        .analyze_with_scope(
            &bundle,
            &request(
                "/repo",
                "apps/web/migrations/002.sql",
                "DROP TABLE users;\n",
            ),
            &scope,
        )
        .expect("plain analyze");
    assert_eq!(
        rule_ids(&plain),
        vec![
            "sql.ancestor-no-drop".to_string(),
            "sql.subpackage-no-drop".to_string()
        ]
    );
}

#[test]
fn source_roots_resolve_detector_files_relative_to_the_declaring_root() {
    let root = std::env::temp_dir().join(format!(
        "sker-source-roots-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let active_root = root.join("apps/web");
    std::fs::create_dir_all(active_root.join("detectors")).unwrap();
    std::fs::write(
        active_root.join("detectors/no-eval.yaml"),
        "id: py.no-eval\nlanguage: python\nrule:\n  pattern: eval($$$ARGS)\n",
    )
    .unwrap();

    let mut rule = base_rule("py.no-eval", &["**/*.py"], &[], &[]);
    rule.detector = Some("detectors/no-eval.yaml".into());
    let bundle = bundle(vec![rule]);
    let scope = scope(&root, &active_root);
    let request = request(
        &root.display().to_string(),
        "apps/web/src/handler.py",
        "def run(value):\n    eval(value)\n",
    );

    let scoped = Analyzer
        .analyze_with_scope(&bundle, &request, &scope)
        .expect("detector resolved against the active root");
    assert_eq!(rule_ids(&scoped), vec!["py.no-eval".to_string()]);

    let error = Analyzer
        .analyze(&bundle, &request)
        .expect_err("detector outside the repository root must not be silently ignored");
    assert!(
        error.to_string().contains("detectors/no-eval.yaml"),
        "{error}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn source_roots_align_baseline_paths_across_roots() {
    let bundle = bundle(vec![sql_rule(
        "sql.subpackage-no-drop",
        &["migrations/*.sql"],
        &[],
        &[],
    )]);
    let scope = scope(Path::new("/repo"), Path::new("/repo/apps/web"));
    let request = request(
        "/repo",
        "apps/web/migrations/001.sql",
        "DROP TABLE users;\n",
    );

    let items = generate_baseline_with_scope(&bundle, &request, &scope).expect("scoped baseline");
    assert_eq!(items.len(), 1);
    assert!(
        generate_baseline(&bundle, &request)
            .expect("unscoped baseline")
            .is_empty(),
        "the sub-package rule must not freeze a baseline without its source root"
    );

    let mut frozen = request.clone();
    frozen.baseline = items;
    let report = Analyzer
        .analyze_with_scope(&bundle, &frozen, &scope)
        .expect("frozen analyze");
    assert_eq!(report.findings.len(), 1);
    assert_eq!(
        report.findings[0].disposition,
        FindingDisposition::BaselineSuppressed
    );

    let mut absolute = frozen.clone();
    absolute.baseline[0].repository_path = "/repo/apps/web/migrations/001.sql".into();
    let report = Analyzer
        .analyze_with_scope(&bundle, &absolute, &scope)
        .expect("absolute baseline analyze");
    assert_eq!(
        report.findings[0].disposition,
        FindingDisposition::BaselineSuppressed
    );
}

#[test]
fn microcheck_source_roots_intercept_subpackage_rules() {
    let bundle = bundle(vec![sql_rule(
        "sql.subpackage-no-drop",
        &["migrations/*.sql"],
        &[],
        &[],
    )]);
    let scope = scope(Path::new("/repo"), Path::new("/repo/apps/web"));
    let request = microcheck_request(
        "apps/web/migrations/001.sql",
        "DROP TABLE users;",
        TEST_FUNCTIONAL_BUDGET_MS,
    );

    let scoped = FastMicroChecker.check_file_with_scope(&bundle, &request, &scope);
    assert_eq!(scoped.verdict, MicroCheckVerdict::Intercept);
    assert_eq!(scoped.rule_ids, vec!["sql.subpackage-no-drop"]);

    let unscoped = FastMicroChecker.check_file(&bundle, &request);
    assert_eq!(unscoped.verdict, MicroCheckVerdict::Pass);
    assert!(unscoped.rule_ids.is_empty());
}

#[test]
fn microcheck_auto_compiled_is_stamped_outside_the_watchdog_budget() {
    let bundle = bundle(vec![sql_rule("sql.no-drop", &["**/*.sql"], &[], &[])]);
    let request = microcheck_request(
        "apps/web/migrations/001.sql",
        "DROP TABLE users;",
        MICROCHECK_BUDGET_MS,
    );
    let outcome = AutoCompileOutcome {
        auto_compiled: true,
        hydrated_remote_sources: 0,
        duration_ms: 5_000,
    };

    // The Auto-Compile stage already finished before the call, so its latency
    // must not consume the 30ms single-file budget.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let result = FastMicroChecker.check_file_with_outcome(&bundle, &request, &outcome);

    assert!(result.auto_compiled);
    assert_eq!(result.verdict, MicroCheckVerdict::Intercept);
    assert_ne!(result.degraded_reason, Some(DegradedReason::Timeout));
    assert!(
        result.p95_latency_ms.unwrap() < outcome.duration_ms,
        "watchdog latency {:?} must not include the {}ms Auto-Compile stage",
        result.p95_latency_ms,
        outcome.duration_ms
    );

    let idle = FastMicroChecker.check_file_with_outcome(
        &bundle,
        &request,
        &AutoCompileOutcome {
            auto_compiled: false,
            hydrated_remote_sources: 0,
            duration_ms: 0,
        },
    );
    assert!(!idle.auto_compiled);
    assert!(!FastMicroChecker.check_file(&bundle, &request).auto_compiled);

    let encoded = serde_json::to_value(&result).expect("serialize result");
    assert_eq!(encoded["auto_compiled"], serde_json::Value::Bool(true));

    let mut without_flag = encoded.clone();
    without_flag
        .as_object_mut()
        .expect("result object")
        .remove("auto_compiled");
    let decoded: MicroCheckResult =
        serde_json::from_value(without_flag).expect("deserialize result");
    assert!(!decoded.auto_compiled);
}

#[test]
fn microcheck_source_roots_accept_repository_relative_and_absolute_paths() {
    let bundle = bundle(vec![sql_rule(
        "sql.subpackage-no-drop",
        &["migrations/*.sql"],
        &[],
        &[],
    )]);
    let scope = scope(Path::new("/repo"), Path::new("/repo/apps/web"));

    let active_root_relative = microcheck_request(
        "migrations/001.sql",
        "DROP TABLE users;",
        TEST_FUNCTIONAL_BUDGET_MS,
    );
    let scoped = FastMicroChecker.check_file_with_scope(&bundle, &active_root_relative, &scope);
    assert_eq!(scoped.verdict, MicroCheckVerdict::Intercept);

    let mut absolute = active_root_relative.clone();
    absolute.file_path = PathBuf::from("/repo/apps/web/migrations/001.sql")
        .display()
        .to_string();
    let scoped = FastMicroChecker.check_file_with_scope(&bundle, &absolute, &scope);
    assert_eq!(scoped.verdict, MicroCheckVerdict::Intercept);
}
