**English** | [简体中文](zh-CN/quickstart.md)

# Quickstart Guide (5 Minutes)

Welcome to **Sker**! This guide walks you through adding Sker negative-knowledge guardrails and agent compliance gates to a new or existing repository in 5 minutes.

---

## 1. Install Sker CLI

> The installers below track the `v0.2.1` release, including 7 language preset packs, rule preview/selective import, remote playbook sync, deterministic rule capture, hybrid retrieval, HTTP MCP, PostToolUse micro-checks, and governance workflows. See [CHANGELOG.md](../CHANGELOG.md).

### Option 1: Official Shell Installer (Recommended)
For macOS and Linux (x86_64 and Apple Silicon / ARM64):

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.sh | sh
```
> Installs the prebuilt binary to `~/.cargo/bin/sker`. Ensure `~/.cargo/bin` is on your `PATH`.

### Option 2: Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

### Option 3: Build from Source
Requires Rust 1.85+ (Edition 2024):
```bash
git clone https://github.com/ai-timer/sker.git
cd sker
cargo install --path crates/sker-cli
```

Verify installation:
```bash
sker --version
```

---

## 2. Initialize Repository (`sker init`)

Run initialization from your project root:

```bash
cd /path/to/your/project
sker init
# Or auto-import starter preset rules for detected languages:
sker init --with-presets
```

`sker init` automatically:
1. **Detects Languages**: Identifies project languages (Go, TypeScript/JavaScript, Python, Rust, Java, SQL, Dockerfile, HCL).
2. **Generates Minimal Cross-Platform Config**: Creates `.sker.yaml`, `.sker/rules/`, and a bounded `AGENTS.md` managed block (< 300 tokens).
3. **Updates `.gitignore` Idempotently**: Ignores rebuildable caches and temporary reports (`.sker/bundle.*`, `.sker/cache/`, `.sker/tmp/`, `.sker/check.json`, `.sker/report.json`, `*.sarif`, `sker-report.json`, `sker-check-report.json`); **never ignores `.sker/credential.json`** (agent PR credentials must be committable for CI).
4. **Compiles Initial Bundle**: Generates `.sker/bundle.rkyv` so `sker check` and `sker doctor` work immediately.

**Restrained Integration**: Host-specific files (`.claude/`, `.codex/`, `.codebuddy/`, `.cursor/`, `.agent/`) are only written if those directories already exist in the repository. Tools detected only in `$HOME` produce a helpful `hint` without polluting the repo. You can also opt in explicitly:

```bash
sker init --agent claude,codebuddy   # Enable specific integrations
sker agent add cursor                # Add later on demand
sker init --git-hooks                # Install pre-commit fallback hook
```

---

## 3. Environment & Health Diagnostics (`sker doctor`)

Verify Git, compiler, and rule bundle readiness:

```bash
sker doctor
```

Expected output in a fresh `universal` repository (exit code 0):
```text
PASS bundle hash
PASS AGENTS.md managed block <= 300 tokens
SKIP optional universal MCP (.mcp.json not present; run 'sker agent add universal' if using an MCP client)
SKIP optional Ledger: SKER_LEDGER_URL not configured
```

---

## 4. Freeze Legacy Debt (`sker baseline`)

If onboarding an existing codebase with legacy violations, freeze them once so daily checks only evaluate new/changed lines:

```bash
# Scan repository and snapshot .sker/baseline.json
sker baseline freeze

# Inspect frozen entries
sker baseline list

# Prune resolved entries as code is refactored
sker baseline prune
```

> **Note**: Baselines anchor to AST nodes and normalized snippets—**line-number shifts or formatting changes do not invalidate baselines**.

---

## 5. Incremental Local Check (`sker check`)

After editing code, scan your workspace changes in milliseconds:

```bash
# Checks staged + unstaged + untracked files (falls back to parent..HEAD when clean)
sker check
```

Query relevant rules before planning a change:
```bash
sker consult "use raw sql query" src/database/
```

---

## 6. GitHub Actions CI Gate

Create `.github/workflows/sker.yml`:

```yaml
name: Sker Governance Gate

on:
  pull_request:
    branches: [main, master]

permissions:
  contents: read
  pull-requests: write   # Render idempotent PR compliance matrix comments
  issues: write
  security-events: write # Upload SARIF to GitHub Code Scanning

jobs:
  sker-check:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout code
        uses: actions/checkout@v4
        with:
          fetch-depth: 0 # Fetch full history for accurate incremental diff

      - name: Run Sker Governance Gate
        uses: ai-timer/sker/action@v0.2.1
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

Next steps:
- [Writing Rules & Fixtures](writing-rules.md)
- [Presets & Ecosystem](presets-and-ecosystem.md)
- [Agent Integration](agent-integration.md)
