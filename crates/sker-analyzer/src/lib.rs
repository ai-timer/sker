//! Incremental, offline analysis of repository changes.

mod baseline;
pub mod capture;
mod credential_verify;
mod diff;
pub mod lang;
pub mod microcheck;
mod replay;
mod rules;
mod sarif;
mod scope;
mod signals;

use sker_schema::{
    AnalysisError, AnalysisRequest, CaptureEngine, CaptureError, CaptureInput, CaptureReport,
    CheckReport, CheckStatus, DiffAnalyzer, MicroCheckRequest, MicroCheckResult, MicroChecker,
    MonorepoScope, RuleBundle,
};

use crate::scope::ScopeBasis;

#[derive(Debug, Default, Clone, Copy)]
pub struct Analyzer;

impl Analyzer {
    /// Analyzes against the rule roots discovered for a Monorepo workspace so a
    /// subdirectory invocation matches files identically to a `--repo` run.
    pub fn analyze_with_scope(
        &self,
        bundle: &RuleBundle,
        request: &AnalysisRequest,
        scope: &MonorepoScope,
    ) -> Result<CheckReport, AnalysisError> {
        analyze_report(
            bundle,
            request,
            &ScopeBasis::from_scope(scope, &request.repository_root),
        )
    }
}

impl DiffAnalyzer for Analyzer {
    fn analyze(
        &self,
        bundle: &RuleBundle,
        request: &AnalysisRequest,
    ) -> Result<CheckReport, AnalysisError> {
        analyze_report(
            bundle,
            request,
            &ScopeBasis::from_repository_root(&request.repository_root),
        )
    }
}

fn analyze_report(
    bundle: &RuleBundle,
    request: &AnalysisRequest,
    basis: &ScopeBasis,
) -> Result<CheckReport, AnalysisError> {
    bundle
        .validate()
        .map_err(|e| AnalysisError::RuleEvaluation {
            rule_id: "<bundle>".into(),
            detail: e.to_string(),
        })?;
    let mut report = rules::analyze_with_basis(bundle, request, basis, None)?;
    report.bundle_sha256 = bundle.bundle_sha256.clone();
    report.diff_tree_hash = sker_schema::compute_diff_tree_hash(&request.diff);
    report.status = if !report.analysis.complete {
        CheckStatus::Incomplete
    } else if report
        .findings
        .iter()
        .any(|f| f.disposition == sker_schema::FindingDisposition::Blocked)
    {
        CheckStatus::Blocked
    } else {
        CheckStatus::Passed
    };
    Ok(report)
}

impl CaptureEngine for Analyzer {
    fn capture(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
        repo_root: &std::path::Path,
    ) -> Result<CaptureReport, CaptureError> {
        capture::RuleCapturer.capture(bundle, input, repo_root)
    }

    fn capture_preview(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError> {
        capture::RuleCapturer.capture_preview(bundle, input)
    }
}

impl MicroChecker for Analyzer {
    fn check_file(&self, bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult {
        microcheck::FastMicroChecker.check_file(bundle, request)
    }
}

pub use capture::RuleCapturer;
pub use credential_verify::{CredentialError, verify_credential, verify_credential_with_context};
pub use diff::{
    DiffResult, compute_diff, extract_diff, get_blob_at_rev, get_tracked_files,
    get_workspace_changed_files, is_sker_internal_path, list_commits_in_range,
};
pub use microcheck::FastMicroChecker;
pub use replay::{ReplayCommit, replay};
pub use rules::{generate_baseline, generate_baseline_with_scope};
pub use sarif::{SARIF_VERSION, sarif_document};

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::*;

