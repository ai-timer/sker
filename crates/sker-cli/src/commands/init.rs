use super::{find_repo, support};
use anyhow::{Context, Result, bail};
use sker_compiler::EmbeddedPresetCatalog;
use sker_schema::{AgentConfig, ConflictPolicy, SemVer, find_agent_preset};
use std::{
    fs,
    path::{Path, PathBuf},
};

const START: &str = "<!-- sker:managed:start -->";
const END: &str = "<!-- sker:managed:end -->";
const SHELL_START: &str = "# sker:managed:start";
const SHELL_END: &str = "# sker:managed:end";

const WRAPPER_DIR: &str = ".sker/bin";
const WRAPPER_POSIX: &str = "skerw";
const WRAPPER_WINDOWS: &str = "skerw.cmd";
const WRAPPER_VERSION_FILE: &str = ".sker-version";
const NPM_PACKAGE: &str = "@ai-timer/sker";

const SUPPORTED_PRESET_LANGS: &[&str] = &[
    "go",
    "python",
    "typescript",
    "java",
    "sql",
    "dockerfile",
    "hcl",
];

/// Hook managers whose configuration is shared through Git, unlike `.git/hooks/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookManager {
    Husky,
    Lefthook,
    PreCommit,
}

impl HookManager {
    pub fn label(self) -> &'static str {
        match self {
            Self::Husky => "husky",
            Self::Lefthook => "lefthook",
            Self::PreCommit => "pre-commit",
        }
    }
}

/// Repository facts that decide how teammates launch `sker`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcosystemProfile {
    pub has_package_json: bool,
    pub uses_npm_sker: bool,
    pub has_pyproject_toml: bool,
    pub has_cargo_toml: bool,
    pub hook_managers: Vec<HookManager>,
    pub has_wrapper: bool,
}

impl EcosystemProfile {
    pub fn detect(repo: &Path) -> Result<Self> {
        let has_package_json = repo.join("package.json").is_file();
        let uses_npm_sker = if has_package_json {
            package_json_uses_npm_sker(&repo.join("package.json"))?
        } else {
            false
        };
        let mut hook_managers = Vec::new();
        if repo.join(".husky").is_dir() {
            hook_managers.push(HookManager::Husky);
        }
        if repo.join("lefthook.yml").is_file() {
            hook_managers.push(HookManager::Lefthook);
        }
        if repo.join(".pre-commit-config.yaml").is_file() {
            hook_managers.push(HookManager::PreCommit);
        }
        Ok(Self {
            has_package_json,
            uses_npm_sker,
            has_pyproject_toml: repo.join("pyproject.toml").is_file(),
            has_cargo_toml: repo.join("Cargo.toml").is_file(),
            hook_managers,
            has_wrapper: repo.join(WRAPPER_DIR).join(WRAPPER_POSIX).is_file(),
        })
    }
}

fn package_json_uses_npm_sker(path: &Path) -> Result<bool> {
    let raw = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_slice(&raw).with_context(|| format!("parsing {}", path.display()))?;
    Ok(["dependencies", "devDependencies"].iter().any(|section| {
        value
            .get(section)
            .and_then(|deps| deps.get(NPM_PACKAGE))
            .is_some()
    }))
}

/// Command teammates' hosts use to reach `sker` without a global install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub program: String,
    pub args: Vec<String>,
}

impl LaunchCommand {
    pub fn resolve(profile: &EcosystemProfile) -> Self {
        if profile.uses_npm_sker {
            Self {
                program: "npx".into(),
                args: vec!["--no-install".into(), "sker".into()],
            }
        } else if profile.has_wrapper {
            Self {
                program: format!("{WRAPPER_DIR}/{WRAPPER_POSIX}"),
                args: vec![],
            }
        } else {
            Self {
                program: "sker".into(),
                args: vec![],
            }
        }
    }

    pub fn line(&self, subcommand: &str) -> String {
        let mut parts = vec![self.program.clone()];
        parts.extend(self.args.iter().cloned());
        parts.push(subcommand.to_string());
        parts.join(" ")
    }

