use clap::{Parser, Subcommand};
use std::path::PathBuf;

pub mod commands;

pub use commands::run;

#[derive(Parser, Debug)]
#[command(
    name = "sker",
    version,
    about = "Offline-first negative knowledge guardrails and compliance compiler for AI agents"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    #[command(about = "Compile rules into an immutable bundle and rkyv cache")]
    Compile {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(long, help = "Path to playbook directory or manifest (overrides repo)")]
        playbook: Option<PathBuf>,

        #[arg(
            long,
            help = "Output directory for compiled bundle [default: <repo>/.sker]"
        )]
        out: Option<PathBuf>,

        #[arg(
            long = "update-lock",
            help = "Update or generate .sker.lock for federated rule sources"
        )]
        update_lock: bool,

        #[arg(
            long,
            help = "Read-only drift gate: exit 0 when fresh, 1 on drift, 2 on invalid workspace"
        )]
        check: bool,
    },

    #[command(about = "Synchronize configured remote rule sources and update .sker.lock")]
    Sync {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Manage local Sker caches")]
    Cache {
        #[command(subcommand)]
        operation: CacheCommand,

        #[arg(
            long,
            default_value = ".",
            global = true,
            help = "Path to target repository root"
        )]
        repo: PathBuf,
    },

    #[command(about = "Capture a deterministic rule candidate from a code snippet")]
    Capture {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(long, help = "Source file path, relative to the repository")]
        source: Option<PathBuf>,

        #[arg(long, help = "Base Git revision when capturing a diff")]
        before: Option<String>,

        #[arg(long, help = "Head Git revision when capturing a diff")]
        after: Option<String>,

        #[arg(
            long = "message",
            alias = "intent",
            help = "Natural language rule intent"
        )]
        intent: Option<String>,

        #[arg(long, help = "Source language (inferred from --source when omitted)")]
        language: Option<String>,

        #[arg(long, default_value = "forbid", value_parser = ["forbid", "require"])]
        expected: String,

        #[arg(long, help = "Optional rule domain")]
        domain: Option<String>,

        #[arg(long, help = "Optional rule title")]
        title: Option<String>,

        #[arg(long, value_delimiter = ',', help = "Optional rule synonyms")]
        synonyms: Vec<String>,

        #[arg(long, help = "Preview the candidate without writing a proposal")]
        dry_run: bool,
    },

    #[command(about = "Run incremental rule analysis on git diff lines")]
    Check {
        #[arg(
            long,
            help = "Path to verified compiled bundle archive (.rkyv), or directory"
        )]
        bundle: Option<PathBuf>,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(long, help = "Enable strict authoritative CI recomputation mode")]
        ci: bool,

        #[arg(
            long,
            requires = "ci",
            help = "Path to write SARIF 2.1.0 diagnostic output"
        )]
        sarif: Option<PathBuf>,

        #[arg(long, requires = "ci", help = "Path to write CheckReport JSON report")]
        json: Option<PathBuf>,

        #[arg(long, help = "Target base Git revision to diff against")]
        base: Option<String>,

        #[arg(
            long,
            help = "Path to agent credential file [default: .sker/credential.json]"
        )]
        credential: Option<PathBuf>,

        #[arg(
            long = "no-auto-compile",
            help = "Never rebuild a stale bundle implicitly; fail with exit code 2 instead"
        )]
        no_auto_compile: bool,
    },

    #[command(about = "Retrieve applicable rules by intent and target paths")]
    Consult {
        #[arg(
            long,
            help = "Path to verified compiled bundle archive (.rkyv), or directory"
        )]
        bundle: Option<PathBuf>,

        #[arg(long, help = "Natural language description of proposed code changes")]
        intent: Option<String>,

        #[arg(
            long = "paths",
            value_delimiter = ',',
            help = "Target file or directory paths to be modified"
        )]
        named_paths: Vec<String>,

        #[arg(help = "Natural language description (positional fallback)")]
        pos_intent: Option<String>,

        #[arg(help = "Target file or directory paths (positional fallback)")]
        pos_paths: Vec<String>,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(
            long = "no-auto-compile",
            help = "Never rebuild a stale bundle implicitly; fail with exit code 2 instead"
        )]
        no_auto_compile: bool,
    },

    #[command(about = "Full-text rule search by keyword or tag")]
    Search {
        #[arg(
            long,
            help = "Path to verified compiled bundle archive (.rkyv), or directory"
        )]
        bundle: Option<PathBuf>,

        #[arg(long, help = "Search query string or tag keyword")]
        query: Option<String>,

        #[arg(help = "Search query string (positional fallback)")]
        pos_query: Option<String>,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(
            long = "no-auto-compile",
            help = "Never rebuild a stale bundle implicitly; fail with exit code 2 instead"
        )]
        no_auto_compile: bool,
    },

    #[command(about = "Generate BLAKE3 compliance credential for agent diffs")]
    Attest {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(
            long,
            default_value = "[]",
            help = "JSON array of semantic verdicts: '[{\"rule_id\":\"...\",\"state\":\"comply\",\"declaration\":\"...\"}]'"
        )]
        semantic: String,

        #[arg(long, help = "Path to write the generated credential file")]
        output: Option<PathBuf>,
    },

    #[command(
        about = "Verify an agent credential against a CheckReport using built-in BLAKE3 (no external b3sum)"
    )]
    VerifyCredential {
        #[arg(
            long,
            default_value = ".sker/credential.json",
            help = "Path to the agent credential file"
        )]
        credential: PathBuf,

        #[arg(
            long,
            default_value = "sker-check-report.json",
            help = "Path to the recomputed CheckReport JSON"
        )]
        report: PathBuf,

        #[arg(long, help = "Escalation adjudications: @path or inline JSON")]
        adjudications: Option<String>,

        #[arg(long, help = "Pull request context: @path or inline JSON")]
        pr_context: Option<String>,
    },

    #[command(about = "Propose a new rule entry from incident rationale")]
    Propose {
        #[arg(help = "Path to draft rule entry YAML file")]
        entry: PathBuf,

        #[arg(help = "Incident rationale or motivation for proposing this rule")]
        rationale: String,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Shadow replay active rules over historical git commits")]
    Replay {
        #[arg(help = "Starting commit hash or git reference")]
        from: String,

        #[arg(help = "Ending commit hash or git reference")]
        to: String,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Initialize Sker configuration and agent guides")]
    Init {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(
            long = "agent",
            value_delimiter = ',',
            help = "Agent integrations to enable (e.g. claude,codex,codebuddy)"
        )]
        agents: Vec<String>,

        #[arg(
            long = "git-hooks",
            help = "Install a pre-commit hook running sker check"
        )]
        git_hooks: bool,

        #[arg(
            long = "with-presets",
            help = "Automatically import starter preset rules for detected languages"
        )]
        with_presets: bool,

        #[arg(
            long,
            help = "Generate the portable .sker/bin/skerw + .sker/bin/skerw.cmd launcher pair"
        )]
        wrapper: bool,
    },

    #[command(about = "Manage embedded rule templates")]
    Rule {
        #[command(subcommand)]
        operation: RuleCommand,

        #[arg(
            long,
            default_value = ".",
            global = true,
            help = "Path to target repository root"
        )]
        repo: PathBuf,
    },

    #[command(about = "Manage embedded rule template packs", alias = "rule-template")]
    Preset {
        #[command(subcommand)]
        operation: TemplateCommand,

        #[arg(
            long,
            default_value = ".",
            global = true,
            help = "Path to target repository root"
        )]
        repo: PathBuf,
    },

    #[command(about = "Manage the pinned local vector model")]
    Model {
        #[command(subcommand)]
        operation: ModelCommand,
    },

    #[command(about = "Manage declarative agent integrations")]
    Agent {
        #[command(subcommand)]
        operation: AgentCommand,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Diagnose git repository, rules, and agent configuration")]
    Doctor {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Synchronize governance candidates from Ledger health evidence")]
    Governance {
        #[command(subcommand)]
        operation: GovernanceCommand,
    },

    #[command(about = "Manage legacy violation baseline snapshots")]
    Baseline {
        #[command(subcommand)]
        operation: BaselineCommand,

        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,
    },

    #[command(about = "Start Model Context Protocol (MCP) server over stdio or Streamable HTTP")]
    Mcp {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(long, help = "Bind address for stateless Streamable HTTP mode")]
        http: Option<String>,

        #[arg(long, help = "Optional Bearer token required by HTTP clients")]
        token: Option<String>,

        #[arg(
            long,
            value_delimiter = ',',
            help = "Additional allowed HTTP Host values"
        )]
        allowed_hosts: Vec<String>,

        #[arg(
            long = "no-auto-compile",
            help = "Never rebuild a stale bundle implicitly; fail with exit code 2 instead"
        )]
        no_auto_compile: bool,
    },

    #[command(about = "Execute tool-use / pre-save interception hook")]
    Hook {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(
            long,
            value_parser = ["pre-tool-use", "post-tool-use"],
            help = "Hook event to handle"
        )]
        event: Option<String>,

        #[arg(value_name = "EVENT", value_parser = ["pre-tool-use", "post-tool-use"])]
        pos_event: Option<String>,

        #[arg(
            long,
            help = "Exit with code 1 if deterministic BLOCK rules are violated"
        )]
        hard_block: bool,

        #[arg(
            long,
            value_name = "MS",
            default_value_t = 30,
            help = "Post-tool-use microcheck watchdog budget in milliseconds"
        )]
        budget_ms: u64,

        #[arg(
            long = "no-auto-compile",
            help = "Never rebuild a stale bundle implicitly; fail with exit code 2 instead"
        )]
        no_auto_compile: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum CacheCommand {
    #[command(about = "Remove cached archives not referenced by .sker.lock")]
    Prune,
}

