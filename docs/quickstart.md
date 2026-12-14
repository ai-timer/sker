**English** | [简体中文](zh-CN/quickstart.md)

# Quickstart Guide (5 Minutes)

Welcome to **Sker**! This guide walks you through adding Sker negative-knowledge guardrails and agent compliance gates to a new or existing repository in 5 minutes.

---

## 1. Install Sker CLI

> All channels below ship the same `v0.3.0` binaries. npm and PyPI artifacts are packed from the verified GitHub Release archives of the same version, so their binaries match the release `sha256.sum`. See [CHANGELOG.md](../CHANGELOG.md).

### Option 1: npm (Node.js / TypeScript, zero install scripts)
```bash
npm install --save-dev @ai-timer/sker
npx --no-install sker --version
```
Works under `npm install --ignore-scripts`: the main package resolves five platform packages through `optionalDependencies` (`darwin-arm64`, `darwin-x64`, `linux-x64-musl`, `linux-arm64-musl`, `win32-x64`) and contains **no install-time lifecycle scripts**.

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
`mise` pins the exact CLI version for the whole team and cooperates with the repository's `min_version` / `.sker-version` declaration.

### Option 5: Official Shell Installer (macOS & Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
```
> Installs the prebuilt binary to `~/.cargo/bin/sker`. Ensure `~/.cargo/bin` is on your `PATH`.

### Option 6: Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

### Option 7: Build from Source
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

> **No global install at all?** Skip to [section 2.1](#21-optional-portable-wrapper-sker-init---wrapper): `sker init --wrapper` commits `.sker/bin/skerw` so teammates and AI hosts run Sker without installing anything.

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

**Ecosystem-aware onboarding**: `sker init` also detects `package.json` (including an installed `@ai-timer/sker`), `pyproject.toml`, `Cargo.toml`, `.husky/`, `lefthook.yml`, and `.pre-commit-config.yaml`. It recommends the matching install channel (npm `optionalDependencies` / PyPI wheel + `pre-commit` / `cargo-binstall` + `mise`) and prefers **shareable Git hook configuration** over a `.git/hooks/` file that teammates would never receive. `--git-hooks` remains available as an explicit local fallback.

### 2.1 Optional: Portable Wrapper (`sker init --wrapper`)

```bash
sker init --wrapper
```

Generates `.sker/bin/skerw` (POSIX `sh`) and `.sker/bin/skerw.cmd` (Windows) — tiny scripts with no third-party runtime dependency. Commit them and teammates never need a global install:

1. `./node_modules/.bin/sker` (npm project)
2. `sker` on `PATH`
3. `~/.sker/cache/bin/vX.Y.Z/sker`

On a miss, the wrapper downloads the pinned official archive over HTTPS, verifies its SHA-256 digest, caches it atomically, and executes it. Offline or with downloads disabled it is **fail-closed** by default: one line with the install command and a non-zero exit. Outside CI you may opt into a graceful skip with `wrapper.missing_policy: skip` in `.sker.yaml` or `SKER_WRAPPER_POLICY=skip`; `CI=true` always stays strict.

When a repository uses npm `@ai-timer/sker` or the wrapper, `sker init` and `sker agent` write `npx --no-install sker` or `.sker/bin/skerw` into `.mcp.json` and host hook configurations instead of a bare `sker` command, so AI hosts no longer fail with `ENOENT` on machines without a global install.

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

### 5.1 Auto-Compile (no manual `sker compile`)

`check`, `consult`, `search`, `hook`, and `mcp` compare a source fingerprint (`.sker.yaml` chain + `.sker.lock` + `.sker/rules/**` + `.sker/detectors/**`) against `.sker/bundle.rkyv` and silently rebuild it when it is missing or stale — right after `git clone`, after `git pull` brought new rules, or after a legacy v0.2 cache was found.

- Concurrent processes serialize on the exclusive `.sker/.compile.lock` file lock; rebuilds write temporary files and atomically rename them, so no reader ever sees a half-written bundle.
- Auto-Compile **never** creates or modifies Git-tracked `AGENTS.md` / `SKILL.md`; `git status` stays clean.
- Remote `.sker.lock` entries that are not cached yet are hydrated into `~/.sker/cache/playbooks/<sha256>/` with strict SHA-256 verification. Offline, Sker prints an actionable error and never fabricates rules or rewrites `.sker.lock`.

```bash
# Read-only CI gate: bundle freshness + AGENTS.md / SKILL.md projection drift
sker compile --check          # exit 0 fresh, 1 drift/stale, 2 invalid config or min_version mismatch

# Strict read-only pipelines: forbid implicit rebuilds
sker check --no-auto-compile  # missing/stale/legacy bundle fails with exit 2 and tells you to run `sker compile`
```

### 5.2 Version Guard (`min_version` / `.sker-version`)

Declare the minimum CLI version your repository requires:

```yaml
# .sker.yaml
min_version: "0.3.0"
```
```text
# .sker-version
0.3.0
```

If both exist and differ, the stricter (higher) version wins and a warning names both sources. An outdated binary aborts **before** reading or rebuilding any cache, with the current version, the required version, and an upgrade command. In a Monorepo, the strictest declaration across the configuration chain applies.

### 5.3 Monorepo Subdirectories

Run Sker from anywhere — no `--repo` needed:

```bash
cd apps/web && sker check
```

Sker walks upward from the current directory to the nearest `.sker.yaml`, stopping at the `.git` boundary (directory, or worktree/submodule `.git` file). That directory is the **active root**: `.sker/bundle.rkyv`, `.sker/bundle.sha256`, and `.sker/.compile.lock` live there. Ancestor rules and `extends` are inherited from the `.git` root inward; a sub-package may add rules or tighten policy, but it can never silently disable or downgrade an ancestor `BLOCK` rule. An explicit `--repo <path>` always overrides discovery, which keeps scripts and CI deterministic.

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

      - name: Install Sker CLI (pin the version explicitly)
        run: pip install sker-cli==0.3.0   # or: npm install --save-dev @ai-timer/sker@0.3.0

      - name: Verify compiled bundle and projections (read-only)
        run: sker compile --check

      - name: Run Sker Governance Gate
        uses: ai-timer/sker/action@v0.3.0
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

> Install the CLI explicitly in CI: the Action's built-in fallback installer tracks its own pinned release, so an explicit install keeps the CLI version under your control (and consistent with `min_version`).

---

## 7. Troubleshooting

| Symptom | Cause | Fix |
| :--- | :--- | :--- |
| `bundle format version incompatible; run \`sker compile\`` (exit `2`) | `--no-auto-compile` with a missing, stale, or legacy-headerless bundle | Run `sker compile`, or drop `--no-auto-compile` |
| Offline error about an uncached `.sker.lock` entry | Auto-Compile cannot hydrate a remote playbook without network | Reconnect and retry, or run `sker sync` on a networked machine; Sker never fabricates rules or rewrites `.sker.lock` |
| `min_version` mismatch (exit `2`) | The installed binary is older than the repository requires | Upgrade via npm / PyPI / `cargo binstall` / `mise`; the error names the current and required versions |
| `sker compile --check` exits `1` | Bundle is stale or `AGENTS.md` / `SKILL.md` projections drifted | Run `sker compile` (the gate itself never writes) and commit the refreshed projections |
| `@ai-timer/sker: unsupported platform ...` | No prebuilt platform package for this OS/CPU | Use `cargo binstall --git https://github.com/ai-timer/sker sker` or download a release archive |
| `.sker/bin/skerw` prints an install command and exits non-zero | Strict fail-closed policy: no local `sker` and no downloadable cache | Install the CLI, or opt into `wrapper.missing_policy: skip` / `SKER_WRAPPER_POLICY=skip` outside CI |
| `.sker/` is read-only | Auto-Compile cannot take `.sker/.compile.lock` or replace the bundle | Make `.sker/` writable, or precompile and use `--no-auto-compile` |
| Sub-package rules seem missing | A parent `.sker.yaml` chain was not discovered | Run from the intended directory, or pass `--repo <path>` explicitly |

Next steps:
- [Writing Rules & Fixtures](writing-rules.md)
- [Presets & Ecosystem](presets-and-ecosystem.md)
- [Agent Integration](agent-integration.md)
