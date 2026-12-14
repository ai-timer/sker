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

## What's New in v0.3.0

- **Transparent Auto-Compile**: `check`, `consult`, `search`, `hook`, and `mcp` compare a source fingerprint (`.sker.yaml` chain + `.sker.lock` + `.sker/rules/**` + `.sker/detectors/**`) against the compiled bundle and silently rebuild `.sker/bundle.rkyv` when it is missing or stale. Concurrent processes serialize on `.sker/.compile.lock`, and rebuilds never touch Git-tracked `AGENTS.md` / `SKILL.md`.
- **Read-only CI gate**: `sker compile --check` verifies bundle freshness and projection drift without writing anything (exit `0` / `1` / `2`); `--no-auto-compile` disables implicit rebuilds for strict read-only pipelines.
- **Version safety**: `.sker/bundle.rkyv` carries a 16-byte magic/schema header (legacy v0.2 caches are rebuilt safely instead of failing with `corrupt bundle archive`), and `min_version` in `.sker.yaml` or a `.sker-version` file blocks outdated binaries with an explicit upgrade message.
- **Monorepo-ready**: without `--repo`, Sker discovers the nearest `.sker.yaml` by walking upward to the `.git` boundary, stores the bundle in that active root, and inherits ancestor rules without allowing sub-packages to downgrade ancestor `BLOCK` rules.
- **Zero-friction distribution**: zero-script npm packages, prebuilt PyPI wheels, `cargo-binstall` metadata, `mise` version pinning, and the portable `.sker/bin/skerw` wrapper with a unified MCP/Hook resolution chain.

---

## Quick Install

> Every channel below ships the same `v0.3.0` binaries. npm and PyPI artifacts are packed from the verified GitHub Release archives of the same version, so their binaries match the release `sha256.sum`.

### Option 1: npm (Node.js / TypeScript, zero install scripts)
```bash
npm install --save-dev @ai-timer/sker
npx --no-install sker --version
```
Works under `npm install --ignore-scripts`: the main package declares five platform packages as `optionalDependencies` (`darwin-arm64`, `darwin-x64`, `linux-x64-musl`, `linux-arm64-musl`, `win32-x64`) and contains **no install-time lifecycle scripts**.

### Option 2: PyPI (Python & polyglot, prebuilt binary wheels)
```bash
pip install sker-cli
uvx --from sker-cli sker --version
```
No Rust toolchain and no C compiler are required.

### Option 3: cargo-binstall (Rust, no compilation)
```bash
cargo binstall --git https://github.com/ai-timer/sker sker
```

### Option 4: mise (team-wide version pinning)
```toml
# .mise.toml
[tools]
"ubi:ai-timer/sker" = "0.3.0"
```
```bash
mise install
sker --version
```

### Option 5: Official Shell Installer (macOS & Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
```

### Option 6: Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

### Build from Source
```bash
cargo build --release -p sker
./target/release/sker --version
```

> **No global install?** Run `sker init --wrapper` once and commit `.sker/bin/skerw` (plus `.sker/bin/skerw.cmd`): teammates and AI hosts execute it directly without a preinstalled CLI. See [Agent Integration](docs/agent-integration.md).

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

# 4. Run local incremental check (Auto-Compile rebuilds a missing/stale bundle silently)
sker check

# 5. Query relevant guardrails before making changes
sker consult "use raw sql query" src/db/

# 6. Enable additional agent integrations as needed
sker agent list
sker agent add claude

# 7. Optional: commit a portable wrapper so teammates need no global install
sker init --wrapper

# 8. Optional: read-only drift gate for CI
sker compile --check
```

> **Auto-Compile**: after `git clone` or `git pull`, `check` / `consult` / `search` / `hook` / `mcp` rebuild `.sker/bundle.rkyv` automatically — no manual `sker compile` step. Pass `--no-auto-compile` to forbid implicit rebuilds in strict read-only pipelines.

> **Monorepo**: run Sker from any subdirectory. Without `--repo`, Sker walks upward to the nearest `.sker.yaml` (stopping at the `.git` boundary), stores the bundle in that active root, and inherits ancestor rules; sub-packages may add or tighten rules but can never downgrade an ancestor `BLOCK` rule. An explicit `--repo <path>` always wins.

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

      - name: Install Sker CLI (pin the version explicitly)
        run: pip install sker-cli==0.3.0   # or: npm install --save-dev @ai-timer/sker@0.3.0

      - name: Verify compiled bundle and projections (read-only)
        run: sker compile --check

      - name: Run Sker CI Check
        uses: ai-timer/sker/action@v0.3.0
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

> `sker compile --check` never writes to the workspace: it exits `1` when `.sker/bundle.rkyv` is stale or when the Git-tracked `AGENTS.md` / `SKILL.md` projections drift, and `2` on invalid configuration or a `min_version` mismatch.

---

## Optional: Sker Ledger Telemetry Dashboard

**Sker Ledger is an optional team-level telemetry and governance dashboard** distributed as a public GHCR image `ghcr.io/ai-timer/sker-ledger`. **Using `sker` CLI and the GitHub Action CI gate requires zero Ledger or PostgreSQL deployment**—local checks, credential verification, and CI blocking work standalone, and telemetry reporting is fail-open.

To deploy the dashboard without cloning the Rust repository, download the Compose files directly:

```bash
mkdir -p sker-ledger && cd sker-ledger
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.3.0/apps/sker-ledger/docker-compose.yml
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.3.0/apps/sker-ledger/.env.example
cp .env.example .env        # Edit and set LEDGER_BEARER_TOKEN
docker compose up -d        # Pulls public image ghcr.io/ai-timer/sker-ledger:v0.3.0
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
