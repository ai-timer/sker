pub mod runner;

use sker_schema::{
    AutoCompileOutcome, MicroCheckRequest, MicroCheckResult, MicroChecker, MonorepoScope,
    RuleBundle,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct FastMicroChecker;

impl FastMicroChecker {
    /// Runs the single-file check against the roots of a Monorepo scope.
    pub fn check_file_with_scope(
        &self,
        bundle: &RuleBundle,
        request: &MicroCheckRequest,
        scope: &MonorepoScope,
    ) -> MicroCheckResult {
        runner::run_microcheck_with_scope(bundle, request, scope)
    }

    /// Runs the single-file check and stamps the outcome of an Auto-Compile
    /// stage that already finished before this call. The 30ms watchdog budget
    /// starts inside the runner, so Auto-Compile latency never degrades the
    /// result to `DegradedReason::Timeout`.
    pub fn check_file_with_outcome(
        &self,
        bundle: &RuleBundle,
        request: &MicroCheckRequest,
        outcome: &AutoCompileOutcome,
    ) -> MicroCheckResult {
        let mut result = runner::run_microcheck(bundle, request);
        result.auto_compiled = outcome.auto_compiled;
        result
    }
}

impl MicroChecker for FastMicroChecker {
    fn check_file(&self, bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult {
        runner::run_microcheck(bundle, request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{
        EntryScope, Lifecycle, LifecycleKind, MicroCheckVerdict, RuleEntry, RuleSeverity,
        RuleSignal, RuleTrack,
    };

    const TEST_FUNCTIONAL_BUDGET_MS: u64 = 5_000;

    fn microcheck_request(file_path: &str, content: &str) -> MicroCheckRequest {
        MicroCheckRequest {
            tool_name: "write_file".into(),
            file_path: file_path.into(),
            content: Some(content.into()),
            repo_root: None,
            budget_ms: Some(TEST_FUNCTIONAL_BUDGET_MS),
        }
    }

    #[test]
    fn test_microcheck_intercepts_deterministic_block() {
        let checker = FastMicroChecker;
        let rule = RuleEntry {
            schema_version: "sker.entry/v1".into(),
            rule_id: "sql.no-drop".into(),
            version: "1.0.0".into(),
            title: "Forbid DROP TABLE".into(),
            domain: "sql.safety".into(),
            description: "DROP TABLE is forbidden".into(),
            rationale: None,
            severity: RuleSeverity::Block,
            track: RuleTrack::Deterministic,
            scope: EntryScope {
                include_paths: vec!["**/*.sql".into()],
                exclude_paths: vec![],
            },
            signals: vec![RuleSignal {
                signal_id: "drop".into(),
                languages: vec![sker_schema::Language::Sql],
                description: "drop statement".into(),
                pattern: "DROP TABLE".into(),
                detector: None,
                engine: Some(sker_schema::ParserEngine::Sqlparser),
            }],
            detector: None,

            detector_content: None,
            exemptions: vec![],
            overrides: vec![],
            fixtures: vec![],
            compliant_alternatives: Some(vec!["Use soft delete or migration scripts".into()]),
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
        };

        let bundle = RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules: vec![rule],
            metadata: sker_schema::BundleMetadata {
                created_at: "2026-11-24T20:00:00Z".parse().unwrap(),
                compiler_version: "0.2.0".into(),
            },
        };

        let req = microcheck_request("migrations/001.sql", "DROP TABLE users;");

        let res = checker.check_file(&bundle, &req);
        assert_eq!(res.verdict, MicroCheckVerdict::Intercept);
        assert_eq!(res.rule_ids, vec!["sql.no-drop"]);
        assert_eq!(
            res.alternatives,
            vec!["Use soft delete or migration scripts"]
        );

        // Safe query passes
        let safe_req = microcheck_request("migrations/001.sql", "SELECT id FROM users LIMIT 10;");
        let safe_res = checker.check_file(&bundle, &safe_req);
        assert_eq!(safe_res.verdict, MicroCheckVerdict::Pass);
        assert!(safe_res.rule_ids.is_empty());
    }
}