#[derive(Subcommand, Debug)]
pub enum RuleCommand {
    #[command(about = "List or import canonical rule templates")]
    Template {
        #[command(subcommand)]
        operation: TemplateCommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum TemplateCommand {
    #[command(about = "List embedded rule template packs")]
    List,

    #[command(about = "Show rules, rationale, YAML, and fixtures for a template pack")]
    Show {
        #[arg(help = "Template pack id (go, python, typescript, java, sql, dockerfile, hcl)")]
        pack: String,

        #[arg(help = "Optional specific rule id to inspect")]
        rule_id: Option<String>,

        #[arg(long, help = "Include full YAML rule definitions")]
        yaml: bool,

        #[arg(long, help = "Include positive and negative fixture source code")]
        fixtures: bool,
    },

    #[command(about = "Import a rule template pack into the repository")]
    Import {
        #[arg(
            help = "Template pack id (go, python, typescript, java, sql, dockerfile, hcl, or 'all' with --from)"
        )]
        pack: String,

        #[arg(
            long = "conflict",
            alias = "on-conflict",
            default_value = "skip",
            value_parser = ["skip", "rename"],
            help = "How to handle an existing rule id"
        )]
        conflict: String,

        #[arg(
            long = "only",
            value_delimiter = ',',
            help = "Comma-separated rule IDs to import"
        )]
        only: Option<Vec<String>>,

        #[arg(
            long = "dry-run",
            help = "Preview import without writing files to disk"
        )]
        dry_run: bool,

        #[arg(
            long = "from",
            help = "Import from a local playbook directory or HTTPS/tar.gz archive"
        )]
        from: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModelCommand {
    #[command(about = "Download and verify the release-pinned vector model")]
    Download {
        #[arg(default_value = sker_schema::DEFAULT_MODEL_ID)]
        model: String,

        #[arg(
            long,
            help = "Override the model weights URL (SHA-256 remains release-pinned)"
        )]
        url: Option<String>,
    },

    #[command(about = "Report local vector model integrity status")]
    Status,
}

