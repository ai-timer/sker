# External Contracts: Sker v0.2

This directory defines provider-neutral observable contracts for **Sker v0.2** (extends Preview v0.1). All shared Rust structures are owned and exported by `crates/sker-schema`; crate boundaries MUST NOT establish ad hoc cross-crate data contracts.

## Frozen Contract Files

- [crate-traits.rs](crate-traits.rs): Cross-crate Rust trait signatures (`RemotePlaybookSync`, `CaptureEngine`, `PresetCatalog`, `VectorModelStore`, `MicroChecker`, `GovernanceProposer`, `AdjudicationVerifier`, `HumanSampleSink`) referencing shared models and error enums in `sker-schema`.
- [cli-ci.json](cli-ci.json): Machine-readable specifications of CLI invocations, exit-code semantics, CheckReport JSON schema, and micro-check result schema across v0.2.0 and v0.2.1.
- [entry-schema.json](entry-schema.json): Complete v1.1 YAML rule entry schema supporting multi-language extensions (`sql`, `dockerfile`, `hcl`, `java`) and engine dispatches (`ast-grep`, `regex`, `sqlparser`, `dockerfile-parser`).
- [mcp-tools.json](mcp-tools.json): Input and output JSON schemas for MCP tools (`sker_consult`, `sker_search`, `sker_attest`, `sker_propose`, `sker_capture`, `sker_capture_preview`) and host hook events (`pre_tool_use`, `post_tool_use`) using rmcp 3.10.0 schema dialect.
- [ledger-openapi.yaml](ledger-openapi.yaml): OpenAPI 3.0.3 specification for Ledger event ingestion, rule health status (extended with `consecutive_noisy_windows`, `review_by`, `days_since_last_hit`), and HumanSample ingestion & metrics endpoints.

---

## 1. CLI Commands & Observable Behaviors

CLI commands freeze machine-readable exit codes and outputs (contract details in [cli-ci.json](cli-ci.json)):

| Command | Input / Flags | Observable Result |
|---|---|---|
| `sync` | `.sker.yaml` remotes, env token | Fetches tar.gz archives, validates archive & content SHA-256 against `.sker.lock`, populates `~/.sker/cache/playbooks/<sha256>/`. Offline with valid lock is no-op. |
| `cache prune` | Local cache directory | Safely removes cache trees unreferenced by any `.sker.lock`. |
| `capture` | `--source <path>`, `--before <ref>`, `--after <ref>` | Infers deterministic AST pattern, synthesizes positive/negative fixtures, runs regression gate, outputs pending proposal to `.sker/proposals/`. Rejects non-deterministic patterns honestly. |
| `preset list` | None (offline embedded) | Lists available preset packs (`sql`, `dockerfile`, `hcl`, `java`) with rule counts and descriptions. |
| `preset import` | `<pack-id>`, `--on-conflict <skip\|rename>` | Imports rules & fixtures into repo; aborts on fixture regression; never silently overwrites. |
| `model download` | Model ID (pinned manifest) | Downloads safetensors & tokenizer, verifies pinned SHA-256 into `~/.sker/models/`. |
| `model status` | None | Reports `not_downloaded`, `ready`, or `corrupt`. |
| `mcp --http <addr>` | Bind address, optional bearer token | Starts stateless Streamable HTTP MCP server exposing read-only tools (`consult`, `search`, `capture_preview`). |
| `hook post-tool-use` | stdin: Tool name, modified path, content | Performs single-file deterministic check within 30ms budget; outputs `MicroCheckResult` (ok, blocked, or degraded). |
| `governance sync` (v0.2.1) | Ledger URL, repo credentials | Fetches rule health, opens idempotent candidate review/archive PRs with evidence; agent never merges. |
| `verify-credential` (v0.2.1) | `--adjudications <json>`, `--pr-context <json>` | Verifies escalate approvals: approver != author, has write/maintain permission, bound to current head_sha. |

---

## 2. MCP Tools & Hook Events

MCP interfaces are defined in [mcp-tools.json](mcp-tools.json):

1. **`sker_consult` & `sker_search`**:
   - Query intent / keywords over loaded `RuleBundle`.
   - Returns matched rules with `recall_track` (`lexical`, `semantic`, or `both`) and `retrieval_mode`.
   - Never leaks entire rule library; returns explicit empty array if below relevance threshold.
2. **`sker_capture` & `sker_capture_preview`**:
   - Accepts code diff or sample; infers AST pattern and generates fixtures.
   - `sker_capture` writes pending proposal file locally.
   - `sker_capture_preview` is pure in-memory calculation (safe for shared HTTP exposure).
3. **`pre_tool_use` & `post_tool_use` Hooks**:
   - `pre_tool_use`: Pre-action warning on high-risk domain targets.
   - `post_tool_use`: Immediate single-file micro-check returning blocking issues or degraded status within 30ms P95 budget.

---

## 3. Entry Rule Schema Extensions

Detailed in [entry-schema.json](entry-schema.json):

- **Supported Languages**: Extends v0.1 (`go`, `python`, `typescript`, `rust`, `yaml`, etc.) with `sql`, `dockerfile`, `hcl`, and `java`.
- **Parser Engine**: Adds `engine` enum field:
  - `ast-grep`: Used for TypeScript, Go, Python, Rust, HCL, Java.
  - `sqlparser`: Pure Rust SQL AST parsing and visitor checks.
  - `dockerfile-parser`: Pure Rust Dockerfile instruction checks.
  - `regex`: Fallback deterministic line/text checks.

---

## 4. Ledger Governance OpenAPI

Detailed in [ledger-openapi.yaml](ledger-openapi.yaml):

- `GET /api/v1/rules/health`: Extended with `consecutive_noisy_windows`, `review_by`, `days_since_last_hit`, and `activated_at` for rule half-life and noise management.
- `POST /api/v1/human-samples`: Reviewer submission of human audit records over agent compliance claims.
- `GET /api/v1/metrics/human-sampling`: Metrics endpoint reporting true human mismatch rate and Cohen's kappa (κ). Zero samples report `no_data`, never 0%.