    pub fn mcp_entry(&self) -> serde_json::Value {
        let mut args = self.args.clone();
        args.push("mcp".into());
        serde_json::json!({"command": self.program, "args": args})
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapperMissingPolicy {
    Strict,
    Skip,
}

impl WrapperMissingPolicy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Skip => "skip",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct WrapperSettings {
    pinned_version: Option<String>,
    missing_policy: Option<WrapperMissingPolicy>,
    min_version: Option<String>,
}

#[derive(Debug)]
pub struct WrapperInstall {
    pub posix: PathBuf,
    pub windows: PathBuf,
    pub pinned_version: String,
    pub policy: WrapperMissingPolicy,
}

pub fn run(
    path: &Path,
    explicit_agents: &[String],
    git_hooks: bool,
    with_presets: bool,
    wrapper: bool,
) -> Result<()> {
    let repo = find_repo(path)?;
    let mut profile = EcosystemProfile::detect(&repo)?;

    // Detect project languages
    let mut languages = Vec::new();
    for (file, name) in [
        ("go.mod", "go"),
        ("package.json", "typescript"),
        ("tsconfig.json", "typescript"),
        ("pyproject.toml", "python"),
        ("requirements.txt", "python"),
        ("Cargo.toml", "rust"),
        ("pom.xml", "java"),
        ("build.gradle", "java"),
        ("build.gradle.kts", "java"),
        ("Dockerfile", "dockerfile"),
        ("main.tf", "hcl"),
        ("terraform.tf", "hcl"),
    ] {
        if repo.join(file).exists() && !languages.iter().any(|x| x == name) {
            languages.push(name.to_string());
        }
    }

    // Determine enabled agents
    let mut enabled_agents: Vec<String> = Vec::new();
    if !explicit_agents.is_empty() {
        for a in explicit_agents {
            for sub in a.split(',') {
                let trimmed = sub.trim().to_lowercase();
                if trimmed.is_empty() || enabled_agents.contains(&trimmed) {
                    continue;
                }
                if find_agent_preset(&trimmed).is_none() {
                    bail!(
                        "unknown agent preset '{trimmed}'. Run 'sker agent list' for presets, or use 'sker agent add custom --name <n> --rules-file <path>' for custom integrations"
                    );
                }
                enabled_agents.push(trimmed);
            }
        }
    } else {
        // Restrained detection: only enable if host directory/file ALREADY exists in repository
        if repo.join(".claude").exists() || repo.join("CLAUDE.md").exists() {
            enabled_agents.push("claude".into());
        }
        if repo.join(".codex").exists() {
            enabled_agents.push("codex".into());
        }
        if repo.join(".agent").exists() || repo.join(".agents").exists() {
            enabled_agents.push("antigravity".into());
        }
        if repo.join(".cursor").exists() || repo.join(".cursorrules").exists() {
            enabled_agents.push("cursor".into());
        }
        if repo.join(".codebuddy").exists() {
            enabled_agents.push("codebuddy".into());
        }
        if repo.join(".windsurf").exists() || repo.join(".codeium").exists() {
            enabled_agents.push("windsurf".into());
        }
        if repo.join(".opencode").exists() {
            enabled_agents.push("opencode".into());
        }

        // Print friendly hints if detected in $HOME but not present in repository
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        if let Some(ref h) = home {
            if !enabled_agents.iter().any(|a| a == "claude") && h.join(".claude").exists() {
                println!(
                    "hint: Claude detected in $HOME; run 'sker agent add claude' to enable in this repo"
                );
            }
            if !enabled_agents.iter().any(|a| a == "codex") && h.join(".codex").exists() {
                println!(
                    "hint: Codex detected in $HOME; run 'sker agent add codex' to enable in this repo"
                );
            }
            if !enabled_agents.iter().any(|a| a == "antigravity")
                && h.join(".gemini/antigravity").exists()
            {
                println!(
                    "hint: Antigravity detected in $HOME; run 'sker agent add antigravity' to enable in this repo"
                );
            }
            if !enabled_agents.iter().any(|a| a == "cursor") && h.join(".cursor").exists() {
                println!(
                    "hint: Cursor detected in $HOME; run 'sker agent add cursor' to enable in this repo"
                );
            }
            if !enabled_agents.iter().any(|a| a == "codebuddy") && h.join(".codebuddy").exists() {
                println!(
                    "hint: CodeBuddy detected in $HOME; run 'sker agent add codebuddy' to enable in this repo"
                );
            }
        }

        // Universal fallback if no repo-specific hosts detected
        if enabled_agents.is_empty() {
            enabled_agents.push("universal".into());
        }
    }

    for agent in &enabled_agents {
        println!("agent enabled: {agent}");
    }

    // Write or update .sker.yaml
    let cfg = repo.join(".sker.yaml");
    if !cfg.exists() {
        let config = serde_json::json!({
            "schema_version": "sker.config/v1",
            "languages": languages,
            "agents": enabled_agents,
            "rules": []
        });
        fs::write(&cfg, serde_yaml_ng::to_string(&config)?)?;
    } else {
        // Idempotently ensure agents list exists
        let content = fs::read_to_string(&cfg)?;
        if let Ok(mut val) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&content)
            && let Some(map) = val.as_mapping_mut()
            && !map.contains_key(serde_yaml_ng::Value::String("agents".into()))
            && !map.contains_key(serde_yaml_ng::Value::String("integrations".into()))
            && !map.contains_key(serde_yaml_ng::Value::String("hosts".into()))
        {
            let seq = serde_yaml_ng::to_value(&enabled_agents)?;
            map.insert(serde_yaml_ng::Value::String("agents".into()), seq);
            fs::write(&cfg, serde_yaml_ng::to_string(&val)?)?;
        }
    }

    if wrapper {
        let install = install_wrapper(&repo)?;
        println!(
            "wrapper installed: {} and {} (pinned v{}, missing policy {})",
            install.posix.display(),
            install.windows.display(),
            install.pinned_version,
            install.policy.as_str()
        );
        profile.has_wrapper = true;
    }

    // Ensure .sker/rules directory exists
    fs::create_dir_all(repo.join(".sker/rules"))?;

    let launch = LaunchCommand::resolve(&profile);

    // Universal AGENTS.md guide (always created or updated with managed block)
    let body = format!(
        "{START}\n1. Read the matched rule and its scope.\n2. Apply the rule, then run its positive and negative fixtures.\nBefore changing code: run `sker consult` for the relevant paths.\nAfter changes: run `sker check` and resolve deterministic BLOCK findings.\n{END}\n"
    );
    let agents_md = repo.join("AGENTS.md");
    let prior_agents = fs::read_to_string(&agents_md).unwrap_or_default();
    let updated_agents = replace_block(&prior_agents, &body);
    if updated_agents != prior_agents {
        fs::write(agents_md, updated_agents)?;
    }

    // Configure integrations for each enabled agent. The implicit `universal`
    // fallback only gets the AGENTS.md block above — never host-specific files.
    for agent_str in &enabled_agents {
        if agent_str == "universal" && explicit_agents.is_empty() {
            continue;
        }
        let agent_cfg = AgentConfig::Preset(agent_str.clone());
        install_agent_integration(&repo, &agent_cfg, &launch)?;
    }

    // Idempotently append Sker rebuildable caches to .gitignore
    update_gitignore(&repo)?;

    let matching_presets: Vec<&str> = languages
        .iter()
        .map(String::as_str)
        .filter(|lang| SUPPORTED_PRESET_LANGS.contains(lang))
        .collect();

    if with_presets {
        let catalog = EmbeddedPresetCatalog::new();
        for pack in &matching_presets {
            let report = catalog
                .import_with_options(pack, &repo, ConflictPolicy::Skip, None, false)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            println!(
                "preset imported: {} (imported={}, skipped={})",
                report.pack_id,
                report.imported_rule_ids.len(),
                report.skipped_rule_ids.len()
            );
        }
    }

    // Automatically perform initial compilation to create bundle.rkyv and projections
    super::compile::run(Some(&repo), None, None, false, false)?;

    if git_hooks {
        install_shared_git_hooks(&repo, &profile, &launch)?;
    }

    println!(
        "initialized: languages={}, agents={}",
        languages.join(","),
        enabled_agents.join(",")
    );

    if !with_presets {
        if !matching_presets.is_empty() {
            println!(
                "next: preview or import starter rules for detected languages ({}):",
                matching_presets.join(", ")
            );
            for pack in &matching_presets {
                println!("  sker rule template show {pack}");
                println!("  sker rule template import {pack}");
            }
        } else {
            println!(
                "next: run 'sker rule template list' to browse starter presets (go, python, typescript, java, sql, dockerfile, hcl)"
            );
        }
    }

    Ok(())
}

pub fn install_agent_integration(
    repo: &Path,
    agent: &AgentConfig,
    launch: &LaunchCommand,
) -> Result<()> {
    let name = agent.name().to_lowercase();
    let rules_rel = agent.rules_file();
    let body = format!(
        "{START}\n1. Read the matched rule and its scope.\n2. Apply the rule, then run its positive and negative fixtures.\nBefore changing code: run `sker consult` for the relevant paths.\nAfter changes: run `sker check` and resolve deterministic BLOCK findings.\n{END}\n"
    );

    // 1. Rules file managed block
    let rules_path = repo.join(&rules_rel);
    if let Some(parent) = rules_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let prior = fs::read_to_string(&rules_path).unwrap_or_default();
    let updated = replace_block(&prior, &body);
    if updated != prior {
        fs::write(rules_path, updated)?;
    }

    // 2. MCP configuration file
    if let Some(mcp_rel) = agent.mcp_file() {
        let mcp_path = repo.join(&mcp_rel);
        if let Some(parent) = mcp_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if mcp_rel.ends_with(".toml") {
            install_codex_mcp(&mcp_path, launch)?;
        } else if mcp_rel == ".claude/settings.json" {
            install_claude_settings(&mcp_path, launch)?;
        } else {
            install_json_mcp(&mcp_path, launch)?;
        }
    }

    // Additional agent-specific behaviors
    if name == "antigravity" {
        install_antigravity_home_config(launch)?;
    }

    Ok(())
}

pub fn replace_block(old: &str, block: &str) -> String {
    replace_marked(old, START, END, block)
}

fn replace_marked(old: &str, start: &str, end: &str, block: &str) -> String {
    if let (Some(a), Some(b)) = (old.find(start), old.find(end)) {
        let mut s = String::new();
        s.push_str(&old[..a]);
        s.push_str(block.trim_end());
        s.push_str(&old[b + end.len()..]);
        s
    } else {
        format!(
            "{}{}{}",
            old,
            if old.is_empty() || old.ends_with('\n') {
                ""
            } else {
                "\n"
            },
            block
        )
    }
}

pub fn install_json_mcp(path: &Path, launch: &LaunchCommand) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut config: serde_json::Value = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        serde_json::json!({})
    };
    let root = config
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{} must contain a JSON object", path.display()))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    let servers = servers
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("mcpServers in {} must be an object", path.display()))?;
    servers.insert("sker".into(), launch.mcp_entry());
    fs::write(path, serde_json::to_vec_pretty(&config)?)?;
    Ok(())
}

