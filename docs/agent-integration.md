**English** | [简体中文](zh-CN/agent-integration.md)

# Agent Integration Guide

Sker integrates seamlessly with AI coding agents (Codex, Claude Code, Antigravity, Cursor, CodeBuddy, Windsurf, OpenCode) while keeping **resident context at $O(1)$ even as rulebooks grow past 500+ rules**.

---

## 1. Two-Step Agent Protocol

After `sker init`, Sker idempotently injects a compact managed block (< 300 tokens) into `AGENTS.md` (and any enabled host rule files):

```markdown
<!-- sker:managed:start -->
1. Read the matched rule and its scope.
2. Apply the rule, then run its positive and negative fixtures.
Before changing code: run `sker consult` for the relevant paths.
After changes: run `sker check` and resolve deterministic BLOCK findings.
<!-- sker:managed:end -->
```

---

## 2. Declarative Agent Integration (`sker agent`)

Built-in presets: `universal` / `claude` / `codex` / `antigravity` / `cursor` / `codebuddy` / `windsurf` / `opencode`.

```bash
# List all built-in presets and repository status
sker agent list

# Enable a preset (updates .sker.yaml, managed block, MCP config, and projections)
sker agent add codebuddy

# Custom agent declaration
sker agent add custom --name inhouse-bot --rules-file .inhouse/rules.md --mcp-file .inhouse/mcp.json

# Remove integration
sker agent remove codebuddy

# Print standard 5-line mcpServers JSON snippet
sker agent mcp-config
```

For tools without MCP or `AGENTS.md` support, install a Git pre-commit fallback:
```bash
sker init --git-hooks
```

### Preset File Locations

| Preset | Rules File | MCP Config |
| :--- | :--- | :--- |
| `universal` | `AGENTS.md` | `.mcp.json` |
| `claude` | `CLAUDE.md` | `.claude/settings.json` (includes PreToolUse hook) |
| `codex` | `AGENTS.md` | `.codex/config.toml` |
| `antigravity` | `.agent/rules/sker.md` | `.mcp.json` |
| `cursor` | `.cursorrules` | `.cursor/mcp.json` |
| `codebuddy` | `.codebuddy/rules/sker.md` | `.codebuddy/mcp.json` |
| `windsurf` | `.windsurfrules` | `.codeium/windsurf/mcp_config.json` |
| `opencode` | `AGENTS.md` | `opencode.json` |

> **Default `universal` vs explicit `sker agent add universal`**: Without `--agent` and without existing host directories, `sker init` projects `AGENTS.md` only and **does not write `.mcp.json`** (`sker doctor` reports `SKIP optional universal MCP`). Running `sker agent add universal` writes `.mcp.json`.

---

## 3. MCP Integration (Model Context Protocol)

### Start Stdio MCP Server
```bash
sker mcp
```

### Exposed MCP Tools

| Tool | Arguments | Purpose |
| :--- | :--- | :--- |
| `sker_consult` | `intent` (string), `paths` (array) | **Before editing**: Retrieve relevant guardrails and alternatives |
| `sker_search` | `query` (string) | **Offline search**: Tantivy BM25 search (with optional hybrid retrieval) |
| `sker_capture` | source file & intent | **Capture candidate**: Synthesize rule proposal + positive/negative fixtures |
| `sker_attest` | `semantic_verdicts` (object) | **Attest**: Issue tamper-evident BLAKE3 credential for semantic verdicts |
| `sker_propose` | `entry_yaml` (string), `rationale` (string) | **Propose**: Submit a new rule proposal for review |

### Streamable HTTP Read-Only Mode
```bash
: "${SKER_MCP_HTTP_TOKEN:?set SKER_MCP_HTTP_TOKEN before starting HTTP MCP}"
sker mcp --repo . --http 127.0.0.1:8765
```
HTTP mode exposes only read-only tools (`sker_consult`, `sker_search`, `sker_capture_preview`); mutation tools return HTTP 405. Non-loopback binds require a token, and wildcard binds (`0.0.0.0` / `::`) require `--allowed-hosts`.

### Client Configuration Examples

#### Claude Code / Claude Desktop (`.claude/settings.json`)
```json
{
  "mcpServers": {
    "sker": {
      "command": "sker",
      "args": ["mcp"]
    }
  }
}
```

#### Codex (`.codex/config.toml`)
```toml
# sker:managed:start
[mcp_servers.sker]
command = "sker"
args = ["mcp"]
# sker:managed:end
```