    fn rule(track: RuleTrack, paths: Vec<String>, exemptions: Vec<Exemption>) -> RuleEntry {
        RuleEntry {
            schema_version: "sker.entry/v1".into(),
            rule_id: if track == RuleTrack::Deterministic {
                "go.no-log"
            } else {
                "semantic.signal"
            }
            .into(),
            version: "1".into(),
            title: "avoid logging".into(),
            domain: "logging".into(),
            description: "avoid logging secrets".into(),
            rationale: None,
            severity: RuleSeverity::Block,
            track,
            scope: EntryScope {
                include_paths: paths,
                exclude_paths: vec![],
            },
            signals: vec![RuleSignal {
                signal_id: "log".into(),
                languages: vec![Language::Go],
                description: "log call".into(),
                pattern: "fmt.Printf($FMT, $$$ARGS)".into(),
                engine: None,
                detector: None,
            }],
            detector: None,

            detector_content: None,
            exemptions,
            overrides: vec![],
            fixtures: vec![
                EntryFixture {
                    fixture_id: "positive".into(),
                    polarity: FixturePolarity::Positive,
                    path: "positive.go".into(),
                    expected: FixtureTrigger::Trigger,
                },
                EntryFixture {
                    fixture_id: "negative".into(),
                    polarity: FixturePolarity::Negative,
                    path: "negative.go".into(),
                    expected: FixtureTrigger::NoTrigger,
                },
            ],
            compliant_alternatives: Some(vec!["Use a redacted structured logger".into()]),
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
    fn bundle(rules: Vec<RuleEntry>) -> RuleBundle {
        let sources = vec![];
        let digest = compute_bundle_sha256(&sources, &rules).unwrap();
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: digest.clone(),
            bundle_sha256: digest,
            sources,
            rules,
            metadata: BundleMetadata {
                created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        }
    }
    fn request(path: &str, code: &str, line: u32) -> AnalysisRequest {
        AnalysisRequest {
            repository_root: ".".into(),
            base_revision: "base".into(),
            head_revision: "head".into(),
            diff: vec![DiffEntry {
                path: path.into(),
                status: DiffStatus::Modified,
                old_mode: Some(0o100644),
                new_mode: Some(0o100644),
                old_blob: vec![],
                new_blob: code.as_bytes().to_vec(),
                added_lines: vec![line],
                modified_lines: vec![],
            }],
            baseline: vec![],
            now: "2026-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn deterministic_findings_require_added_or_modified_lines_and_exact_scopes() {
        let b = bundle(vec![rule(
            RuleTrack::Deterministic,
            vec!["services/payments/*.go".into()],
            vec![],
        )]);
        assert_eq!(
            Analyzer
                .analyze(
                    &b,
                    &request(
                        "services/other/main.go",
                        "package main\nfunc f(){ fmt.Printf(\"secret %s\", \"x\") }",
                        2
                    )
                )
                .unwrap()
                .findings
                .len(),
            0
        );
        let report = Analyzer
            .analyze(
                &b,
                &request(
                    "services/payments/main.go",
                    "package main\nfunc f(){ fmt.Printf(\"secret %s\", \"x\") }",
                    2,
                ),
            )
            .unwrap();
        assert_eq!(report.findings.len(), 1);
        assert!(!report.findings[0].alternatives.is_empty());
        assert_eq!(
            Analyzer
                .analyze(
                    &b,
                    &request(
                        "services/payments/main.go",
                        "package main\nfunc f(){ fmt.Printf(\"secret %s\", \"x\") }",
                        1
                    )
                )
                .unwrap()
                .findings
                .len(),
            0
        );
    }
    #[test]
    fn exemptions_and_baseline_are_stable_when_lines_move() {
        let exempt = Exemption {
            exemption_id: "tests".into(),
            paths: vec!["**/*_test.go".into()],
            reason: "tests".into(),
            expires_at: "2099-01-01T00:00:00Z".parse().unwrap(),
            approved_by: "owner".into(),
        };
        let b = bundle(vec![rule(
            RuleTrack::Deterministic,
            vec!["**/*.go".into()],
            vec![exempt],
        )]);
        assert_eq!(
            Analyzer
                .analyze(
                    &b,
                    &request(
                        "pkg/foo_test.go",
                        "package pkg\nfunc f(){ fmt.Printf(\"x %s\", \"y\") }",
                        2
                    )
                )
                .unwrap()
                .findings
                .len(),
            0
        );
        let mut req = request(
            "pkg/main.go",
            "package pkg\n\n\nfunc f(){ fmt.Printf(\"x %s\", \"y\") }",
            4,
        );
        req.baseline.push(BaselineItem {
            repository_path: "pkg/main.go".into(),
            rule_id: "go.no-log".into(),
            syntax_anchor: Some("call_expression".into()),
            symbol: Some("log.Printf".into()),
            normalized_fragment: "avoid logging".into(),
            line_hint: Some(1),
            exception: None,
            audit: vec![],
        });
        let report = Analyzer.analyze(&b, &req).unwrap();
        assert_eq!(
            report.findings[0].disposition,
            FindingDisposition::BaselineSuppressed
        );
    }
    #[test]
    fn semantic_rules_stay_silent_until_declared_signal_matches_increment() {
        let b = bundle(vec![rule(
            RuleTrack::Semantic,
            vec!["**/*.go".into()],
            vec![],
        )]);
        let mut req = request("pkg/main.go", "package pkg\nfunc f(){}", 2);
        assert!(Analyzer.analyze(&b, &req).unwrap().findings.is_empty());
        req.diff[0].new_blob = b"package pkg\nfunc f(){ fmt.Printf(\"x %s\", \"y\") }".to_vec();
        let report = Analyzer.analyze(&b, &req).unwrap();
        assert_eq!(report.findings.len(), 1);
        assert_eq!(
            report.findings[0].disposition,
            FindingDisposition::PendingSemantic
        );
    }
    #[test]
    fn sarif_and_replay_are_structured_and_deterministic() {
        let report = Analyzer
            .analyze(
                &bundle(vec![rule(
                    RuleTrack::Deterministic,
                    vec!["**/*.go".into()],
                    vec![],
                )]),
                &request(
                    "pkg/main.go",
                    "package pkg\nfunc f(){ fmt.Printf(\"x %s\", \"y\") }",
                    2,
                ),
            )
            .unwrap();
        let value = sarif_document(&report);
        assert_eq!(value["version"], "2.1.0");
        assert!(
            !value["runs"][0]["results"][0]["properties"]["alternatives"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let replay = replay(
            &[ReplayCommit {
                revision: "a".into(),
                bundle_sha256: "abc".into(),
                rule_ids: vec!["R".into()],
                complete: true,
            }],
            "a",
            "z",
            "abc",
        );
        assert_eq!(replay.rule_stats[0].trigger_count, 1);
    }
    #[test]
    fn verifier_rejects_tampered_blake3_credential() {
        let bundle_hash = "b".repeat(64);
        let diff_hash = "c".repeat(64);
        let mut c = AgentCredential {
            schema_version: "sker.credential/v1".into(),
            bundle_sha256: HashDigest::new(bundle_hash.clone()).unwrap(),
            diff_tree_hash: HashDigest::new(diff_hash.clone()).unwrap(),
            consult_trace: vec![],
            semantic_verdicts: vec![],
            issuer: CredentialIssuer::LocalCli,
            created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            credential_blake3: HashDigest::new("0".repeat(64)).unwrap(),
        };
        c.credential_blake3 = HashDigest::new(credential_blake3(&c).unwrap()).unwrap();
        assert!(verify_credential(&c, &bundle_hash, &diff_hash, &[]).is_ok());
        c.bundle_sha256 = HashDigest::new("d".repeat(64)).unwrap();
        assert!(verify_credential(&c, &bundle_hash, &diff_hash, &[]).is_err());
    }
    #[test]
    fn gix_reads_added_and_modified_lines_from_temporary_repository() {
        use std::{
            fs,
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "sker-analyzer-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "user.name", "Analyzer Test"]);
        git(&["config", "core.attributesfile", ""]);
        fs::write(root.join("sample.go"), "package sample\nfunc old() {}\n").unwrap();
        git(&["add", "sample.go"]);
        git(&["commit", "-qm", "base"]);
        let base = String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();
        fs::write(
            root.join("sample.go"),
            "package sample\nfunc changed() {}\nfunc added() {}\n",
        )
        .unwrap();
        git(&["add", "sample.go"]);
        git(&["commit", "-qm", "head"]);
        let head = String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();
        let diff = extract_diff(root.to_str().unwrap(), &base, &head).unwrap();
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].path, "sample.go");
        assert!(!diff[0].added_lines.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gix_workspace_diff_preserves_net_changes_and_exposes_repository_apis() {
        use std::{
            fs,
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "sker-analyzer-worktree-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "user.name", "Analyzer Test"]);
        git(&["config", "core.attributesfile", ""]);
        fs::write(root.join("tracked.txt"), "base\n").unwrap();
        fs::write(root.join("renamed.txt"), "rename me\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        fs::write(root.join("tracked.txt"), "head\n").unwrap();
        git(&["add", "tracked.txt"]);
        git(&["commit", "-qm", "head"]);
        let head = git(&["rev-parse", "HEAD"]);

        assert_eq!(
            get_tracked_files(root.to_str().unwrap()).unwrap(),
            vec!["renamed.txt".to_string(), "tracked.txt".to_string()]
        );
        assert_eq!(
            get_blob_at_rev(root.to_str().unwrap(), &base, "tracked.txt")
                .unwrap()
                .unwrap()
                .0,
            b"base\n"
        );
        assert!(get_blob_at_rev(root.to_str().unwrap(), &base, "../escape").is_err());
        assert_eq!(
            list_commits_in_range(root.to_str().unwrap(), &base, &head).unwrap(),
            vec![head.clone()]
        );

        fs::write(root.join("tracked.txt"), "staged\n").unwrap();
        git(&["add", "tracked.txt"]);
        fs::write(root.join("tracked.txt"), "head\n").unwrap();
        assert!(
            compute_diff(root.to_str().unwrap(), None, false)
                .unwrap()
                .entries
                .is_empty()
        );

        git(&["mv", "renamed.txt", "moved.txt"]);
        let diff = compute_diff(root.to_str().unwrap(), None, false).unwrap();
        assert_eq!(
            diff.entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry.status))
                .collect::<Vec<_>>(),
            vec![
                ("moved.txt", DiffStatus::Added),
                ("renamed.txt", DiffStatus::Deleted),
            ]
        );

        fs::write(root.join("untracked.txt"), "").unwrap();
        let diff = compute_diff(root.to_str().unwrap(), None, false).unwrap();
        let untracked = diff
            .entries
            .iter()
            .find(|entry| entry.path == "untracked.txt")
            .unwrap();
        assert_eq!(untracked.status, DiffStatus::Added);
        assert!(untracked.new_blob.is_empty());
        assert_eq!(untracked.new_mode, Some(0o100644));

        fs::remove_file(root.join("tracked.txt")).unwrap();
        let diff = compute_diff(root.to_str().unwrap(), None, false).unwrap();
        assert!(
            diff.entries.iter().any(|entry| {
                entry.path == "tracked.txt" && entry.status == DiffStatus::Deleted
            })
        );
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn worktree_diff_applies_eol_conversion_and_rejects_symlinked_parents() {
        use std::{
            fs,
            os::unix::fs::symlink,
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "sker-analyzer-confined-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let outside = std::env::temp_dir().join(format!(
            "sker-analyzer-outside-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "user.name", "Analyzer Test"]);
        git(&["config", "core.attributesfile", ""]);
        fs::write(root.join(".gitattributes"), "*.txt text\n").unwrap();
        fs::write(root.join("nested/file.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);

        fs::write(root.join("nested/file.txt"), b"one\r\ntwo\r\n").unwrap();
        assert!(
            compute_diff(root.to_str().unwrap(), None, false)
                .unwrap()
                .entries
                .is_empty(),
            "EOL-only worktree change must not produce a diff"
        );

        fs::write(outside.join("file.txt"), "outside\n").unwrap();
        fs::remove_dir_all(root.join("nested")).unwrap();
        symlink(&outside, root.join("nested")).unwrap();
        let diff = compute_diff(root.to_str().unwrap(), None, false).unwrap();
        let deleted = diff
            .entries
            .iter()
            .find(|entry| entry.path == "nested/file.txt")
            .expect("tracked file below symlinked directory must be deleted");
        assert_eq!(deleted.status, DiffStatus::Deleted);
        assert!(deleted.new_blob.is_empty());
        assert!(
            diff.entries
                .iter()
                .all(|entry| entry.new_blob != b"outside\n")
        );
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }
}
