use sker_schema::{
    DegradedReason, MicroCheckRequest, MicroCheckResult, MicroCheckVerdict, MonorepoScope,
    RuleBundle,
};
use std::{
    fs::File,
    io::Read,
    time::{Duration, Instant},
};

use crate::scope::{ResolvedPath, ScopeBasis};

pub const BUDGET_MS: u64 = 30;
pub const MAX_FILE_SIZE_BYTES: usize = 512 * 1024;
const READ_BUFFER_BYTES: usize = 64 * 1024;

/// Returns true if tool is read-only or a sker-internal tool.
pub fn is_exempt_tool(tool_name: &str) -> bool {
    let lower = tool_name.to_lowercase();
    if lower.starts_with("sker_") {
        return true;
    }
    matches!(
        lower.as_str(),
        "read_file"
            | "read"
            | "view"
            | "cat"
            | "search"
            | "grep"
            | "glob"
            | "find"
            | "list_dir"
            | "list_files"
            | "get"
            | "fetch"
            | "consult"
            | "inspect"
    )
}

#[derive(Debug)]
enum InputReadFailure {
    Timeout,
    UnsupportedPath(String),
    Oversize(usize),
}

fn timeout_result(budget: Duration, elapsed: Duration) -> MicroCheckResult {
    MicroCheckResult {
        auto_compiled: false,
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Degraded,
        rule_ids: vec![],
        alternatives: vec![],
        degraded_reason: Some(DegradedReason::Timeout),
        p95_latency_ms: Some(elapsed.as_millis() as u64),
        additional_context: Some(format!(
            "Watchdog timeout exceeded {}ms budget",
            budget.as_millis()
        )),
    }
}

fn input_failure_result(failure: InputReadFailure, elapsed: Duration) -> MicroCheckResult {
    let (reason, context) = match failure {
        InputReadFailure::Timeout => (
            DegradedReason::Timeout,
            "Watchdog timeout exceeded while reading input".to_string(),
        ),
        InputReadFailure::UnsupportedPath(error) => (
            DegradedReason::UnsupportedPath,
            format!("Failed to read file: {error}"),
        ),
        InputReadFailure::Oversize(size) => (
            DegradedReason::Oversize,
            format!("File size {size} bytes exceeds maximum {MAX_FILE_SIZE_BYTES} bytes"),
        ),
    };
    MicroCheckResult {
        auto_compiled: false,
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Degraded,
        rule_ids: vec![],
        alternatives: vec![],
        degraded_reason: Some(reason),
        p95_latency_ms: Some(elapsed.as_millis() as u64),
        additional_context: Some(context),
    }
}