fn install_claude_settings(path: &Path, launch: &LaunchCommand) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut config: serde_json::Value = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        serde_json::json!({})
    };
    let root = config
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Claude settings must contain a JSON object"))?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(servers) = servers.as_object_mut() {
        servers.insert("sker".into(), launch.mcp_entry());
    }
    let hooks = root.entry("hooks").or_insert_with(|| serde_json::json!({}));
    if let Some(hooks) = hooks.as_object_mut() {
        hooks.insert(
            "PreToolUse".into(),
            serde_json::json!([{"matcher":"","hooks":[{"type":"command","command": launch.line("hook")}]}]),
        );
    }
    fs::write(path, serde_json::to_vec_pretty(&config)?)?;
    Ok(())
}

fn install_codex_mcp(path: &Path, launch: &LaunchCommand) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let old = fs::read_to_string(path).unwrap_or_default();
    let mut args = launch.args.clone();
    args.push("mcp".into());
    let rendered_args = args
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()?
        .join(", ");
    let block = format!(
        "{SHELL_START}\n[mcp_servers.sker]\ncommand = {}\nargs = [{rendered_args}]\n{SHELL_END}",
        serde_json::to_string(&launch.program)?
    );
    fs::write(path, replace_marked(&old, SHELL_START, SHELL_END, &block))?;
    Ok(())
}