#### Any MCP Client (`sker agent mcp-config`)
```json
{
  "mcpServers": {
    "sker": { "command": "sker", "args": ["mcp"] }
  }
}
```

---

## 4. Editor & Tool Hooks (`sker hook`)

```bash
# PreToolUse check (default event)
sker hook --hard-block

# PostToolUse single-file micro-check (30 ms P95 budget; degrades explicitly if unsupported)
sker hook --event post-tool-use
```

Read-only tools and `sker_*` tools are automatically exempt.

> **Auto-Compile and the 30 ms budget**: `sker hook --event post-tool-use` refreshes the bundle **before** the watchdog starts, so lock wait and rebuild time never count against the single-file budget — the first edit after `git pull` no longer produces a false `Degraded`. `MicroCheckResult.auto_compiled` records that a rebuild happened. Use `--no-auto-compile` to forbid implicit rebuilds (missing or stale bundles then fail with exit code `2`).

---

## 5. Tamper-Evident Agent Credentials (`sker attest`)

```bash
sker attest --semantic '[{"rule_id":"cross-service-notification","state":"comply","declaration":"Reviewed logic","evidence_path":"src/service.go","evidence_line":10}]' --output .sker/credential.json
```

`.sker/credential.json` binds `bundle_sha256`, `diff_tree_hash`, `semantic_verdicts`, and `credential_blake3` (canonicalized via RFC 8785). Any post-attestation edit or tampering invalidates the hash and is blocked by CI.

---

## 6. Unified MCP/Hook Resolution Chain

A bare `sker` command in `.mcp.json` or a host hook configuration fails with `ENOENT` on any teammate machine without a global install. `sker init` and `sker agent` therefore pick the entry point from the repository's ecosystem:

| Repository setup | Generated entry point |
| :--- | :--- |
| `package.json` with `@ai-timer/sker` | `npx --no-install sker` |
| `.sker/bin/skerw` present (`sker init --wrapper`) | `.sker/bin/skerw` |
| Neither | `sker` (global install) |

```json
{
  "mcpServers": {
    "sker": { "command": "npx", "args": ["--no-install", "sker", "mcp"] }
  }
}
```
```json
{
  "mcpServers": {
    "sker": { "command": ".sker/bin/skerw", "args": ["mcp"] }
  }
}
```

`npx --no-install` never downloads at runtime: it only resolves the already-installed package, so `--ignore-scripts` environments and offline machines keep working.

### Portable Wrapper (`.sker/bin/skerw`)

```bash
sker init --wrapper      # generates .sker/bin/skerw (POSIX sh) and .sker/bin/skerw.cmd (Windows)
.sker/bin/skerw check    # works without any global install
```

Resolution order (local fast path, no network): `./node_modules/.bin/sker` → `sker` on `PATH` → `~/.sker/cache/bin/vX.Y.Z/sker`. On a miss, the pinned official archive is downloaded over HTTPS, SHA-256-verified, atomically cached, and executed; a verification failure deletes the temporary file and refuses to run. Offline or with downloads disabled, the wrapper is **fail-closed**: one line with the install command and a non-zero exit. Set `wrapper.missing_policy: skip` in `.sker.yaml` or `SKER_WRAPPER_POLICY=skip` to warn and exit `0` instead — ignored when `CI=true`.

---

## 7. Shared Git Hook Integration

`.git/hooks/` is never committed, so a hook installed there only works on the machine that ran `sker init`. `sker init` detects the repository's hook manager and prefers shareable configuration:

| Detected | Shareable integration |
| :--- | :--- |
| `.husky/` | `.husky/pre-commit` calling `sker check` |
| `lefthook.yml` | `pre-commit` command entry in `lefthook.yml` |
| `.pre-commit-config.yaml` | `repo: https://github.com/ai-timer/sker` with hooks `sker-check` and `sker-compile-check` |
| none of the above | `sker init --git-hooks` as an explicit local fallback |

```yaml
# .pre-commit-config.yaml
repos:
  - repo: https://github.com/ai-timer/sker
    rev: v0.3.0
    hooks:
      - id: sker-check
      - id: sker-compile-check
```

`sker-check` runs `sker check` against the repository; `sker-compile-check` runs the read-only `sker compile --check` drift gate. Both are installed through the `sker-cli` wheel, so no Rust toolchain is required.
