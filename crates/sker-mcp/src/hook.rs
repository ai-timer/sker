use globset::Glob;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sker_schema::{
    DegradedReason, MicroCheckRequest, MicroCheckVerdict, MicroChecker, RuleBundle, RuleSeverity,
};
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct PreToolUseInput {
    #[serde(default)]
    pub hook_event_name: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_input: Option<Value>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HookOutput {
    #[serde(rename = "hookSpecificOutput")]
    pub hook_specific_output: HookSpecificOutput,
    #[serde(skip)]
    pub is_blocking_violation: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HookSpecificOutput {
    #[serde(rename = "hookEventName")]
    pub hook_event_name: String,
    #[serde(rename = "additionalContext")]
    pub additional_context: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PostToolUseInput {
    #[serde(default)]
    pub hook_event_name: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_input: Option<Value>,
    #[serde(default)]
    pub tool_response: Option<Value>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PostToolUseOutput {
    #[serde(rename = "hookSpecificOutput")]
    pub hook_specific_output: HookSpecificOutput,
    pub micro_check: MicroCheckSummary,
    #[serde(skip)]
    pub is_blocking_violation: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MicroCheckSummary {
    pub status: String,
    pub rule_ids: Vec<String>,
    pub elapsed_ms: f64,
}

pub fn is_sker_tool(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("sker_")
        || lower.starts_with("mcp__sker__")
        || lower.contains("__sker_")
        || lower.contains("sker_consult")
        || lower.contains("sker_attest")
        || lower.contains("sker_search")
        || lower.contains("sker_propose")
        || lower.contains("sker_capture")
}

pub fn is_readonly_tool(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "read_file"
            | "view"
            | "cat"
            | "grep"
            | "glob"
            | "search"
            | "list_dir"
            | "list_directory"
            | "get_file_contents"
            | "fetch"
    ) || lower.starts_with("read_")
        || lower.starts_with("get_")
        || lower.starts_with("list_")
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    Glob::new(pattern)
        .ok()
        .is_some_and(|g| g.compile_matcher().is_match(path))
}

/// Evaluate a host PreToolUse event without network access or model inference.
pub fn handle(input: &PreToolUseInput) -> HookOutput {
    handle_with_repo(input, None)
}

pub fn handle_with_repo(input: &PreToolUseInput, repo: Option<&Path>) -> HookOutput {
    let name = input.tool_name.as_deref().unwrap_or("");
    let is_sker = is_sker_tool(name);
    let is_readonly = is_readonly_tool(name);

    if is_sker {
        return HookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: input
                    .hook_event_name
                    .clone()
                    .unwrap_or_else(|| "PreToolUse".into()),
                additional_context: "Sker local policy tools are available; consult rules before editing and keep proposals pending for human review.".into(),
            },
            is_blocking_violation: false,
        };
    }

    let bundle = repo.and_then(|r| {
        let bundle_path = r.join(".sker/bundle.rkyv");
        if bundle_path.exists() {
            let bytes = std::fs::read(&bundle_path).ok()?;
            sker_schema::validate_bundle_archive(&bytes).ok()
        } else {
            None
        }
    });

    let target_path = input
        .tool_input
        .as_ref()
        .and_then(|v| {
            v.get("file_path")
                .or_else(|| v.get("path"))
                .or_else(|| v.get("target_path"))
        })
        .and_then(Value::as_str);

    let mut context = String::new();
    let mut is_blocking_violation = false;

    if let (Some(bundle), Some(path)) = (&bundle, target_path) {
        let mut matched_rules = Vec::new();
        let mut has_block = false;

        for rule in &bundle.rules {
            let matches_include = rule
                .scope
                .include_paths
                .iter()
                .any(|p| glob_matches(p, path));
            let matches_exclude = rule
                .scope
                .exclude_paths
                .iter()
                .any(|p| glob_matches(p, path));
            let is_exempt = rule
                .exemptions
                .iter()
                .any(|e| e.paths.iter().any(|p| glob_matches(p, path)));

            if matches_include && !matches_exclude && !is_exempt {
                matched_rules.push(rule.rule_id.clone());
                if rule.severity == RuleSeverity::Block {
                    has_block = true;
                }
            }
        }

        if !matched_rules.is_empty() {
            context = format!(
                "High-risk path '{}' matches active Sker guardrail(s): {}. Consult applicable Sker rules before proceeding.",
                path,
                matched_rules.join(", ")
            );
            if has_block && !is_readonly {
                is_blocking_violation = true;
            }
        }
    } else if let Some(path) = target_path {
        let is_sensitive =
            path.contains("auth") || path.contains("security") || path.contains("credential");
        if is_sensitive {
            context =
                "High-risk security path: consult applicable Sker rules before proceeding.".into();
            if !is_readonly {
                is_blocking_violation = true;
            }
        }
    }

    HookOutput {
        hook_specific_output: HookSpecificOutput {
            hook_event_name: input
                .hook_event_name
                .clone()
                .unwrap_or_else(|| "PreToolUse".into()),
            additional_context: context,
        },
        is_blocking_violation,
    }
}

/// Evaluate a host PostToolUse event for single-file micro-check.
///
/// Skips read-only tools and sker_* tools with zero blocking.
/// For file modifications, forwards to MicroChecker if provided, or inspects the bundle.
pub fn handle_post_tool_use(
    input: &PostToolUseInput,
    bundle: Option<&RuleBundle>,
    checker: Option<&dyn MicroChecker>,
) -> PostToolUseOutput {
    let start_instant = std::time::Instant::now();
    let name = input.tool_name.as_deref().unwrap_or("");
    let is_sker = is_sker_tool(name);
    let is_readonly = is_readonly_tool(name);

    if is_sker {
        return PostToolUseOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PostToolUse".into(),
                additional_context: String::new(),
            },
            micro_check: MicroCheckSummary {
                status: "skipped_sker_tool".into(),
                rule_ids: vec![],
                elapsed_ms: start_instant.elapsed().as_secs_f64() * 1000.0,
            },
            is_blocking_violation: false,
        };
    }

    if is_readonly {
        return PostToolUseOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PostToolUse".into(),
                additional_context: String::new(),
            },
            micro_check: MicroCheckSummary {
                status: "skipped_readonly".into(),
                rule_ids: vec![],
                elapsed_ms: start_instant.elapsed().as_secs_f64() * 1000.0,
            },
            is_blocking_violation: false,
        };
    }

    let target_path = input
        .tool_input
        .as_ref()
        .and_then(|v| {
            v.get("file_path")
                .or_else(|| v.get("path"))
                .or_else(|| v.get("target_path"))
        })
        .and_then(Value::as_str);

    let Some(path) = target_path else {
        return PostToolUseOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PostToolUse".into(),
                additional_context: String::new(),
            },
            micro_check: MicroCheckSummary {
                status: "out_of_scope".into(),
                rule_ids: vec![],
                elapsed_ms: start_instant.elapsed().as_secs_f64() * 1000.0,
            },
            is_blocking_violation: false,
        };
    };

    if let (Some(checker), Some(bundle)) = (checker, bundle) {
        let req = MicroCheckRequest {
            tool_name: name.to_string(),
            file_path: path.to_string(),
            content: None,
        };
        let res = checker.check_file(bundle, &req);
        let elapsed_ms = res
            .p95_latency_ms
            .map(|ms| ms as f64)
            .unwrap_or_else(|| start_instant.elapsed().as_secs_f64() * 1000.0);

        let status_str = match res.verdict {
            MicroCheckVerdict::Pass | MicroCheckVerdict::Intercept => "completed",
            MicroCheckVerdict::Degraded => match res.degraded_reason {
                Some(DegradedReason::Timeout) => "degraded_timeout",
                Some(DegradedReason::Oversize) => "degraded_oversize",
                Some(DegradedReason::Binary) => "degraded_error",
                Some(DegradedReason::UnsupportedPath) => "out_of_scope",
                Some(DegradedReason::EngineError) | None => "degraded_error",
            },
        };

        let mut context = res.additional_context.unwrap_or_default();
        let is_blocking = res.verdict == MicroCheckVerdict::Intercept;

        if is_blocking && context.is_empty() && !res.rule_ids.is_empty() {
            context = format!(
                "Deterministic BLOCK finding on '{}' for rule(s): {}. Compliant alternatives: {}",
                path,
                res.rule_ids.join(", "),
                if res.alternatives.is_empty() {
                    "Consult Sker rules".into()
                } else {
                    res.alternatives.join("; ")
                }
            );
        }

        return PostToolUseOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PostToolUse".into(),
                additional_context: context,
            },
            micro_check: MicroCheckSummary {
                status: status_str.into(),
                rule_ids: res.rule_ids,
                elapsed_ms,
            },
            is_blocking_violation: is_blocking,
        };
    }

    // Default fast-path when no dynamic checker is injected: match bundle rules
    let mut matched_rules = Vec::new();
    let mut has_block = false;

    if let Some(bundle) = bundle {
        for rule in &bundle.rules {
            let matches_include = rule
                .scope
                .include_paths
                .iter()
                .any(|p| glob_matches(p, path));
            let matches_exclude = rule
                .scope
                .exclude_paths
                .iter()
                .any(|p| glob_matches(p, path));
            let is_exempt = rule
                .exemptions
                .iter()
                .any(|e| e.paths.iter().any(|p| glob_matches(p, path)));

            if matches_include && !matches_exclude && !is_exempt {
                matched_rules.push(rule.rule_id.clone());
                if rule.severity == RuleSeverity::Block {
                    has_block = true;
                }
            }
        }
    }

    let context = if !matched_rules.is_empty() && has_block {
        format!(
            "Deterministic BLOCK finding on '{}' matching guardrail(s): {}.",
            path,
            matched_rules.join(", ")
        )
    } else {
        String::new()
    };

    PostToolUseOutput {
        hook_specific_output: HookSpecificOutput {
            hook_event_name: "PostToolUse".into(),
            additional_context: context,
        },
        micro_check: MicroCheckSummary {
            status: "completed".into(),
            rule_ids: matched_rules,
            elapsed_ms: start_instant.elapsed().as_secs_f64() * 1000.0,
        },
        is_blocking_violation: has_block,
    }
}

