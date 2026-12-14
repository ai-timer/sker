use super::support;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use sker_mcp::BundleFreshnessGuard;
use sker_schema::{
    DegradedReason, MicroCheckRequest, MicroCheckResult, MicroCheckVerdict, MicroChecker,
    MonorepoScope, RepoPath,
};
use std::{
    fs,
    io::{self, IsTerminal, Read},
    path::Path,
};

pub fn run(
    repo: Option<&Path>,
    event: Option<&str>,
    pos_event: Option<&str>,
    hard_block: bool,
    budget_ms: u64,
    no_auto_compile: bool,
) -> Result<()> {
    let event = match (event, pos_event) {
        (Some(flag), Some(positional)) if flag != positional => {
            bail!("positional hook event and --event must match")
        }
        (Some(value), _) | (_, Some(value)) => value,
        _ => "pre-tool-use",
    };
    let scope = support::discover_scope(repo)?;
    support::check_min_version(&scope)?;
    let guard = support::freshness_guard(&scope, no_auto_compile);
    let mut input = String::new();
    io::stdin()
        .read_to_string(&mut input)
        .context("reading hook JSON from stdin")?;
    match event {
        "post-tool-use" => {
            let input: sker_mcp::PostToolUseInput = serde_json::from_str(&input)
                .context("PostToolUse hook input must be valid JSON")?;
            let result = post_tool_use(&scope, &guard, &input, budget_ms)?;
            println!("{}", serde_json::to_string(&result)?);
            if hard_block && result.verdict == MicroCheckVerdict::Intercept {
                std::process::exit(1);
            }
        }
        _ => pre_tool_use(&scope, &guard, &input, hard_block)?,
    }
    Ok(())
}

fn pre_tool_use(
    scope: &MonorepoScope,
    guard: &BundleFreshnessGuard,
    input: &str,
    hard_block: bool,
) -> Result<()> {
    if io::stdin().is_terminal() && input.is_empty() {
        eprintln!("sker hook: waiting for PreToolUse JSON on stdin");
    }
    let input: sker_mcp::PreToolUseInput = if input.trim().is_empty() {
        sker_mcp::PreToolUseInput {
            hook_event_name: Some("PreToolUse".into()),
            tool_name: None,
            tool_input: None,
        }
    } else {
        serde_json::from_str(input).context("PreToolUse hook input must be valid JSON")?
    };
    let output =
        sker_mcp::hook::handle_with_freshness(&input, Some(&scope.active_root), Some(guard))
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    println!("{}", serde_json::to_string(&output)?);
    if hard_block && output.is_blocking_violation {
        std::process::exit(1);
    }
    Ok(())
}