#[derive(Subcommand, Debug)]
pub enum BaselineCommand {
    #[command(about = "Snapshot current workspace violations into .sker/baseline.json")]
    Freeze,

    #[command(about = "Display active baseline debt exemptions and stable anchors")]
    List,

    #[command(about = "Re-evaluate and migrate baseline anchors against updated source code")]
    Update,

    #[command(about = "Prune resolved baseline items that no longer trigger violations")]
    Prune,
}

#[derive(Subcommand, Debug)]
pub enum GovernanceCommand {
    #[command(about = "Fetch Ledger health notices and open candidate Playbook PRs")]
    Sync {
        #[arg(long, default_value = ".", help = "Path to target repository root")]
        repo: PathBuf,

        #[arg(long, help = "Ledger base URL (or SKER_LEDGER_URL)")]
        ledger_url: Option<String>,

        #[arg(
            long,
            help = "Playbook repository, such as owner/repo (or SKER_PLAYBOOK_REPO)"
        )]
        playbook_repo: Option<String>,

        #[arg(long, help = "Report candidate updates without writing or opening PRs")]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum AgentCommand {
    #[command(about = "List built-in agent presets and enabled integrations")]
    List,

    #[command(about = "Enable a preset or custom agent integration")]
    Add {
        #[arg(help = "Preset name, or 'custom' for a declarative integration")]
        name: String,

        #[arg(long = "name", help = "Custom integration name (with 'custom')")]
        custom_name: Option<String>,

        #[arg(long = "rules-file", help = "Custom rules file path (with 'custom')")]
        rules_file: Option<String>,

        #[arg(
            long = "mcp-file",
            help = "Custom MCP config file path (with 'custom')"
        )]
        mcp_file: Option<String>,
    },

    #[command(about = "Disable an agent integration in .sker.yaml")]
    Remove {
        #[arg(help = "Agent integration name")]
        name: String,
    },

    #[command(about = "Print a generic mcpServers JSON snippet for any MCP tool")]
    McpConfig,
}
