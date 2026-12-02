use sker_analyzer::microcheck::FastMicroChecker;
use sker_schema::{
    BundleMetadata, ConsultMetadata, EntryScope, Language, Lifecycle, LifecycleKind,
    MicroCheckRequest, MicroCheckVerdict, MicroChecker, RuleBundle, RuleEntry, RuleSeverity,
    RuleSignal, RuleTrack, compute_bundle_sha256,
};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn resident_bundle() -> RuleBundle {
    let rule = RuleEntry {
        schema_version: "sker.entry/v1".into(),
        rule_id: "sql.no-drop-table".into(),
        version: "1.0.0".into(),
        title: "Forbid DROP TABLE".into(),
        domain: "sql.safety".into(),
        description: "Destructive table drops require review".into(),
        rationale: None,
        severity: RuleSeverity::Block,
        track: RuleTrack::Deterministic,
        scope: EntryScope {
            include_paths: vec!["**/*.sql".into()],
            exclude_paths: vec![],
        },
        signals: vec![RuleSignal {
            signal_id: "drop".into(),
            languages: vec![Language::Sql],
            description: "DROP TABLE statement".into(),
            pattern: "DROP TABLE".into(),
            engine: None,
            detector: None,
        }],
        detector: None,
        detector_content: None,
        exemptions: vec![],
        overrides: vec![],
        fixtures: vec![],
        compliant_alternatives: Some(vec!["Use a reviewed migration".into()]),
        lifecycle: Lifecycle {
            kind: LifecycleKind::Ordinary,
            cooldown_hours: Some(24),
            hotfix_expires_at: None,
            review_by: None,
        },
        consult: ConsultMetadata {
            synonyms: vec!["destructive migration".into()],
            keywords: vec!["drop table".into()],
        },
        tags: vec!["sql".into()],
    };
    let rules = vec![rule];
    let sources = vec![];
    let bundle_sha256 = compute_bundle_sha256(&sources, &rules).unwrap();
    RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: bundle_sha256.clone(),
        bundle_sha256,
        sources,
        rules,
        metadata: BundleMetadata {
            created_at: "1970-01-01T00:00:00Z".parse().unwrap(),
            compiler_version: env!("CARGO_PKG_VERSION").into(),
        },
    }
}

fn main() {
    println!("=== PostToolUse Single-File Microcheck Benchmark ===");
    println!(
        "Environment: OS={}, Arch={}, Target={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::var("TARGET").unwrap_or_else(|_| "host".into())
    );
    let bundle = resident_bundle();
    let mut content = String::from("BEGIN;\n");
    for line in 1..=200 {
        content.push_str(&format!("-- reviewed statement {line}\nSELECT {line};\n"));
    }
    content.push_str("DROP TABLE users;\nCOMMIT;\n");
    let request = MicroCheckRequest {
        tool_name: "write_file".into(),
        file_path: "migrations/001.sql".into(),
        content: Some(content),
        repo_root: None,
        budget_ms: None,
    };
    let checker = FastMicroChecker;

    for _ in 0..50 {
        let result = checker.check_file(black_box(&bundle), black_box(&request));
        assert_eq!(result.verdict, MicroCheckVerdict::Intercept);
        assert_eq!(result.rule_ids, vec!["sql.no-drop-table"]);
    }

    let sample_count = 1000usize;
    let mut timings = Vec::with_capacity(sample_count);
    for _ in 0..sample_count {
        let start = Instant::now();
        let result = checker.check_file(black_box(&bundle), black_box(&request));
        let elapsed = start.elapsed();
        assert_eq!(result.verdict, MicroCheckVerdict::Intercept);
        assert_eq!(result.rule_ids, vec!["sql.no-drop-table"]);
        timings.push(elapsed);
    }
    timings.sort();

    let percentile = |numerator: usize, denominator: usize| {
        timings[(sample_count - 1) * numerator / denominator]
    };
    let min = timings[0];
    let p50 = percentile(50, 100);
    let p90 = percentile(90, 100);
    let p95 = percentile(95, 100);
    let p99 = percentile(99, 100);
    let max = timings[sample_count - 1];
    let mean = timings.iter().sum::<Duration>() / sample_count as u32;

    println!(
        "Warm-up: 50; Samples: {sample_count}; Rules: 1; File bytes: {}",
        request.content.as_ref().unwrap().len()
    );
    println!("Min: {:.3?}", min);
    println!("Mean: {:.3?}", mean);
    println!("p50: {:.3?}", p50);
    println!("p90: {:.3?}", p90);
    println!("p95: {:.3?}", p95);
    println!("p99: {:.3?}", p99);
    println!("Max: {:.3?}", max);
    let budget = Duration::from_millis(30);
    assert!(p95 <= budget, "PostToolUse p95 {p95:?} exceeded 30ms");
    println!("RESULT: PASS (p95 = {:.3?} <= 30ms)", p95);
}