fn install_antigravity_home_config(launch: &LaunchCommand) -> Result<()> {
    // The home-level config is shared by every repository, so a repository-relative
    // wrapper path would break outside this checkout; only npm stays portable here.
    let entry = if launch.program == "npx" {
        launch.mcp_entry()
    } else {
        serde_json::json!({"command": "sker", "args": ["mcp"]})
    };
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if let Some(home) = home {
        let user_cfg = home.join(".gemini/antigravity/mcp_config.json");
        if user_cfg.exists() {
            let content = fs::read(&user_cfg)?;
            if let Ok(mut json) = serde_json::from_slice::<serde_json::Value>(&content)
                && let Some(root) = json.as_object_mut()
            {
                let servers = root
                    .entry("mcpServers")
                    .or_insert_with(|| serde_json::json!({}));
                if let Some(servers) = servers.as_object_mut() {
                    servers.insert("sker".into(), entry);
                    fs::write(&user_cfg, serde_json::to_vec_pretty(&json)?)?;
                }
            }
        }
    }
    Ok(())
}

pub fn update_gitignore(repo: &Path) -> Result<()> {
    let gitignore = repo.join(".gitignore");
    let content = fs::read_to_string(&gitignore).unwrap_or_default();
    // `.sker/credential.json` is deliberately NOT ignored: Agent PRs must
    // commit it so CI can verify the attestation. `.sker/bin/` is tracked too:
    // the portable wrapper is shared team infrastructure.
    let entries = [
        ".sker/bundle.*",
        ".sker/cache/",
        ".sker/tmp/",
        ".sker/check.json",
        ".sker/report.json",
        "*.sarif",
        "sker-report.json",
        "sker-check-report.json",
    ];
    let mut missing = Vec::new();
    for entry in entries {
        if !content.lines().any(|l| l.trim() == entry) {
            missing.push(entry);
        }
    }
    if !missing.is_empty() {
        let mut new_content = content;
        if !new_content.is_empty() && !new_content.ends_with('\n') {
            new_content.push('\n');
        }
        new_content.push_str("\n# Sker cache & reports\n");
        for entry in missing {
            new_content.push_str(entry);
            new_content.push('\n');
        }
        fs::write(&gitignore, new_content)?;
    }
    Ok(())
}

/// Installs the pre-commit guard into the shareable hook configuration when the
/// repository already uses one; only an unmanaged repository falls back to
/// the untracked `.git/hooks/` directory.
fn install_shared_git_hooks(
    repo: &Path,
    profile: &EcosystemProfile,
    launch: &LaunchCommand,
) -> Result<()> {
    if profile.hook_managers.is_empty() {
        install_git_hooks(repo, launch)?;
        return Ok(());
    }
    for manager in &profile.hook_managers {
        println!("hook manager detected: {}", manager.label());
        match manager {
            HookManager::Husky => install_husky_hook(repo, launch)?,
            HookManager::Lefthook => integrate_lefthook(repo, launch)?,
            HookManager::PreCommit => print_pre_commit_snippet(launch),
        }
    }
    Ok(())
}

fn pre_commit_command(launch: &LaunchCommand) -> String {
    let command = launch.line("check");
    if launch.program == "sker" {
        format!("if command -v sker >/dev/null 2>&1; then\n    {command}\nfi\n")
    } else {
        format!("{command}\n")
    }
}

pub fn install_git_hooks(repo: &Path, launch: &LaunchCommand) -> Result<()> {
    let hooks_dir = repo.join(".git/hooks");
    fs::create_dir_all(&hooks_dir)?;
    let pre_commit = hooks_dir.join("pre-commit");
    let script = format!(
        "#!/bin/sh\n# Sker pre-commit guard\n{}\n",
        pre_commit_command(launch)
    );
    fs::write(&pre_commit, script)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755))?;
    }
    println!("installed git hook: .git/hooks/pre-commit");
    Ok(())
}

fn install_husky_hook(repo: &Path, launch: &LaunchCommand) -> Result<()> {
    let directory = repo.join(".husky");
    fs::create_dir_all(&directory)?;
    let hook = directory.join("pre-commit");
    let prior = fs::read_to_string(&hook).unwrap_or_default();
    let block = format!(
        "{SHELL_START}\n{}\n{SHELL_END}\n",
        pre_commit_command(launch).trim_end()
    );
    let updated = replace_marked(&prior, SHELL_START, SHELL_END, &block);
    fs::write(&hook, updated)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
    }
    println!("integrated husky hook: .husky/pre-commit");
    Ok(())
}

fn integrate_lefthook(repo: &Path, launch: &LaunchCommand) -> Result<()> {
    let path = repo.join("lefthook.yml");
    let existing =
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&existing)
        .with_context(|| format!("parsing {}", path.display()))?;
    if parsed.get("pre-commit").is_some() || existing.contains(SHELL_START) {
        println!("lefthook.yml already owns pre-commit; add this command to it manually:");
        println!("  {}", launch.line("check"));
        return Ok(());
    }
    let mut updated = existing.clone();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&format!(
        "{SHELL_START}\npre-commit:\n  commands:\n    sker-check:\n      run: {}\n{SHELL_END}\n",
        launch.line("check")
    ));
    if let Err(error) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&updated) {
        println!("lefthook.yml was left untouched ({error}); add this command to it manually:");
        println!("  {}", launch.line("check"));
        return Ok(());
    }
    fs::write(&path, updated)?;
    println!("integrated lefthook pre-commit command");
    Ok(())
}