/// Adapter reports delivery separately so hosts can distinguish an empty advisory from I/O failure.
pub fn write_response(
    input: &PreToolUseInput,
    mut output: impl std::io::Write,
) -> Result<(), std::io::Error> {
    serde_json::to_writer(&mut output, &handle(input)).map_err(std::io::Error::other)?;
    output.write_all(b"\n")
}

pub fn write_post_response(
    input: &PostToolUseInput,
    bundle: Option<&RuleBundle>,
    checker: Option<&dyn MicroChecker>,
    mut output: impl std::io::Write,
) -> Result<(), std::io::Error> {
    let result = handle_post_tool_use(input, bundle, checker);
    serde_json::to_writer(&mut output, &result).map_err(std::io::Error::other)?;
    output.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sker_schema::{
        BundleMetadata, MicroCheckResult, MicroCheckVerdict, RuleEntry, RuleSourceKind, SourceLock,
        compute_bundle_sha256,
    };

    struct MockChecker;
    impl MicroChecker for MockChecker {
        fn check_file(&self, _bundle: &RuleBundle, req: &MicroCheckRequest) -> MicroCheckResult {
            if req.file_path.contains("bad") {
                MicroCheckResult {
                    hook_event_name: "PostToolUse".into(),
                    verdict: MicroCheckVerdict::Intercept,
                    rule_ids: vec!["sec.no-bad".into()],
                    alternatives: vec!["use safe alternative".into()],
                    degraded_reason: None,
                    p95_latency_ms: Some(5),
                    additional_context: None,
                }
            } else {
                MicroCheckResult {
                    hook_event_name: "PostToolUse".into(),
                    verdict: MicroCheckVerdict::Pass,
                    rule_ids: vec![],
                    alternatives: vec![],
                    degraded_reason: None,
                    p95_latency_ms: Some(2),
                    additional_context: None,
                }
            }
        }
    }

    fn sample_bundle() -> RuleBundle {
        let rule: RuleEntry = serde_yaml_ng::from_str(include_str!(
            "../../../examples/sample-playbook/rules/go-no-logging.yaml"
        ))
        .unwrap();
        let lock = SourceLock {
            kind: RuleSourceKind::RepositoryLocal,
            source_id: "test".into(),
            version: "1".into(),
            content_hash: "a".repeat(64),
        };
        let hash = compute_bundle_sha256(std::slice::from_ref(&lock), std::slice::from_ref(&rule))
            .unwrap();
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: hash.clone(),
            bundle_sha256: hash,
            sources: vec![lock],
            rules: vec![rule],
            metadata: BundleMetadata {
                created_at: "2026-11-25T00:00:00Z".into(),
                compiler_version: "test".into(),
            },
        }
    }

    #[test]
    fn test_post_tool_use_skips_readonly_and_sker_tools() {
        let readonly_input = PostToolUseInput {
            hook_event_name: Some("PostToolUse".into()),
            tool_name: Some("read_file".into()),
            tool_input: Some(json!({"file_path": "src/main.rs"})),
            tool_response: None,
        };
        let out = handle_post_tool_use(&readonly_input, None, None);
        assert_eq!(out.micro_check.status, "skipped_readonly");
        assert_eq!(out.micro_check.rule_ids.len(), 0);
        assert!(!out.is_blocking_violation);

        let sker_input = PostToolUseInput {
            hook_event_name: Some("PostToolUse".into()),
            tool_name: Some("sker_consult".into()),
            tool_input: Some(json!({"intent": "check"})),
            tool_response: None,
        };
        let out_sker = handle_post_tool_use(&sker_input, None, None);
        assert_eq!(out_sker.micro_check.status, "skipped_sker_tool");
        assert!(!out_sker.is_blocking_violation);
    }

    #[test]
    fn test_post_tool_use_microcheck_interception() {
        let bundle = sample_bundle();
        let checker = MockChecker;

        let input = PostToolUseInput {
            hook_event_name: Some("PostToolUse".into()),
            tool_name: Some("write_file".into()),
            tool_input: Some(json!({"file_path": "src/bad_code.rs"})),
            tool_response: None,
        };

        let out = handle_post_tool_use(&input, Some(&bundle), Some(&checker));
        assert_eq!(out.micro_check.status, "completed");
        assert!(out.is_blocking_violation);
        assert_eq!(out.micro_check.rule_ids, vec!["sec.no-bad".to_string()]);
        assert!(
            out.hook_specific_output
                .additional_context
                .contains("Deterministic BLOCK")
        );
    }

    #[test]
    fn test_post_tool_use_out_of_scope_when_no_path() {
        let input = PostToolUseInput {
            hook_event_name: Some("PostToolUse".into()),
            tool_name: Some("execute_command".into()),
            tool_input: Some(json!({"cmd": "ls"})),
            tool_response: None,
        };
        let out = handle_post_tool_use(&input, None, None);
        assert_eq!(out.micro_check.status, "out_of_scope");
        assert!(!out.is_blocking_violation);
    }
}