fn post_tool_use(
    scope: &MonorepoScope,
    guard: &BundleFreshnessGuard,
    input: &sker_mcp::PostToolUseInput,
    budget_ms: u64,
) -> Result<MicroCheckResult> {
    // The bundle must be current before the MicroChecker watchdog starts, so a
    // rebuild is never charged against the host latency budget.
    let outcome = guard
        .ensure_fresh()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let auto_compiled = outcome.auto_compiled;
    let repo = support::repository_root(scope);

    let tool_name = input.tool_name.as_deref().unwrap_or("");
    if sker_mcp::hook::is_sker_tool(tool_name) {
        return Ok(skipped("skipped_sker_tool", auto_compiled));
    }
    if sker_mcp::hook::is_readonly_tool(tool_name) {
        return Ok(skipped("skipped_readonly", auto_compiled));
    }
    let Some(raw_path) = target_path(input) else {
        return Ok(skipped("out_of_scope", auto_compiled));
    };
    let path = match normalize_path(&raw_path, &repo) {
        Ok(path) => path,
        Err(error) => {
            return Ok(degraded(
                DegradedReason::UnsupportedPath,
                format!("Sker rejected the hook target path: {error}"),
                auto_compiled,
            ));
        }
    };
    let content = match input
        .tool_input
        .as_ref()
        .and_then(|value| {
            value
                .get("content")
                .or_else(|| value.get("new_string"))
                .or_else(|| value.get("text"))
        })
        .and_then(Value::as_str)
    {
        Some(content) => Some(content.to_string()),
        None => match fs::read_to_string(repo.join(path.as_path())) {
            Ok(content) => Some(content),
            Err(error) => {
                return Ok(degraded(
                    DegradedReason::EngineError,
                    format!("reading hooked file {}: {error}", path.as_str()),
                    auto_compiled,
                ));
            }
        },
    };
    let rule_bundle = match support::bundle_in_scope(scope, None) {
        Ok(rule_bundle) => rule_bundle,
        Err(error) => {
            return Ok(degraded(
                DegradedReason::EngineError,
                format!("loading rule bundle: {error:#}"),
                auto_compiled,
            ));
        }
    };
    let request = MicroCheckRequest {
        tool_name: tool_name.to_string(),
        file_path: path.as_str().to_string(),
        content,
        repo_root: Some(repo.to_string_lossy().into_owned()),
        budget_ms: Some(budget_ms),
    };
    let mut result = sker_analyzer::FastMicroChecker.check_file(&rule_bundle, &request);
    result.auto_compiled = auto_compiled;
    Ok(result)
}

fn degraded(reason: DegradedReason, message: String, auto_compiled: bool) -> MicroCheckResult {
    MicroCheckResult {
        auto_compiled,
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Degraded,
        rule_ids: vec![],
        alternatives: vec![],
        degraded_reason: Some(reason),
        p95_latency_ms: None,
        additional_context: Some(message),
    }
}

fn skipped(status: &str, auto_compiled: bool) -> MicroCheckResult {
    MicroCheckResult {
        auto_compiled,
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Pass,
        rule_ids: vec![],
        alternatives: vec![],
        degraded_reason: None,
        p95_latency_ms: Some(0),
        additional_context: Some(status.to_string()),
    }
}

fn target_path(input: &sker_mcp::PostToolUseInput) -> Option<String> {
    let value = input.tool_input.as_ref()?;
    value
        .get("file_path")
        .or_else(|| value.get("path"))
        .or_else(|| value.get("target_path"))?
        .as_str()
        .map(str::to_owned)
}

fn normalize_path(raw: &str, repo: &Path) -> Result<RepoPath> {
    let canonical_repo = fs::canonicalize(repo).context("canonicalizing repository root")?;
    let mut existing = if Path::new(raw).is_absolute() {
        Path::new(raw).to_path_buf()
    } else {
        canonical_repo.join(raw)
    };
    let mut missing = Vec::new();
    while !existing.exists() {
        let name = existing
            .file_name()
            .context("hook path has no existing ancestor")?;
        missing.push(name.to_os_string());
        existing.pop();
    }
    let mut resolved = fs::canonicalize(existing).context("canonicalizing hook path ancestor")?;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    let relative = resolved
        .strip_prefix(canonical_repo)
        .context("hook path is outside the repository root")?;
    RepoPath::new(relative).map_err(|error| anyhow::anyhow!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_hook_paths_are_repository_scoped() {
        let path = normalize_path("src/main.rs", Path::new(".")).unwrap();
        assert_eq!(path.as_str(), "src/main.rs");
        assert!(RepoPath::new("../outside.rs").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlinks_cannot_escape_the_repository() {
        let root = std::env::temp_dir().join(format!("sker-hook-{}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let outside = root.join("outside.rs");
        std::fs::write(&outside, "outside").unwrap();
        std::os::unix::fs::symlink(&outside, repo.join("link.rs")).unwrap();
        assert!(normalize_path("link.rs", &repo).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_only_and_sker_tools_are_exempt() {
        assert!(sker_mcp::hook::is_readonly_tool("read_file"));
        assert!(sker_mcp::hook::is_sker_tool("mcp__sker__consult"));
    }
}