fn print_pre_commit_snippet(launch: &LaunchCommand) {
    println!("detected .pre-commit-config.yaml; add this local hook entry to it:");
    println!("  - repo: local");
    println!("    hooks:");
    println!("      - id: sker-check");
    println!("        name: sker check");
    println!("        entry: {}", launch.line("check"));
    println!("        language: system");
    println!("        pass_filenames: false");
}

/// Generates `.sker/bin/skerw` and `.sker/bin/skerw.cmd`.
pub fn install_wrapper(repo: &Path) -> Result<WrapperInstall> {
    let settings = read_wrapper_settings(repo)?;
    let pinned_version = resolve_pinned_version(repo, &settings)?;
    let policy = settings
        .missing_policy
        .unwrap_or(WrapperMissingPolicy::Strict);

    let directory = repo.join(WRAPPER_DIR);
    fs::create_dir_all(&directory)?;
    let posix = directory.join(WRAPPER_POSIX);
    let windows = directory.join(WRAPPER_WINDOWS);
    fs::write(
        &posix,
        POSIX_WRAPPER
            .replace("@@VERSION@@", &pinned_version)
            .replace("@@POLICY@@", policy.as_str()),
    )?;
    fs::write(
        &windows,
        WINDOWS_WRAPPER
            .replace("@@VERSION@@", &pinned_version)
            .replace("@@POLICY@@", policy.as_str()),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&posix, fs::Permissions::from_mode(0o755))?;
    }
    Ok(WrapperInstall {
        posix,
        windows,
        pinned_version,
        policy,
    })
}

fn read_wrapper_settings(repo: &Path) -> Result<WrapperSettings> {
    let path = repo.join(".sker.yaml");
    if !path.is_file() {
        return Ok(WrapperSettings::default());
    }
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_slice(
        &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
    )
    .with_context(|| format!("parsing {}", path.display()))?;
    let wrapper = value.get("wrapper");
    let missing_policy = match wrapper
        .and_then(|section| section.get("missing_policy"))
        .and_then(|policy| policy.as_str())
    {
        None | Some("strict") => Some(WrapperMissingPolicy::Strict),
        Some("skip") => Some(WrapperMissingPolicy::Skip),
        Some(other) => bail!(
            "unknown wrapper.missing_policy '{other}' in {}; expected 'strict' or 'skip'",
            path.display()
        ),
    };
    Ok(WrapperSettings {
        pinned_version: wrapper
            .and_then(|section| section.get("pinned_version"))
            .and_then(|version| version.as_str())
            .map(str::to_owned),
        missing_policy,
        min_version: value
            .get("min_version")
            .and_then(|version| version.as_str())
            .map(str::to_owned),
    })
}

fn resolve_pinned_version(repo: &Path, settings: &WrapperSettings) -> Result<String> {
    let version_file = repo.join(WRAPPER_VERSION_FILE);
    let from_file = if version_file.is_file() {
        Some(
            fs::read_to_string(&version_file)
                .with_context(|| format!("reading {}", version_file.display()))?
                .trim()
                .to_string(),
        )
    } else {
        None
    };
    for (source, candidate) in [
        (WRAPPER_VERSION_FILE, from_file),
        ("wrapper.pinned_version", settings.pinned_version.clone()),
        ("min_version", settings.min_version.clone()),
    ] {
        if let Some(raw) = candidate {
            let version = SemVer::parse(&raw)
                .map_err(|error| anyhow::anyhow!("invalid {source} '{raw}': {error}"))?;
            return Ok(version.to_string());
        }
    }
    Ok(support::CLI_VERSION.to_string())
}

const POSIX_WRAPPER: &str = r#"#!/bin/sh
# Sker portable wrapper. Generated by `sker init --wrapper`; do not edit.
# Resolution: ./node_modules/.bin/sker -> PATH sker -> ~/.sker/cache/bin/v<version>/sker
set -eu

SKERW_VERSION='@@VERSION@@'
SKERW_POLICY='@@POLICY@@'
SKERW_RELEASE_URL='https://github.com/ai-timer/sker/releases/download'

skerw_fail() {
    printf 'skerw: %s\n' "$1" >&2
    exit 1
}

skerw_target() {
    skerw_os=$(uname -s)
    skerw_arch=$(uname -m)
    case "$skerw_os" in
        Darwin)
            case "$skerw_arch" in
                arm64 | aarch64) printf 'aarch64-apple-darwin' ;;
                x86_64) printf 'x86_64-apple-darwin' ;;
                *) return 1 ;;
            esac
            ;;
        Linux)
            skerw_libc='gnu'
            if [ -e "/lib/ld-musl-$skerw_arch.so.1" ] || ldd --version 2>&1 | grep -qi musl; then
                skerw_libc='musl'
            fi
            case "$skerw_arch" in
                aarch64 | arm64) printf 'aarch64-unknown-linux-%s' "$skerw_libc" ;;
                x86_64) printf 'x86_64-unknown-linux-%s' "$skerw_libc" ;;
                *) return 1 ;;
            esac
            ;;
        *) return 1 ;;
    esac
}

skerw_download() {
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        return 1
    fi
}

skerw_digest() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        return 1
    fi
}