fn read_input_bytes(
    request: &MicroCheckRequest,
    deadline: Instant,
) -> Result<Vec<u8>, InputReadFailure> {
    if let Some(text) = &request.content {
        if text.len() > MAX_FILE_SIZE_BYTES {
            return Err(InputReadFailure::Oversize(text.len()));
        }
        if Instant::now() >= deadline {
            return Err(InputReadFailure::Timeout);
        }
        let bytes = text.as_bytes().to_vec();
        if Instant::now() >= deadline {
            return Err(InputReadFailure::Timeout);
        }
        return Ok(bytes);
    }

    let mut file = File::open(&request.file_path).map_err(|error| {
        InputReadFailure::UnsupportedPath(format!("{}: {error}", request.file_path))
    })?;
    let size = file
        .metadata()
        .map_err(|error| InputReadFailure::UnsupportedPath(error.to_string()))?
        .len();
    if size > MAX_FILE_SIZE_BYTES as u64 {
        return Err(InputReadFailure::Oversize(size as usize));
    }
    if Instant::now() >= deadline {
        return Err(InputReadFailure::Timeout);
    }

    let mut bytes = Vec::with_capacity(size as usize);
    let mut buffer = [0u8; READ_BUFFER_BYTES];
    loop {
        if Instant::now() >= deadline {
            return Err(InputReadFailure::Timeout);
        }
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(InputReadFailure::UnsupportedPath(error.to_string())),
        };
        if bytes.len() + read > MAX_FILE_SIZE_BYTES {
            return Err(InputReadFailure::Oversize(bytes.len() + read));
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    if Instant::now() >= deadline {
        return Err(InputReadFailure::Timeout);
    }
    Ok(bytes)
}

/// Returns `Ok(true)` if any rule in `bundle` scopes `path` without an exemption.
/// Returns `Err(())` if the watchdog deadline is exceeded while evaluating globs.
fn has_scoped_rule(
    bundle: &RuleBundle,
    path: &ResolvedPath,
    deadline: Instant,
) -> Result<bool, ()> {
    for rule in &bundle.rules {
        if Instant::now() >= deadline {
            return Err(());
        }
        if path.scope_matches(&rule.scope) && !path.is_exempt(&rule.exemptions) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn repository_root(request: &MicroCheckRequest) -> String {
    request.repo_root.clone().unwrap_or_else(|| {
        std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".into())
    })
}

/// Executes single-file microcheck with a 30ms watchdog timer and integrity guards.
pub fn run_microcheck(bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult {
    run_microcheck_with_basis(
        bundle,
        request,
        &ScopeBasis::from_repository_root(&repository_root(request)),
    )
}

/// Executes the single-file microcheck against the roots of a Monorepo scope.
pub fn run_microcheck_with_scope(
    bundle: &RuleBundle,
    request: &MicroCheckRequest,
    scope: &MonorepoScope,
) -> MicroCheckResult {
    run_microcheck_with_basis(
        bundle,
        request,
        &ScopeBasis::from_scope(scope, &repository_root(request)),
    )
}

pub(crate) fn run_microcheck_with_basis(
    bundle: &RuleBundle,
    request: &MicroCheckRequest,
    basis: &ScopeBasis,
) -> MicroCheckResult {
    run_microcheck_with_basis_and_budget(bundle, request, basis, budget_of(request))
}

fn budget_of(request: &MicroCheckRequest) -> Duration {
    Duration::from_millis(request.budget_ms.unwrap_or(BUDGET_MS))
}

/// The watchdog budget covers only the work started here: any Auto-Compile
/// stage that ran before this call is already excluded by the entry timestamp.
pub(crate) fn run_microcheck_with_basis_and_budget(
    bundle: &RuleBundle,
    request: &MicroCheckRequest,
    basis: &ScopeBasis,
    budget: Duration,
) -> MicroCheckResult {
    let start = Instant::now();
    let deadline = start + budget;

    // 1. Tool exemption
    if is_exempt_tool(&request.tool_name) {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Pass,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: None,
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some("Tool exempted from microcheck".into()),
        };
    }

    // 2. Time budget check before I/O and parsing
    if start.elapsed() >= budget {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Timeout),
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some(format!(
                "Watchdog timeout exceeded {}ms budget",
                budget.as_millis()
            )),
        };
    }

    // 3. Fast globset pruning before disk I/O or parsing when rules are present
    if !bundle.rules.is_empty() {
        match has_scoped_rule(bundle, &basis.resolve(&request.file_path), deadline) {
            Ok(true) => {}
            Ok(false) => {
                return MicroCheckResult {
                    auto_compiled: false,
                    hook_event_name: "PostToolUse".into(),
                    verdict: MicroCheckVerdict::Pass,
                    rule_ids: vec![],
                    alternatives: vec![],
                    degraded_reason: None,
                    p95_latency_ms: Some(start.elapsed().as_millis() as u64),
                    additional_context: None,
                };
            }
            Err(()) => return timeout_result(budget, start.elapsed()),
        }
    }

    // 4. Resolve file bytes
    let raw_bytes = match read_input_bytes(request, deadline) {
        Ok(bytes) => bytes,
        Err(failure) => return input_failure_result(failure, start.elapsed()),
    };
    if Instant::now() >= deadline {
        return timeout_result(budget, start.elapsed());
    }

    // 5. Oversize guard
    if raw_bytes.len() > MAX_FILE_SIZE_BYTES {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Oversize),
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some(format!(
                "File size {} bytes exceeds maximum {} bytes",
                raw_bytes.len(),
                MAX_FILE_SIZE_BYTES
            )),
        };
    }

    // 6. Binary guard
    let sample = &raw_bytes[..raw_bytes.len().min(8000)];
    if sample.contains(&0) {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Binary),
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some("File contains binary null bytes".into()),
        };
    }

    if bundle.rules.is_empty() {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Pass,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: None,
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: None,
        };
    }

    // 7. Execute incremental analysis
    let text = String::from_utf8_lossy(&raw_bytes).to_string();
    let line_count = text.matches('\n').count() as u32 + 1;
    let added_lines: Vec<u32> = (1..=line_count).collect();
    if Instant::now() >= deadline {
        return timeout_result(budget, start.elapsed());
    }

    let diff = sker_schema::DiffEntry {
        path: request.file_path.clone(),
        status: sker_schema::DiffStatus::Modified,
        old_mode: None,
        new_mode: None,
        old_blob: vec![],
        new_blob: raw_bytes,
        added_lines,
        modified_lines: vec![],
    };

    let repo_root = repository_root(request);

    let req = sker_schema::AnalysisRequest {
        repository_root: repo_root,
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![diff],
        baseline: vec![],
        now: sker_schema::Timestamp::now(),
    };

    if start.elapsed() >= budget {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Timeout),
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some(format!(
                "Microcheck exceeded {}ms budget before analysis",
                budget.as_millis()
            )),
        };
    }

    let report = match crate::rules::analyze_with_basis(bundle, &req, basis, Some(deadline)) {
        Ok(r) => r,
        Err(e) => return analysis_failure_result(&e, budget, start.elapsed()),
    };

    let elapsed_duration = start.elapsed();
    let elapsed = elapsed_duration.as_millis() as u64;
    if elapsed_duration >= budget {
        return MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Timeout),
            p95_latency_ms: Some(elapsed),
            additional_context: Some(format!(
                "Microcheck exceeded {}ms budget (took {}ms)",
                budget.as_millis(),
                elapsed
            )),
        };
    }

    // Separate deterministic BLOCK from warnings / semantic signals
    let mut block_rules = Vec::new();
    let mut alternatives = Vec::new();
    let mut contexts = Vec::new();

    for finding in &report.findings {
        if finding.disposition == sker_schema::FindingDisposition::Blocked {
            if !block_rules.contains(&finding.rule_id) {
                block_rules.push(finding.rule_id.clone());
            }
            for alt in &finding.alternatives {
                if !alternatives.contains(alt) {
                    alternatives.push(alt.clone());
                }
            }
            contexts.push(format!(
                "BLOCK [{}]: {} (lines {}-{})",
                finding.rule_id, finding.message, finding.start_line, finding.end_line
            ));
        } else {
            contexts.push(format!(
                "NOTE [{}]: {} (lines {}-{})",
                finding.rule_id, finding.message, finding.start_line, finding.end_line
            ));
        }
    }

    if !block_rules.is_empty() {
        MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Intercept,
            rule_ids: block_rules,
            alternatives,
            degraded_reason: None,
            p95_latency_ms: Some(elapsed),
            additional_context: Some(contexts.join("\n")),
        }
    } else {
        MicroCheckResult {
            auto_compiled: false,
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Pass,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: None,
            p95_latency_ms: Some(elapsed),
            additional_context: if contexts.is_empty() {
                None
            } else {
                Some(contexts.join("\n"))
            },
        }
    }
}

