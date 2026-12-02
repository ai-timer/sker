**English** | [简体中文](zh-CN/writing-rules.md)

# Writing Rules & Rule Lifecycle

Sker compiles engineering lessons learned, architectural redlines, and negative knowledge into machine-enforceable rule files.

---

## 1. Rule File Overview (`RuleEntry`)

Sker rules are stored as YAML files under `.sker/rules/` (or referenced by a playbook manifest), following `schema_version: sker.entry/v1`:

```yaml
schema_version: sker.entry/v1
rule_id: py-no-eval
title: Disallow built-in eval() in production code
severity: BLOCK
description: Calling eval() on dynamic strings introduces remote code execution (RCE) risks.
track: deterministic
languages:
  - python
scope:
  paths:
    - "**/*.py"
  exclude_paths:
    - "tests/**/*.py"
deterministic:
  engine: ast-grep
  matcher:
    rule:
      pattern: eval($$$ARGS)
alternatives:
  - "Use ast.literal_eval for safe Python literal parsing"
  - "Use json.loads for JSON payloads"
fixtures:
  positive: .sker/fixtures/py-no-eval/positive.py
  negative: .sker/fixtures/py-no-eval/negative.py
```

### Key Fields

| Field | Type | Description |
| :--- | :--- | :--- |
| `schema_version` | String | Must be `sker.entry/v1` |
| `rule_id` | String | Globally unique identifier (lowercase kebab-case or dot-prefixed, e.g. `go.no-http-default-get`) |
| `title` | String | Short rule title |
| `severity` | Enum | `BLOCK` (hard gate), `WARN` (warning), `ADVISE` (advisory) |
| `track` | Enum | `deterministic` (AST syntax rule) or `semantic` (high-risk semantic review) |
| `languages` | Array | Target languages, e.g. `["python"]`, `["go"]`, `["typescript"]`, `["rust"]` |
| `scope` | Object | `paths` (include globs) and `exclude_paths` (exclude globs) |
| `alternatives` | Array | Recommended safe alternatives surfaced to agents |
| `fixtures` | Object | Positive and negative fixture paths (**required for deterministic rules**) |
| `lifecycle` | Object | Supports `reviewBy` (`YYYY-MM-DD`), `hotfix_expires_at`, and `cooldown_hours` |

---

## 2. Deterministic Syntax Rules (`track: deterministic`)

Deterministic rules use the embedded pure-Rust `ast-grep` engine and only match AST nodes added or modified in the current Git diff.

### AST-Grep Matcher
```yaml
track: deterministic
deterministic:
  engine: ast-grep
  matcher:
    rule:
      pattern: fmt.Println($$$ARGS)
```

Common pattern metavariables:
- `$VAR`: Matches a single AST node (variable, expression, literal);
- `$$$ARGS`: Matches zero or more AST nodes (argument lists, statements).

---

## 3. High-Risk Semantic Review Rules (`track: semantic`)

Not every architectural constraint can be expressed as a single AST pattern (for example, "cross-service events must propagate distributed trace context"). For context-dependent rules, Sker uses heuristic semantic rules:

```yaml
schema_version: sker.entry/v1
rule_id: cross-service-notification
title: Cross-service event publishing must propagate trace context
severity: WARN
track: semantic
languages:
  - go
  - python
  - typescript
semantic:
  code_signals:
    - "publish_event"
    - "kafka.Produce"
    - "amqp.Publish"
alternatives:
  - "Propagate context.Context or traceparent in message headers"
```

**How it works**:
1. Local scans only trigger when a Git diff matches `code_signals`;
2. When triggered, the CLI exits with `2` (review required);
3. **Human PRs**: Fail-open so daily velocity is not blocked;
4. **Agent PRs**: Must declare `semantic_verdicts` in `.sker/credential.json` via `sker attest`, otherwise CI blocks the PR.

---

## 4. Mandatory Fixtures & Anti-Poisoning

To prevent overly broad false positives or bypassed rules, `sker compile` enforces two fixtures for every deterministic rule:

1. **`positive` (violation)**: Must be **matched** by the rule;
2. **`negative` (compliant)**: Must **pass** without findings.

```text
.sker/fixtures/py-no-eval/
├── positive.py   # eval("1 + 1") -> expected match
└── negative.py   # ast.literal_eval("[1, 2]") -> expected pass
```

If either fixture polarity fails, `sker compile` rejects publication.

---

## 5. Federated Sources & Lockfile

Platform and security teams can maintain a shared **Central Playbook** that product repositories subscribe to via `extends` in `.sker.yaml`.

### 5.1 `extends` Configuration
```yaml
schema_version: sker.config/v1
languages:
  - python
  - go
  - rust
extends:
  - path: ../shared-security-playbook
    kind: central_playbook
    source_id: company-security-playbook
    version: v1.0.0
```

- `path`: External playbook directory (containing `sker.yaml`) or a single `.yaml` rule file;
- `kind`: Source kind (`central_playbook`);
- `source_id`: Unique source identifier (defaults to `playbook_id` or file stem);
- `version`: Version label (defaults to `working-tree`).

### 5.2 Initial Compile & `.sker.lock`
```bash
sker compile
```
Sker resolves all inherited manifests and rules, validates fixtures, computes the content SHA-256, and writes `.sker.lock`:

```yaml
schema_version: sker.sources/v1
sources:
  - kind: central_playbook
    source_id: company-security-playbook
    version: v1.0.0
    path: ../shared-security-playbook
    content_hash: 7f83b1657ff1fc53b92dc18148a1d65dfc2d4b1fa3d677284addd200126d9069
```

> **Anti-Drift Protection**: Commit `.sker.lock` to Git. `sker compile` and `sker check --ci` fail closed if external playbook content drifts from the locked `content_hash`.

### 5.3 Upgrading Federated Sources
```bash
sker compile --update-lock
```
Review `git diff .sker.lock` and commit the updated lockfile.

---

## 6. Overrides & Central Redline Protection

Repositories may override central rules, **but cannot weaken a central `BLOCK` rule**:

```yaml
schema_version: sker.entry/v1
rule_id: local-py-no-eval-strict
overrides:
  - target_rule_id: central-py-no-eval
    rationale: "Enforce across all paths including tests"
```

- **DAG Validation**: Override cycles (`A -> B -> A`) are rejected at compile time.
- **No Downgrades**: Attempting to downgrade a central `BLOCK` rule to `WARN` or add `exemptions` fails compilation.

---

## 7. Compiling & Bundling (`sker compile`)

```bash
sker compile
```

Outputs:
- `.sker/bundle.json` (human-readable bundle with hashes)
- `.sker/bundle.rkyv` (zero-copy offline cache)
- Updated `AGENTS.md`, `CLAUDE.md`, and `.agents/skills/` projections.