skerw_hydrate() {
    skerw_triple=$(skerw_target) || return 1
    skerw_archive="sker-$skerw_triple.tar.xz"
    skerw_work=$(mktemp -d "${TMPDIR:-/tmp}/skerw.XXXXXX") || return 1
    if ! skerw_download "$SKERW_RELEASE_URL/v$SKERW_VERSION/$skerw_archive" "$skerw_work/$skerw_archive" \
        || ! skerw_download "$SKERW_RELEASE_URL/v$SKERW_VERSION/sha256.sum" "$skerw_work/sha256.sum"; then
        rm -rf "$skerw_work"
        return 1
    fi
    skerw_expected=$(awk -v name="$skerw_archive" '$2 == name { print $1; exit }' "$skerw_work/sha256.sum")
    if ! skerw_actual=$(skerw_digest "$skerw_work/$skerw_archive"); then
        rm -rf "$skerw_work"
        return 1
    fi
    if [ -z "$skerw_expected" ] || [ "$skerw_expected" != "$skerw_actual" ]; then
        rm -rf "$skerw_work"
        skerw_fail "sha256 verification failed for $skerw_archive; refusing to run an unverified binary"
    fi
    if ! (cd "$skerw_work" && tar -xJf "$skerw_archive" sker); then
        rm -rf "$skerw_work"
        return 1
    fi
    mkdir -p "$SKERW_CACHE"
    skerw_staged="$SKERW_CACHE/.sker.$$.tmp"
    if ! cp "$skerw_work/sker" "$skerw_staged"; then
        rm -rf "$skerw_work" "$skerw_staged"
        return 1
    fi
    chmod 755 "$skerw_staged"
    mv -f "$skerw_staged" "$SKERW_CACHE/sker"
    rm -rf "$skerw_work"
}

