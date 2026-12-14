**English** | [简体中文](zh-CN/cli-reference.md)

# Sker CLI Reference

`sker` is the unified command-line interface for Sker's offline-first rule compiler, analyzer, and compliance gate.

---

## 1. Global Syntax & Exit Codes

```bash
sker [OPTIONS] <COMMAND>
```

- `-h, --help`: Print help
- `-V, --version`: Print version
- `--no-auto-compile`: Disable implicit Auto-Compile for `check`, `consult`, `search`, `hook`, and `mcp` (see [v0.3 Commands & Flags](#4-v03-commands--flags))

| Exit Code | Status | Meaning |
| :---: | :--- | :--- |
| **`0`** | **Passed** | All checks passed or hybrid verification succeeded. |
| **`1`** | **Blocked** | Deterministic `BLOCK` rule matched, or agent credential missing/tampered/invalid. |
| **`2`** | **Incomplete** | Pending high-risk semantic review (`pending_semantic`) or unsupported scope. **Fail-open for human PRs; blocked for agent PRs.** |

`sker compile --check` uses its own read-only exit codes: `0` fresh with zero projection drift, `1` stale bundle or drifted `AGENTS.md` / `SKILL.md`, `2` invalid configuration, `min_version` mismatch, or I/O error.

**Workspace discovery**: without `--repo`, Sker walks upward from the current directory to the nearest `.sker.yaml`, stopping at the `.git` boundary (directory, or worktree/submodule `.git` file). That directory is the active root where `.sker/bundle.rkyv`, `.sker/bundle.sha256`, `.sker/bundle.fingerprint`, and `.sker/.compile.lock` are stored. Ancestor rules and `extends` are inherited from the `.git` root inward, and a sub-package can never downgrade an ancestor `BLOCK` rule. An explicit `--repo <path>` always overrides discovery.

---

## 2. Core Commands

### 1. `sker init`
```bash
sker init [--repo <REPO>] [--agent <LIST>] [--git-hooks] [--with-presets] [--wrapper]
```
- `--repo <REPO>`: Repository root (default: `.`)
- `--agent <LIST>`: Comma-separated agent integrations (e.g. `claude,codebuddy`)
- `--git-hooks`: Install `.git/hooks/pre-commit` calling `sker check`
- `--with-presets`: Auto-import built-in preset packs for detected project languages
- `--wrapper`: Generate the portable `.sker/bin/skerw` and `.sker/bin/skerw.cmd` launchers

`sker init` is ecosystem-aware: it detects `package.json` (including an installed `@ai-timer/sker`), `pyproject.toml`, `Cargo.toml`, `.husky/`, `lefthook.yml`, and `.pre-commit-config.yaml`, recommends the matching install channel, and prefers shareable Git hook configuration over `.git/hooks/`. When npm or the wrapper is in use, generated `.mcp.json` and host hook configurations use `npx --no-install sker` or `.sker/bin/skerw` instead of a bare `sker` command.

### 2. `sker agent`
```bash
sker agent list [--repo <REPO>]
sker agent add <PRESET> [--repo <REPO>]
sker agent add custom --name <NAME> --rules-file <PATH> --mcp-file <PATH> [--repo <REPO>]
sker agent remove <NAME> [--repo <REPO>]
sker agent mcp-config
```

### 3. `sker doctor`
```bash
sker doctor [--repo <REPO>]
```

### 4. `sker compile`
```bash
sker compile [--repo <REPO>] [--playbook <PATH>] [--out <DIR>] [--update-lock] [--check]
```
- `--check`: Read-only verification of bundle freshness/integrity and `AGENTS.md` / `SKILL.md` projection drift; never writes to the workspace

### 5. `sker check`
```bash
sker check [--repo <REPO>] [--ci] [--sarif <PATH>] [--json <PATH>] [--staged] [--diff-range <RANGE>]
```

### 6. `sker consult`
```bash
sker consult "<INTENT>" <PATHS...> [--repo <REPO>] [--json]
```

### 7. `sker search`
```bash
sker search "<QUERY>" [--repo <REPO>] [--limit <N>]
```

### 8. `sker attest`
```bash
sker attest --semantic '<JSON>' [--output <PATH>] [--repo <REPO>]
```

### 9. `sker baseline`
```bash
sker baseline freeze [--repo <REPO>]
sker baseline list [--repo <REPO>]
sker baseline prune [--repo <REPO>]
```

### 10. `sker mcp`
```bash
sker mcp [--repo <REPO>] [--http <ADDR>] [--allowed-hosts <HOSTS>]
```
HTTP mode exposes read-only tools (`sker_consult`, `sker_search`, `sker_capture_preview`) and requires `SKER_MCP_HTTP_TOKEN` on non-loopback binds.

### 11. `sker hook`
```bash
sker hook [--repo <REPO>] [--hard-block] [--event <pre-tool-use|post-tool-use>]
```

### 12. `sker propose` / `sker replay`
```bash
sker propose --from <PATH> --rationale "<TEXT>" [--repo <REPO>]
sker replay [--repo <REPO>] [--since <DATE>]
```

---

## 3. v0.2+ Commands

### 1. `sker sync`
```bash
sker sync [--repo <REPO>]
```
Fetches and verifies remote playbook archives via `rustls`, updating `.sker.lock` and the content-addressed cache.

### 2. `sker cache prune`
```bash
sker cache [--repo <REPO>] prune
```

### 3. `sker capture`
```bash
sker capture --repo <REPO> --source <PATH> [--before <REV> --after <REV>] [--dry-run] [--message <INTENT>]
```

### 4. `sker rule template`
List, inspect, or import built-in preset packs (`go`, `python`, `typescript`, `java`, `sql`, `dockerfile`, `hcl`; `terraform` aliases `hcl`) or external playbooks:

```bash
sker rule template list
sker rule template show <PACK> [RULE_ID] [--yaml] [--fixtures]
sker rule template import <PACK> [--repo <REPO>] [--only <ID1,ID2>] [--dry-run] [--from <PATH_OR_URL>] [--conflict skip|rename|overwrite]
```
- `--on-conflict` is an alias for `--conflict`.
- `--only`: Import only comma-separated `rule_id`s.
- `--dry-run`: Preview import without writing files.
- `--from`: Import from a local playbook directory or HTTPS `.tar.gz` archive (supports `all` as `<PACK>`).

### 5. `sker model`
```bash
sker model status
sker model download [MODEL] [--url <URL>]
```

### 6. `sker governance sync`
```bash
sker governance sync --repo <REPO> [--ledger-url <URL>] [--playbook-repo <PATH>] [--dry-run]
```

### 7. `sker verify-credential`
```bash
sker verify-credential [--credential <PATH>] [--report <PATH>] [--adjudications <JSON_OR_@PATH>] [--pr-context <JSON_OR_@PATH>]
```

---

## 4. v0.3 Commands & Flags

### 1. Auto-Compile (implicit)
Applies to `check`, `consult`, `search`, `hook`, and `mcp`. Before running, Sker computes a deterministic source fingerprint over the resolved `.sker.yaml` chain, `.sker.lock`, sorted `.sker/rules/**` and `.sker/detectors/**`, plus the current format/schema versions, and compares it with `.sker/bundle.fingerprint` / `.sker/bundle.rkyv`.

- Missing or stale bundle → silent rebuild of `.sker/bundle.rkyv` and `.sker/bundle.sha256`, then the original command continues uninterrupted.
- Concurrency → exclusive `std::fs::File::lock()` on `.sker/.compile.lock`, double-checked after acquiring the lock, stale `.<name>.<pid>.tmp` cleanup, and atomic `fs::rename` replacement.
- Git isolation → Auto-Compile never creates or modifies Git-tracked `AGENTS.md` / `SKILL.md`.
- Legacy caches → a headerless or version-mismatched `.sker/bundle.rkyv` is rebuilt safely instead of failing with `corrupt bundle archive`; truncated payloads or SHA-256 mismatches remain explicit integrity errors.
- Remote hydration → uncached `.sker.lock` entries are fetched into `~/.sker/cache/playbooks/<sha256>/` with strict SHA-256 verification; offline, Sker reports an actionable error, fabricates no rules, and leaves `.sker.lock` untouched.
- `hook --event post-tool-use` → Auto-Compile runs **before** the 30 ms watchdog starts, so lock wait and rebuild time never consume the single-file budget; `MicroCheckResult.auto_compiled` records that a rebuild happened.

### 2. `sker compile --check`
```bash
sker compile --check
```
Read-only CI gate. Verifies (a) bundle freshness and integrity and (b) that Git-tracked `AGENTS.md` / `SKILL.md` match the expected rendered projections. It never writes to the workspace.

| Exit Code | Meaning |
| :---: | :--- |
| `0` | Bundle is fresh and verified; projections have zero drift |
| `1` | Projection drift or bundle staleness/mismatch; offending paths are printed to stderr |
| `2` | Invalid configuration, `min_version` mismatch, or I/O error |

### 3. `--no-auto-compile`
```bash
sker check --no-auto-compile
sker consult --no-auto-compile "use raw sql query" src/db/
```
Disables implicit rebuilds for `check`, `consult`, `search`, `hook`, and `mcp`. A missing, stale, legacy-headerless, or version-mismatched bundle fails immediately with exit code `2` and instructs you to run `sker compile`.

### 4. `min_version` / `.sker-version` guard
```yaml
# .sker.yaml
min_version: "0.3.0"
```
```text
# .sker-version
0.3.0
```
Both sources are accepted; when they differ, the stricter (higher) SemVer wins and a warning names both sources. In a Monorepo the strictest declaration across the configuration chain applies. The guard runs **before** any cache is read or rebuilt: an outdated binary aborts with exit code `2` and prints the current version, the required version, and an upgrade command.

### 5. Portable wrapper (`.sker/bin/skerw`)
```bash
sker init --wrapper
.sker/bin/skerw check
```
Generates `.sker/bin/skerw` (POSIX `sh`) and `.sker/bin/skerw.cmd` (Windows). Resolution order:

1. `./node_modules/.bin/sker`
2. `sker` on `PATH`
3. `~/.sker/cache/bin/vX.Y.Z/sker`

On a miss, the pinned official archive is downloaded over HTTPS, SHA-256-verified, atomically cached, and executed. Offline or with downloads disabled the wrapper is fail-closed by default (one-line install command, non-zero exit); `wrapper.missing_policy: skip` or `SKER_WRAPPER_POLICY=skip` enables a graceful skip, which is ignored when `CI=true`.

---

## 5. Configuration Reference

### `.sker.yaml` (`schema_version: sker.config/v1`)
```yaml
schema_version: sker.config/v1
min_version: "0.3.0"          # optional minimum CLI version (see .sker-version below)
languages: [rust, python, go]
agents: [universal]
extends:
  - path: ./playbook
  - url: "https://example.com/team-playbook.tar.gz"
    source_id: team-playbook
    token_env: SKER_REMOTE_TOKEN
rules: []
wrapper:                      # optional portable wrapper policy
  pinned_version: "0.3.0"
  missing_policy: strict      # strict (default) | skip
```

### `.sker-version`
```text
0.3.0
```
Plain-text file declaring the minimum CLI version. When both `.sker.yaml` `min_version` and `.sker-version` exist and differ, the stricter version wins and a warning names both sources.

### `.sker/sker.yaml` (`schema_version: sker.playbook/v1`)
```yaml
schema_version: sker.playbook/v1
playbook_id: my-service-guardrails
description: Core architectural redlines
rules:
  - rules/no-raw-sql.yaml
```