fn analysis_failure_result(
    error: &sker_schema::AnalysisError,
    budget: Duration,
    elapsed: Duration,
) -> MicroCheckResult {
    let timed_out = crate::rules::is_deadline_exceeded(error);
    MicroCheckResult {
        auto_compiled: false,
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Degraded,
        rule_ids: vec![],
        alternatives: vec![],
        degraded_reason: Some(if timed_out {
            DegradedReason::Timeout
        } else {
            DegradedReason::EngineError
        }),
        p95_latency_ms: Some(elapsed.as_millis() as u64),
        additional_context: Some(if timed_out {
            format!(
                "Microcheck exceeded {}ms budget during analysis",
                budget.as_millis()
            )
        } else {
            format!("Analysis engine failure: {error}")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::AnalysisError;

    const TEST_FUNCTIONAL_BUDGET_MS: u64 = 5_000;

    fn test_request(
        file_path: &str,
        content: Option<String>,
        budget_ms: Option<u64>,
    ) -> MicroCheckRequest {
        MicroCheckRequest {
            tool_name: "write_file".into(),
            file_path: file_path.into(),
            content,
            repo_root: None,
            budget_ms,
        }
    }

    fn test_bundle() -> RuleBundle {
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules: vec![],
            metadata: sker_schema::BundleMetadata {
                created_at: "2026-11-24T20:00:00Z".parse().unwrap(),
                compiler_version: "0.2.0".into(),
            },
        }
    }

    #[test]
    fn test_exempt_tools() {
        assert!(is_exempt_tool("read_file"));
        assert!(is_exempt_tool("view"));
        assert!(is_exempt_tool("sker_consult"));
        assert!(is_exempt_tool("sker_search"));
        assert!(!is_exempt_tool("write_file"));
        assert!(!is_exempt_tool("edit_file"));
    }

    #[test]
    fn test_watchdog_timeout_degradation() {
        let bundle = test_bundle();
        let req = MicroCheckRequest {
            tool_name: "write_file".into(),
            file_path: "src/main.rs".into(),
            content: Some("fn main() {}".into()),
            repo_root: None,
            budget_ms: None,
        };
        let result = run_microcheck_with_basis_and_budget(
            &bundle,
            &req,
            &ScopeBasis::from_repository_root(&repository_root(&req)),
            Duration::ZERO,
        );
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Timeout));
    }

    #[test]
    fn test_analysis_deadline_error_degrades_as_timeout() {
        let timeout = AnalysisError::RuleEvaluation {
            rule_id: "test.rule".into(),
            detail: crate::rules::DEADLINE_EXCEEDED_DETAIL.into(),
        };
        let result = analysis_failure_result(
            &timeout,
            Duration::from_millis(BUDGET_MS),
            Duration::from_millis(BUDGET_MS + 1),
        );

        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Timeout));
        assert!(
            result
                .additional_context
                .as_deref()
                .is_some_and(|context| context.contains("during analysis"))
        );

        let engine_error = AnalysisError::RuleEvaluation {
            rule_id: "test.rule".into(),
            detail: "matcher compilation failed".into(),
        };
        let result = analysis_failure_result(
            &engine_error,
            Duration::from_millis(BUDGET_MS),
            Duration::from_millis(1),
        );
        assert_eq!(result.degraded_reason, Some(DegradedReason::EngineError));
    }

    #[test]
    fn test_binary_file_degradation() {
        let bundle = test_bundle();
        let req = test_request(
            "test.bin",
            Some("hello\0world".into()),
            Some(TEST_FUNCTIONAL_BUDGET_MS),
        );
        let result = run_microcheck(&bundle, &req);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Binary));
    }

    #[test]
    fn test_file_input_is_bounded_before_allocation_and_read_honors_deadline() {
        let root = std::env::temp_dir().join(format!(
            "sker-microcheck-bounds-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("input.bin");
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.set_len((MAX_FILE_SIZE_BYTES + 1) as u64).unwrap();
        drop(file);

        let request = test_request(
            &path.display().to_string(),
            None,
            Some(TEST_FUNCTIONAL_BUDGET_MS),
        );
        let result = run_microcheck(&test_bundle(), &request);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Oversize));

        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_FILE_SIZE_BYTES as u64)
            .unwrap();
        let timeout = read_input_bytes(&request, Instant::now()).unwrap_err();
        assert!(matches!(timeout, InputReadFailure::Timeout));

        let bytes = read_input_bytes(&request, Instant::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(bytes.len(), MAX_FILE_SIZE_BYTES);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn test_oversize_file_degradation() {
        let bundle = test_bundle();
        let big_content = "a".repeat(MAX_FILE_SIZE_BYTES + 100);
        let req = test_request(
            "large.txt",
            Some(big_content),
            Some(TEST_FUNCTIONAL_BUDGET_MS),
        );
        let result = run_microcheck(&bundle, &req);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Oversize));
    }

    #[test]
    fn test_unscoped_file_prunes_before_disk_io() {
        let mut bundle = test_bundle();
        bundle.rules.push(sker_schema::RuleEntry {
            schema_version: "sker.entry/v1".into(),
            rule_id: "sql.no-drop".into(),
            version: "1.0.0".into(),
            title: "Forbid DROP TABLE".into(),
            domain: "sql.safety".into(),
            description: "DROP TABLE is forbidden".into(),
            rationale: None,
            severity: sker_schema::RuleSeverity::Block,
            track: sker_schema::RuleTrack::Deterministic,
            scope: sker_schema::EntryScope {
                include_paths: vec!["**/*.sql".into()],
                exclude_paths: vec![],
            },
            signals: vec![sker_schema::RuleSignal {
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
            compliant_alternatives: Some(vec!["Use migrations".into()]),
            lifecycle: sker_schema::Lifecycle {
                kind: sker_schema::LifecycleKind::Ordinary,
                cooldown_hours: Some(24),
                hotfix_expires_at: None,
                review_by: None,
            },
            consult: sker_schema::ConsultMetadata {
                synonyms: vec![],
                keywords: vec![],
            },
            tags: vec![],
        });

        let req = test_request(
            "nonexistent/README.md",
            None,
            Some(TEST_FUNCTIONAL_BUDGET_MS),
        );
        let result = run_microcheck(&bundle, &req);
        assert_eq!(result.verdict, MicroCheckVerdict::Pass);
        assert!(result.degraded_reason.is_none());
    }
}