case "$0" in
    */*) skerw_script_dir=${0%/*} ;;
    *) skerw_script_dir='.' ;;
esac
skerw_repo_root=$(CDPATH='' cd "$skerw_script_dir/../.." && pwd)

if [ -x "$skerw_repo_root/node_modules/.bin/sker" ]; then
    exec "$skerw_repo_root/node_modules/.bin/sker" "$@"
fi

if command -v sker >/dev/null 2>&1; then
    exec sker "$@"
fi

SKERW_CACHE="${SKER_CACHE_HOME:-${HOME:-}/.sker}/cache/bin/v$SKERW_VERSION"
if [ -x "$SKERW_CACHE/sker" ]; then
    exec "$SKERW_CACHE/sker" "$@"
fi

if [ "${SKER_WRAPPER_NO_DOWNLOAD:-}" != '1' ] && skerw_hydrate; then
    exec "$SKERW_CACHE/sker" "$@"
fi

skerw_hint="sker $SKERW_VERSION not found; install it with: npm i -D @ai-timer/sker@$SKERW_VERSION"
if [ "${SKER_WRAPPER_POLICY:-$SKERW_POLICY}" = 'skip' ] && [ "${CI:-}" != 'true' ]; then
    printf 'skerw: %s (skipping per wrapper policy)\n' "$skerw_hint" >&2
    exit 0
fi
skerw_fail "$skerw_hint"
"#;

const WINDOWS_WRAPPER: &str = r#"@echo off
setlocal EnableExtensions
rem Sker portable wrapper. Generated by `sker init --wrapper`; do not edit.
rem Resolution: node_modules\.bin\sker -> PATH sker -> %USERPROFILE%\.sker\cache\bin\v<version>\sker.exe

set "SKERW_VERSION=@@VERSION@@"
set "SKERW_POLICY=@@POLICY@@"
set "SKERW_RELEASE_URL=https://github.com/ai-timer/sker/releases/download"
set "SKERW_ARCHIVE=sker-x86_64-pc-windows-msvc.zip"

set "SKERW_REPO=%~dp0..\.."
if exist "%SKERW_REPO%\node_modules\.bin\sker.cmd" goto :npm_cmd
if exist "%SKERW_REPO%\node_modules\.bin\sker.exe" goto :npm_exe

where sker >nul 2>&1
if not errorlevel 1 goto :path

if not defined SKER_CACHE_HOME set "SKER_CACHE_HOME=%USERPROFILE%\.sker"
set "SKERW_BIN=%SKER_CACHE_HOME%\cache\bin\v%SKERW_VERSION%"
if exist "%SKERW_BIN%\sker.exe" goto :cache

if "%SKER_WRAPPER_NO_DOWNLOAD%"=="1" goto :missing
powershell -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; $tmp=Join-Path $env:TEMP ('skerw-'+[guid]::NewGuid().ToString('N')); New-Item -ItemType Directory -Path $tmp | Out-Null; try { $archive=Join-Path $tmp '%SKERW_ARCHIVE%'; Invoke-WebRequest -Uri '%SKERW_RELEASE_URL%/v%SKERW_VERSION%/%SKERW_ARCHIVE%' -OutFile $archive; $sums=Join-Path $tmp 'sha256.sum'; Invoke-WebRequest -Uri '%SKERW_RELEASE_URL%/v%SKERW_VERSION%/sha256.sum' -OutFile $sums; $expected=((Get-Content $sums | Where-Object { $_ -like '*%SKERW_ARCHIVE%' } | Select-Object -First 1) -split '\s+')[0]; $actual=(Get-FileHash -Algorithm SHA256 $archive).Hash.ToLowerInvariant(); if (-not $expected -or $expected.ToLowerInvariant() -ne $actual) { throw 'sha256 verification failed' }; Expand-Archive -Path $archive -DestinationPath $tmp -Force; New-Item -ItemType Directory -Path '%SKERW_BIN%' -Force | Out-Null; $staged=Join-Path '%SKERW_BIN%' ('.sker.'+$PID+'.tmp'); Copy-Item (Join-Path $tmp 'sker.exe') $staged; Move-Item -Force $staged (Join-Path '%SKERW_BIN%' 'sker.exe') } finally { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue }"
if errorlevel 1 goto :missing
if not exist "%SKERW_BIN%\sker.exe" goto :missing

:cache
"%SKERW_BIN%\sker.exe" %*
exit /b %ERRORLEVEL%

:npm_cmd
call "%SKERW_REPO%\node_modules\.bin\sker.cmd" %*
exit /b %ERRORLEVEL%

:npm_exe
"%SKERW_REPO%\node_modules\.bin\sker.exe" %*
exit /b %ERRORLEVEL%

:path
sker %*
exit /b %ERRORLEVEL%

:missing
set "SKERW_EFFECTIVE_POLICY=%SKER_WRAPPER_POLICY%"
if not defined SKERW_EFFECTIVE_POLICY set "SKERW_EFFECTIVE_POLICY=%SKERW_POLICY%"
if /I "%SKERW_EFFECTIVE_POLICY%"=="skip" if /I not "%CI%"=="true" (
    echo skerw: sker %SKERW_VERSION% not found; skipping per wrapper policy 1>&2
    exit /b 0
)
echo skerw: sker %SKERW_VERSION% not found; install it with: npm i -D @ai-timer/sker@%SKERW_VERSION% 1>&2
exit /b 1
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn workspace(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sker-init-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create workspace");
        fs::canonicalize(&root).expect("canonical workspace")
    }

    #[cfg(unix)]
    fn write_executable(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        fs::write(path, body).expect("write executable");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[cfg(unix)]
    fn run_wrapper(wrapper: &Path, home: &Path, env: &[(&str, &str)]) -> std::process::Output {
        let mut command = Command::new("/bin/sh");
        command.arg(wrapper).arg("--version");
        // An empty PATH keeps a globally installed `sker` from short-circuiting
        // the tier under test.
        command
            .env_clear()
            .env("HOME", home)
            .env("PATH", home.join("no-bin"));
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().expect("run wrapper")
    }

    #[test]
    fn init_with_presets_imports_detected_language_rules() {
        let repo = workspace("presets");
        fs::write(repo.join("go.mod"), "module example.com/app\n\ngo 1.22\n").unwrap();

        run(&repo, &["universal".into()], false, true, false).unwrap();

        assert!(repo.join(".sker.yaml").exists());
        assert!(repo.join(".sker/bundle.rkyv").exists());
        assert!(
            repo.join(".sker/rules/go.no-http-default-get.yaml")
                .exists()
        );
        assert!(repo.join(".sker/rules/go.no-exec-shell-c.yaml").exists());
        assert!(
            repo.join(".sker/rules/go.no-tls-insecure-skip-verify.yaml")
                .exists()
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn init_ecosystem_profile_detects_npm_and_hook_managers() {
        let repo = workspace("ecosystem");
        fs::write(
            repo.join("package.json"),
            r#"{"name":"app","devDependencies":{"@ai-timer/sker":"^0.3.0"}}"#,
        )
        .unwrap();
        fs::write(repo.join("pyproject.toml"), "[project]\nname = \"app\"\n").unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
        fs::create_dir_all(repo.join(".husky")).unwrap();
        fs::write(repo.join("lefthook.yml"), "pre-push:\n  commands: {}\n").unwrap();
        fs::write(repo.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();

        let profile = EcosystemProfile::detect(&repo).unwrap();
        assert!(profile.has_package_json);
        assert!(profile.uses_npm_sker);
        assert!(profile.has_pyproject_toml);
        assert!(profile.has_cargo_toml);
        assert!(!profile.has_wrapper);
        assert_eq!(
            profile.hook_managers,
            vec![
                HookManager::Husky,
                HookManager::Lefthook,
                HookManager::PreCommit
            ]
        );
        assert_eq!(
            LaunchCommand::resolve(&profile).line("check"),
            "npx --no-install sker check"
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn init_launch_command_falls_back_to_wrapper_then_bare_sker() {
        let mut profile = EcosystemProfile::default();
        assert_eq!(LaunchCommand::resolve(&profile).line("hook"), "sker hook");
        assert_eq!(
            LaunchCommand::resolve(&profile).mcp_entry(),
            serde_json::json!({"command":"sker","args":["mcp"]})
        );

        profile.has_wrapper = true;
        assert_eq!(
            LaunchCommand::resolve(&profile).line("hook"),
            ".sker/bin/skerw hook"
        );

        profile.uses_npm_sker = true;
        assert_eq!(
            LaunchCommand::resolve(&profile).mcp_entry(),
            serde_json::json!({"command":"npx","args":["--no-install","sker","mcp"]})
        );
    }

    #[test]
    fn init_git_hooks_prefer_shareable_hook_manager_over_git_hooks() {
        let repo = workspace("husky");
        fs::create_dir_all(repo.join(".husky")).unwrap();
        let profile = EcosystemProfile::detect(&repo).unwrap();
        let launch = LaunchCommand::resolve(&profile);

        install_shared_git_hooks(&repo, &profile, &launch).unwrap();

        let hook = fs::read_to_string(repo.join(".husky/pre-commit")).unwrap();
        assert!(hook.contains("sker check"), "{hook}");
        assert!(!repo.join(".git/hooks/pre-commit").exists());

        // Re-running keeps exactly one managed block.
        install_shared_git_hooks(&repo, &profile, &launch).unwrap();
        let hook = fs::read_to_string(repo.join(".husky/pre-commit")).unwrap();
        assert_eq!(hook.matches(SHELL_START).count(), 1);

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn init_lefthook_integration_appends_when_pre_commit_is_unclaimed() {
        let repo = workspace("lefthook");
        fs::write(repo.join("lefthook.yml"), "pre-push:\n  commands: {}\n").unwrap();
        let profile = EcosystemProfile::detect(&repo).unwrap();
        let launch = LaunchCommand::resolve(&profile);

        install_shared_git_hooks(&repo, &profile, &launch).unwrap();

        let content = fs::read_to_string(repo.join("lefthook.yml")).unwrap();
        let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&content).unwrap();
        assert_eq!(
            parsed["pre-commit"]["commands"]["sker-check"]["run"],
            "sker check"
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn wrapper_generates_posix_and_windows_entrypoints() {
        let repo = workspace("wrapper-paths");
        let install = install_wrapper(&repo).unwrap();

        assert_eq!(install.pinned_version, support::CLI_VERSION);
        assert_eq!(install.policy, WrapperMissingPolicy::Strict);
        let posix = fs::read_to_string(&install.posix).unwrap();
        let windows = fs::read_to_string(&install.windows).unwrap();
        for tier in [
            "node_modules/.bin/sker",
            "command -v sker",
            "cache/bin/v$SKERW_VERSION",
        ] {
            assert!(posix.contains(tier), "posix wrapper missing {tier}");
        }
        for tier in [
            "node_modules\\.bin\\sker.cmd",
            "where sker",
            "cache\\bin\\v%SKERW_VERSION%",
        ] {
            assert!(windows.contains(tier), "windows wrapper missing {tier}");
        }
        assert!(posix.contains("sha256"));
        assert!(windows.contains("Get-FileHash"));
        assert!(!posix.contains("@@VERSION@@"));
        assert!(!windows.contains("@@POLICY@@"));

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn wrapper_pins_version_file_and_configured_policy() {
        let repo = workspace("wrapper-config");
        fs::write(repo.join(WRAPPER_VERSION_FILE), "0.9.1\n").unwrap();
        fs::write(
            repo.join(".sker.yaml"),
            "schema_version: sker.config/v1\nwrapper:\n  missing_policy: skip\n",
        )
        .unwrap();

        let install = install_wrapper(&repo).unwrap();
        assert_eq!(install.pinned_version, "0.9.1");
        assert_eq!(install.policy, WrapperMissingPolicy::Skip);
        assert!(
            fs::read_to_string(&install.posix)
                .unwrap()
                .contains("SKERW_POLICY='skip'")
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn wrapper_rejects_an_unknown_missing_policy() {
        let repo = workspace("wrapper-policy");
        fs::write(
            repo.join(".sker.yaml"),
            "schema_version: sker.config/v1\nwrapper:\n  missing_policy: maybe\n",
        )
        .unwrap();

        let error = install_wrapper(&repo).expect_err("unknown policy must fail closed");
        assert!(format!("{error:#}").contains("maybe"));

        let _ = fs::remove_dir_all(&repo);
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_script_is_valid_posix_sh() {
        let repo = workspace("wrapper-syntax");
        let install = install_wrapper(&repo).unwrap();

        let output = Command::new("/bin/sh")
            .arg("-n")
            .arg(&install.posix)
            .output()
            .expect("run sh -n");
        assert!(
            output.status.success(),
            "sh -n rejected the wrapper: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_prefers_the_repository_local_npm_binary() {
        let repo = workspace("wrapper-npm");
        let install = install_wrapper(&repo).unwrap();
        write_executable(
            &repo.join("node_modules/.bin/sker"),
            "#!/bin/sh\necho \"npm-sker $*\"\n",
        );

        let output = run_wrapper(&install.posix, &repo, &[]);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "npm-sker --version"
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_falls_back_to_the_versioned_cache() {
        let repo = workspace("wrapper-cache");
        let home = workspace("wrapper-cache-home");
        let install = install_wrapper(&repo).unwrap();
        write_executable(
            &home
                .join(".sker/cache/bin")
                .join(format!("v{}", install.pinned_version))
                .join("sker"),
            "#!/bin/sh\necho \"cached-sker $*\"\n",
        );

        let output = run_wrapper(&install.posix, &home, &[]);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "cached-sker --version"
        );

        let _ = fs::remove_dir_all(&repo);
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_blocks_by_default_and_skips_only_outside_ci() {
        let repo = workspace("wrapper-missing");
        let home = workspace("wrapper-missing-home");
        let install = install_wrapper(&repo).unwrap();

        let blocked = run_wrapper(&install.posix, &home, &[("SKER_WRAPPER_NO_DOWNLOAD", "1")]);
        assert_eq!(blocked.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&blocked.stderr);
        assert!(stderr.contains("npm i -D @ai-timer/sker"), "{stderr}");
        assert_eq!(stderr.trim().lines().count(), 1, "{stderr}");

        let skipped = run_wrapper(
            &install.posix,
            &home,
            &[
                ("SKER_WRAPPER_NO_DOWNLOAD", "1"),
                ("SKER_WRAPPER_POLICY", "skip"),
            ],
        );
        assert_eq!(skipped.status.code(), Some(0));

        let in_ci = run_wrapper(
            &install.posix,
            &home,
            &[
                ("SKER_WRAPPER_NO_DOWNLOAD", "1"),
                ("SKER_WRAPPER_POLICY", "skip"),
                ("CI", "true"),
            ],
        );
        assert_eq!(in_ci.status.code(), Some(1));

        let _ = fs::remove_dir_all(&repo);
        let _ = fs::remove_dir_all(&home);
    }
}
