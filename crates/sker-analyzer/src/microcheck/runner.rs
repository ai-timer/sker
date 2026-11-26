use sker_schema::{
    DegradedReason, MicroCheckRequest, MicroCheckResult, MicroCheckVerdict, RuleBundle,
};
use std::time::Instant;

pub const BUDGET_MS: u64 = 30;
pub const MAX_FILE_SIZE_BYTES: usize = 512 * 1024;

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

/// Executes single-file microcheck with a 30ms watchdog timer and integrity guards.
pub fn run_microcheck(
    bundle: &RuleBundle,
    request: &MicroCheckRequest,
    forced_timeout: bool,
) -> MicroCheckResult {
    let start = Instant::now();

    // 1. Tool exemption
    if is_exempt_tool(&request.tool_name) {
        return MicroCheckResult {
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Pass,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: None,
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some("Tool exempted from microcheck".into()),
        };
    }

    // 2. Forced timeout or watch dog trigger test
    if forced_timeout {
        return MicroCheckResult {
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Timeout),
            p95_latency_ms: Some(BUDGET_MS + 5),
            additional_context: Some("Watchdog timeout exceeded 30ms budget".into()),
        };
    }

    // 3. Resolve file bytes
    let raw_bytes = if let Some(ref text) = request.content {
        text.as_bytes().to_vec()
    } else {
        match std::fs::read(&request.file_path) {
            Ok(b) => b,
            Err(e) => {
                return MicroCheckResult {
                    hook_event_name: "PostToolUse".into(),
                    verdict: MicroCheckVerdict::Degraded,
                    rule_ids: vec![],
                    alternatives: vec![],
                    degraded_reason: Some(DegradedReason::UnsupportedPath),
                    p95_latency_ms: Some(start.elapsed().as_millis() as u64),
                    additional_context: Some(format!("Failed to read file: {e}")),
                };
            }
        }
    };

    // 4. Oversize guard
    if raw_bytes.len() > MAX_FILE_SIZE_BYTES {
        return MicroCheckResult {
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

    // 5. Binary guard
    let sample = &raw_bytes[..raw_bytes.len().min(8000)];
    if sample.contains(&0) {
        return MicroCheckResult {
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Binary),
            p95_latency_ms: Some(start.elapsed().as_millis() as u64),
            additional_context: Some("File contains binary null bytes".into()),
        };
    }

    // 6. Fast globset pruning: check if any active rules scope this file
    let has_scoped_rule = bundle.rules.iter().any(|r| {
        crate::rules::path_matches(
            &r.scope.include_paths,
            &r.scope.exclude_paths,
            &request.file_path,
        ) && !r.exemptions.iter().any(|e| {
            e.paths
                .iter()
                .any(|p| crate::rules::glob(p, &request.file_path))
        })
    });

    if !has_scoped_rule {
        return MicroCheckResult {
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

    let req = sker_schema::AnalysisRequest {
        repository_root: ".".into(),
        base_revision: "base".into(),
        head_revision: "head".into(),
        diff: vec![diff],
        baseline: vec![],
        now: "2026-11-24T20:00:00Z".into(),
    };

    let report = match crate::rules::analyze(bundle, &req) {
        Ok(r) => r,
        Err(e) => {
            return MicroCheckResult {
                hook_event_name: "PostToolUse".into(),
                verdict: MicroCheckVerdict::Degraded,
                rule_ids: vec![],
                alternatives: vec![],
                degraded_reason: Some(DegradedReason::EngineError),
                p95_latency_ms: Some(start.elapsed().as_millis() as u64),
                additional_context: Some(format!("Analysis engine failure: {e}")),
            };
        }
    };

    let elapsed = start.elapsed().as_millis() as u64;
    if elapsed > BUDGET_MS {
        return MicroCheckResult {
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Degraded,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: Some(DegradedReason::Timeout),
            p95_latency_ms: Some(elapsed),
            additional_context: Some(format!(
                "Microcheck exceeded {}ms budget (took {}ms)",
                BUDGET_MS, elapsed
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_bundle() -> RuleBundle {
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules: vec![],
            metadata: sker_schema::BundleMetadata {
                created_at: "2026-11-24T20:00:00Z".into(),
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
        };
        let result = run_microcheck(&bundle, &req, true);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Timeout));
    }

    #[test]
    fn test_binary_file_degradation() {
        let bundle = test_bundle();
        let req = MicroCheckRequest {
            tool_name: "write_file".into(),
            file_path: "test.bin".into(),
            content: Some("hello\0world".into()),
        };
        let result = run_microcheck(&bundle, &req, false);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Binary));
    }

    #[test]
    fn test_oversize_file_degradation() {
        let bundle = test_bundle();
        let big_content = "a".repeat(MAX_FILE_SIZE_BYTES + 100);
        let req = MicroCheckRequest {
            tool_name: "write_file".into(),
            file_path: "large.txt".into(),
            content: Some(big_content),
        };
        let result = run_microcheck(&bundle, &req, false);
        assert_eq!(result.verdict, MicroCheckVerdict::Degraded);
        assert_eq!(result.degraded_reason, Some(DegradedReason::Oversize));
    }
}
