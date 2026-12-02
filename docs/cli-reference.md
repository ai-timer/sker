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

| Exit Code | Status | Meaning |
| :---: | :--- | :--- |
| **`0`** | **Passed** | All checks passed or hybrid verification succeeded. |
| **`1`** | **Blocked** | Deterministic `BLOCK` rule matched, or agent credential missing/tampered/invalid. |
| **`2`** | **Incomplete** | Pending high-risk semantic review (`pending_semantic`) or unsupported scope. **Fail-open for human PRs; blocked for agent PRs.** |

---

## 2. Core Commands

### 1. `sker init`
```bash
sker init [--repo <REPO>] [--agent <LIST>] [--git-hooks] [--with-presets]
```
- `--repo <REPO>`: Repository root (default: `.`)
- `--agent <LIST>`: Comma-separated agent integrations (e.g. `claude,codebuddy`)
- `--git-hooks`: Install `.git/hooks/pre-commit` calling `sker check`
- `--with-presets`: Auto-import built-in preset packs for detected project languages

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
sker compile [--repo <REPO>] [--update-lock]
```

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

## 4. Configuration Reference

### `.sker.yaml` (`schema_version: sker.config/v1`)
```yaml
schema_version: sker.config/v1
languages: [rust, python, go]
agents: [universal]
extends:
  - path: ./playbook
  - url: "https://example.com/team-playbook.tar.gz"
    source_id: team-playbook
    token_env: SKER_REMOTE_TOKEN
rules: []
```

### `.sker/sker.yaml` (`schema_version: sker.playbook/v1`)
```yaml
schema_version: sker.playbook/v1
playbook_id: my-service-guardrails
description: Core architectural redlines
rules:
  - rules/no-raw-sql.yaml
```
