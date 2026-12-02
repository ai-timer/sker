use sker_analyzer::Analyzer;
use sker_analyzer::capture::RuleCapturer;
use sker_analyzer::microcheck::FastMicroChecker;
use sker_schema::{
    AnalysisRequest, BundleMetadata, CaptureEngine, CaptureExpected, CaptureInput, CaptureStatus,
    CheckStatus, DegradedReason, DiffAnalyzer, DiffEntry, DiffStatus, EntryFixture, EntryScope,
    FixturePolarity, FixtureTrigger, Language, Lifecycle, LifecycleKind, MicroCheckRequest,
    MicroCheckVerdict, MicroChecker, ParserEngine, RuleBundle, RuleEntry, RuleSeverity, RuleSignal,
    RuleTrack, compute_bundle_sha256,
};

fn create_rule(
    rule_id: &str,
    lang: Language,
    engine: ParserEngine,
    include_path: &str,
    pattern: &str,
) -> RuleEntry {
    RuleEntry {
        schema_version: "sker.entry/v1".into(),
        rule_id: rule_id.into(),
        version: "1.0.0".into(),
        title: format!("Rule {rule_id}"),
        domain: "safety.testing".into(),
        description: format!("Description for {rule_id}"),
        rationale: None,
        severity: RuleSeverity::Block,
        track: RuleTrack::Deterministic,
        scope: EntryScope {
            include_paths: vec![include_path.into()],
            exclude_paths: vec![],
        },
        signals: vec![RuleSignal {
            signal_id: "sig_1".into(),
            languages: vec![lang],
            description: "signal 1".into(),
            pattern: pattern.into(),
            detector: None,
            engine: Some(engine),
        }],
        detector: None,

        detector_content: None,
        exemptions: vec![],
        overrides: vec![],
        fixtures: vec![
            EntryFixture {
                fixture_id: "pos".into(),
                polarity: FixturePolarity::Positive,
                path: "pos.test".into(),
                expected: FixtureTrigger::Trigger,
            },
            EntryFixture {
                fixture_id: "neg".into(),
                polarity: FixturePolarity::Negative,
                path: "neg.test".into(),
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
        consult: sker_schema::ConsultMetadata {
            synonyms: vec![],
            keywords: vec![],
        },
        tags: vec![],
    }
}

fn create_bundle(rules: Vec<RuleEntry>) -> RuleBundle {
    let sources = vec![];
    let digest = compute_bundle_sha256(&sources, &rules).unwrap();
    RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: digest.clone(),
        bundle_sha256: digest,
        sources,
        rules,
        metadata: BundleMetadata {
            created_at: "2026-11-24T20:00:00Z".parse().unwrap(),
            compiler_version: "0.2.0".into(),
        },
    }
}

fn create_analysis_req(path: &str, content: &str) -> AnalysisRequest {
    let line_count = content.matches('\n').count() as u32 + 1;
    let added_lines: Vec<u32> = (1..=line_count).collect();
    let diff = DiffEntry {
        path: path.into(),
        status: DiffStatus::Added,
        old_mode: None,
        new_mode: None,
        old_blob: vec![],
        new_blob: content.as_bytes().to_vec(),
        added_lines,
        modified_lines: vec![],
    };
    AnalysisRequest {
        repository_root: ".".into(),
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![diff],
        baseline: vec![],
        now: "2026-11-24T20:00:00Z".parse().unwrap(),
    }
}

#[test]
fn test_regression_four_languages_matching() {
    let analyzer = Analyzer;

    // 1. SQL
    let sql_rule = create_rule(
        "sql.forbid-drop",
        Language::Sql,
        ParserEngine::Sqlparser,
        "**/*.sql",
        "DROP TABLE",
    );
    let sql_bundle = create_bundle(vec![sql_rule]);
    let sql_req = create_analysis_req("db/migrate.sql", "DROP TABLE users;\n");
    let sql_report = analyzer
        .analyze(&sql_bundle, &sql_req)
        .expect("sql analyze");
    assert_eq!(sql_report.status, CheckStatus::Blocked);
    assert_eq!(sql_report.findings.len(), 1);
    assert_eq!(sql_report.findings[0].rule_id, "sql.forbid-drop");

    // 2. Dockerfile
    let df_rule = create_rule(
        "docker.no-latest",
        Language::Dockerfile,
        ParserEngine::DockerfileParser,
        "**/Dockerfile*",
        "latest tag forbidden",
    );
    let df_bundle = create_bundle(vec![df_rule]);
    let df_req = create_analysis_req("deploy/Dockerfile", "FROM node:latest\nUSER app\n");
    let df_report = analyzer.analyze(&df_bundle, &df_req).expect("df analyze");
    assert_eq!(df_report.status, CheckStatus::Blocked);
    assert_eq!(df_report.findings[0].rule_id, "docker.no-latest");

    // 3. HCL (Terraform)
    let hcl_rule = create_rule(
        "hcl.no-open-sg",
        Language::Hcl,
        ParserEngine::AstGrep,
        "**/*.tf",
        "cidr_blocks = [\"0.0.0.0/0\"]",
    );
    let hcl_bundle = create_bundle(vec![hcl_rule]);
    let hcl_req = create_analysis_req(
        "infra/security.tf",
        "resource \"aws_security_group\" \"allow\" {\n  cidr_blocks = [\"0.0.0.0/0\"]\n}\n",
    );
    let hcl_report = analyzer
        .analyze(&hcl_bundle, &hcl_req)
        .expect("hcl analyze");
    assert_eq!(hcl_report.status, CheckStatus::Blocked);
    assert_eq!(hcl_report.findings[0].rule_id, "hcl.no-open-sg");

    // 4. Java
    let java_rule = create_rule(
        "java.no-object-input-stream",
        Language::Java,
        ParserEngine::AstGrep,
        "**/*.java",
        "new ObjectInputStream($$$ARGS)",
    );
    let java_bundle = create_bundle(vec![java_rule]);
    let java_req = create_analysis_req(
        "src/Vulnerable.java",
        "class Vulnerable { void f(byte[] d) { new ObjectInputStream(d); } }\n",
    );
    let java_report = analyzer
        .analyze(&java_bundle, &java_req)
        .expect("java analyze");
    assert_eq!(java_report.status, CheckStatus::Blocked);
    assert_eq!(
        java_report.findings[0].rule_id,
        "java.no-object-input-stream"
    );
}

#[test]
fn test_regression_capture_gate() {
    let capturer = RuleCapturer;
    let bundle = create_bundle(vec![]);

    // Positive case: Deterministic SQL snippet
    let input = CaptureInput {
        language: Language::Sql,
        intent: "prevent dropping customer tables".into(),
        snippet: "DROP TABLE customers;".into(),
        expected: CaptureExpected::Forbid,
        domain: Some("sql.protection".into()),
        title: Some("Forbid drop table".into()),
        synonyms: None,
    };
    let report = capturer
        .capture_preview(&bundle, &input)
        .expect("capture preview");
    assert_eq!(report.status, CaptureStatus::PreviewOnly);
    assert!(report.entry.is_some());
    assert!(report.fixture_results.iter().all(|f| f.passed));

    // Negative case: Non-deterministic natural language
    let bad_input = CaptureInput {
        language: Language::Go,
        intent: "write good code".into(),
        snippet: "please write good code always".into(),
        expected: CaptureExpected::Forbid,
        domain: None,
        title: None,
        synonyms: None,
    };
    let bad_report = capturer
        .capture_preview(&bundle, &bad_input)
        .expect("bad report");
    assert_eq!(bad_report.status, CaptureStatus::NotDeterministic);
    assert!(bad_report.entry.is_none());

    // Proposal persistence check
    let temp_dir = std::env::temp_dir().join(format!("sker-capture-reg-{}", std::process::id()));
    let capture_report = capturer
        .capture(&bundle, &input, &temp_dir)
        .expect("capture write");
    assert_eq!(capture_report.status, CaptureStatus::PendingCreated);
    assert!(capture_report.entry.is_some());
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_regression_microcheck_guarantees() {
    let checker = FastMicroChecker;
    let sql_rule = create_rule(
        "sql.no-drop",
        Language::Sql,
        ParserEngine::Sqlparser,
        "**/*.sql",
        "DROP TABLE",
    );
    let bundle = create_bundle(vec![sql_rule]);

    // 1. Readonly tool exemption -> Pass
    let read_req = MicroCheckRequest {
        tool_name: "read_file".into(),
        file_path: "db/init.sql".into(),
        content: Some("DROP TABLE users;".into()),
        repo_root: None,
        budget_ms: None,
    };
    let read_res = checker.check_file(&bundle, &read_req);
    assert_eq!(read_res.verdict, MicroCheckVerdict::Pass);
    assert!(read_res.rule_ids.is_empty());

    // 2. Sker tool exemption -> Pass
    let sker_req = MicroCheckRequest {
        tool_name: "sker_consult".into(),
        file_path: "db/init.sql".into(),
        content: Some("DROP TABLE users;".into()),
        repo_root: None,
        budget_ms: None,
    };
    let sker_res = checker.check_file(&bundle, &sker_req);
    assert_eq!(sker_res.verdict, MicroCheckVerdict::Pass);

    // 3. Binary file -> Degraded(Binary)
    let bin_req = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "db/init.sql".into(),
        content: Some("SELECT \0 BINARY".into()),
        repo_root: None,
        budget_ms: None,
    };
    let bin_res = checker.check_file(&bundle, &bin_req);
    assert_eq!(bin_res.verdict, MicroCheckVerdict::Degraded);
    assert_eq!(
        bin_res.degraded_reason,
        Some(sker_schema::DegradedReason::Binary)
    );

    // 4. Deterministic violation -> Intercept
    let write_req = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "db/init.sql".into(),
        content: Some("DROP TABLE users;".into()),
        repo_root: None,
        budget_ms: None,
    };
    let write_res = checker.check_file(&bundle, &write_req);
    assert_eq!(write_res.verdict, MicroCheckVerdict::Intercept);
    assert_eq!(write_res.rule_ids, vec!["sql.no-drop"]);
    assert!(write_res.p95_latency_ms.is_some());
    assert!(write_res.p95_latency_ms.unwrap() <= 30);

    // 5. Clean write -> Pass
    let clean_req = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "db/init.sql".into(),
        content: Some("SELECT * FROM users LIMIT 10;".into()),
        repo_root: None,
        budget_ms: None,
    };
    let clean_res = checker.check_file(&bundle, &clean_req);
    assert_eq!(clean_res.verdict, MicroCheckVerdict::Pass);

    // 6. Oversize degradation -> Degraded(Oversize)
    let huge_content = "SELECT 1;\n".repeat(60000); // > 512KB
    let oversize_req = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "db/large.sql".into(),
        content: Some(huge_content),
        repo_root: None,
        budget_ms: None,
    };
    let oversize_res = checker.check_file(&bundle, &oversize_req);
    assert_eq!(oversize_res.verdict, MicroCheckVerdict::Degraded);
    assert_eq!(oversize_res.degraded_reason, Some(DegradedReason::Oversize));

    // 7. Semantic signal does NOT intercept: Principle III
    let mut semantic_rule = create_rule(
        "semantic.style-check",
        Language::Sql,
        ParserEngine::Sqlparser,
        "**/*.sql",
        "SELECT",
    );
    semantic_rule.track = RuleTrack::Semantic;
    let semantic_bundle = create_bundle(vec![semantic_rule]);
    let sem_req = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "db/query.sql".into(),
        content: Some("SELECT * FROM users LIMIT 10;".into()),
        repo_root: None,
        budget_ms: None,
    };
    let sem_res = checker.check_file(&semantic_bundle, &sem_req);
    assert_eq!(sem_res.verdict, MicroCheckVerdict::Pass);
    assert!(sem_res.rule_ids.is_empty());
}
