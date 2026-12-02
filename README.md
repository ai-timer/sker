**English** | [简体中文](README.zh-CN.md)

# Sker

> **Offline-first negative knowledge guardrails and auditable compliance compiler for AI coding agents.**

[![CI](https://github.com/ai-timer/sker/actions/workflows/ci.yml/badge.svg)](https://github.com/ai-timer/sker/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ai-timer/sker?include_prereleases)](https://github.com/ai-timer/sker/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

---

## Documentation

| Guide | Overview |
| :--- | :--- |
| 🚀 **[Quickstart](docs/quickstart.md)** | Onboard a new or existing repository in 5 minutes |
| ✍️ **[Writing Rules](docs/writing-rules.md)** | AST syntax rules, semantic rules, mandatory fixtures, and anti-poisoning |
| 🧩 **[Presets & Ecosystem](docs/presets-and-ecosystem.md)** | 7 language packs (21 rules), `extends` vs `rule template import --from`, and shared playbooks |
| 🤖 **[Agent Integration](docs/agent-integration.md)** | Codex / Claude Code / Antigravity / Cursor / CodeBuddy integration, MCP tools, and hooks |
| 🛡️ **[CI & Audit](docs/ci-and-audit.md)** | GitHub Composite Action, SARIF reporting, and human-agent hybrid adjudication |
| 📊 **[Ledger & Telemetry](docs/ledger-and-telemetry.md)** | **Optional**: GHCR image deployment, CLI/CI telemetry, and SNR rule health governance |
| ⬆️ **[Upgrading](docs/upgrading.md)** | CLI upgrades, Ledger container & DB migrations, and repository refresh checklist |
| 📖 **[CLI Reference](docs/cli-reference.md)** | Full CLI commands, flags, remote sync, HTTP MCP, hooks, and config reference |

---

## What is Sker?

AI coding agents accelerate development, but they often lack repository-specific context and repeatedly violate team architectural redlines or repeat historical incidents. Stuffing long prompts causes context bloat and instruction drift as rulebooks grow.

**Sker** compiles your team's "negative knowledge" (*what NOT to do*) into an offline-first, machine-enforceable bundle. Its layered guardrail design keeps resident agent context at **$O(1)$ even with 500+ rules**, while providing tamper-evident BLAKE3 credentials for CI auditability.

### Core Architecture
1. **O(1) Context Retrieval (`L1`)**: Built-in Tantivy BM25 index (with optional hybrid vector retrieval). Agents call `sker consult` or MCP `sker_consult` before editing to retrieve only relevant rules.
2. **Pre/Post-Write Hook Guardrails (`L2`)**: Millisecond-level incremental diff & `ast-grep` structural checks via `sker check` and `sker hook` before/after agent edits.
3. **Authoritative CI Gate (`L3`)**: The GitHub Action independently recomputes `git diff` and AST checks against authoritative playbooks, never trusting client-side verdicts.

---

## Quick Install

### Option 1: Official Shell Installer (macOS & Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.sh | sh
```

### Option 2: Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

> These installers track the `v0.2.1` release, including 7 language preset packs, rule preview/selective import, remote playbook sync, deterministic rule capture, hybrid retrieval, HTTP MCP, PostToolUse micro-checks, and governance workflows. See [CHANGELOG.md](CHANGELOG.md).

### Build from Source
```bash
cargo build --release -p sker
./target/release/sker --version
```

---

## 5-Minute Walkthrough

```bash
# 1. Initialize Sker in your repository (creates .sker.yaml, AGENTS.md block, and initial bundle)
#    Use --with-presets to auto-import starter rules for detected languages
sker init --with-presets

# 2. Verify environment readiness
sker doctor

# 3. Freeze existing code debt (daily checks focus only on incremental git diff)
sker baseline freeze

# 4. Run local incremental check
sker check

# 5. Query relevant guardrails before making changes
sker consult "use raw sql query" src/db/

# 6. Enable additional agent integrations as needed
sker agent list
sker agent add claude
```

---

## CI Gate Integration (GitHub Action)

Add the official Composite Action in `.github/workflows/sker.yml`:

```yaml
name: Sker Governance Gate

on:
  pull_request:
    branches: [main]

permissions:
  contents: read
  pull-requests: write   # Idempotent PR compliance matrix comments
  issues: write
  security-events: write # Upload SARIF to GitHub Code Scanning

jobs:
  sker-check:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - name: Run Sker CI Check
        uses: ai-timer/sker/action@v0.2.1
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

---

## Optional: Sker Ledger Telemetry Dashboard

**Sker Ledger is an optional team-level telemetry and governance dashboard** distributed as a public GHCR image `ghcr.io/ai-timer/sker-ledger`. **Using `sker` CLI and the GitHub Action CI gate requires zero Ledger or PostgreSQL deployment**—local checks, credential verification, and CI blocking work standalone, and telemetry reporting is fail-open.

To deploy the dashboard without cloning the Rust repository, download the Compose files directly:

```bash
mkdir -p sker-ledger && cd sker-ledger
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.2.1/apps/sker-ledger/docker-compose.yml
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.2.1/apps/sker-ledger/.env.example
cp .env.example .env        # Edit and set LEDGER_BEARER_TOKEN
docker compose up -d        # Pulls public image ghcr.io/ai-timer/sker-ledger:v0.2.1
# Dashboard: http://localhost:8080/dashboard
```

> **Note**: Sker Ledger requires PostgreSQL 16+. Do not start `ghcr.io/ai-timer/sker-ledger` in Docker Desktop as a standalone container without setting `DATABASE_URL`.

See **[Ledger & Telemetry](docs/ledger-and-telemetry.md)** for full details.

---

## Development & Testing

```bash
git clone https://github.com/ai-timer/sker.git
cd sker
cargo install --path crates/sker-cli
cargo test --workspace
```

See **[CONTRIBUTING.md](CONTRIBUTING.md)** for contribution guidelines.

---

## License

Licensed under the [Apache License 2.0](LICENSE).
