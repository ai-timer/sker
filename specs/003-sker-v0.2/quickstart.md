# Quickstart Validation Guide: Sker v0.2

This guide validates the Sker v0.2 implementation (covering milestones **v0.2.0** and **v0.2.1**). It provides end-to-end execution scenarios for human reviewers and CI validation pipelines.

---

## 1. Prerequisites

- **Rust Toolchain**: Compatible with the workspace's Rust edition 2024 manifests.
- **Git**: Local Git repository initialized with at least one supported language.
- **Offline Guarantee**: Core workflows (`consult`, `check`, `compile`, CI diff recomputation) must succeed without external internet access.
- **Platform Matrix**: macOS (arm64/x86_64), Linux GNU (x86_64/arm64), Linux musl (x86_64/arm64 static), Windows (x86_64 MSVC).

Build the real Release binary used by the acceptance scenarios:

```sh
cargo build --release -p sker
./target/release/sker --version
```

---

## 2. Quality Gates & Dependency Audit

Before executing user story workflows, verify workspace health and enforce Constitution Rust constraints:

```sh
# 1. Standard workspace quality gates
cargo test --workspace
cargo clippy --workspace -- -D warnings

# 2. Negative dependency audit: prohibited native dependency families
# openssl-sys, git2, onig_sys, and zstd-sys MUST be absent.
cargo tree -i openssl-sys
cargo tree -i git2
cargo tree -i onig_sys
cargo tree -i zstd-sys
# esaxx-rs may exist only without the prohibited cpp feature.
cargo tree -e features -i esaxx-rs

# 3. Contract conformance check
cargo test -p sker-schema --test contract_conformance
```

*Expected*: All unit/boundary tests pass. The dependency tree confirms that `openssl-sys`, `git2`, `onig_sys`, and `zstd-sys` are absent; `esaxx-rs` is present only through `tokenizers` with `fancy-regex`, not the prohibited `cpp` feature. Existing tree-sitter/ring native baselines remain allowed by the Constitution.

---

## 3. Core Workflows (Milestone v0.2.0)

### US1: Remote Federation Sync & Content-Addressed Cache

1. Define a remote playbook source in `.sker.yaml`:
   ```yaml
   extends:
     - url: https://github.com/my-org/security-rules/archive/refs/tags/v1.2.0.tar.gz
       source_id: team-security-playbook
       token_env: GITHUB_TOKEN
   ```
2. Run explicit sync to populate lockfile and cache:
   ```sh
   : "${GITHUB_TOKEN:?inject GITHUB_TOKEN from a secret manager}"
   ./target/release/sker sync
   ```
   *Expected*: Fetches the tar.gz archive via `ureq` (rustls), verifies archive SHA-256 and unpacked content SHA-256, populates `~/.sker/cache/playbooks/<sha256>/`, and updates `.sker.lock`.
3. Verify offline resilience:
   ```sh
   unset GITHUB_TOKEN
   # Disconnect network or test in sandbox
   ./target/release/sker compile
   ./target/release/sker check
   ```
   *Expected*: Compilation and check run completely offline against the locked cache without contacting the remote host.
4. Prune unused cache entries:
   ```sh
   ./target/release/sker cache --repo . prune
   ```
   *Expected*: Unreferenced cache directories are removed; locked entries remain intact.

---

### US2: Zero-Friction Rule Capture (`capture`)

1. Feed a code snippet or git diff to `sker capture`:
   ```sh
   ./target/release/sker capture \
     --source src/db/connection.rs \
     --message "Ensure database connections specify read timeout" \
     --dry-run
   ```
2. Verify deterministic synthesis and regression gating:
   *Expected*:
   - Structural AST pattern is synthesized without external LLM calls.
   - Positive fixtures (matching the flaw) and negative fixtures (compliant code) are generated.
   - Fixture regression passes locally: positive fixture triggers `BLOCK`, negative fixture passes cleanly.
   - A candidate proposal is written to `.sker/proposals/<rule-id>.yaml` with state `pending`.
   - If the input cannot be expressed deterministically, `capture` rejects it honestly with `not_deterministic` rather than fabricating an imprecise rule.

---

### US3: Multi-Language Preset Packs

1. List embedded preset packs offline:
   ```sh
   ./target/release/sker rule template list
   ```
   *Expected*: Lists `sql`, `dockerfile`, `hcl`, and `java` packs embedded in the binary without network access.
2. Import a preset pack into the current repository:
   ```sh
   ./target/release/sker rule template import sql --conflict skip
   ```
   *Expected*:
   - Rules and fixtures are imported into the repository.
   - Imported rules run through `validate_fixtures`; any regression aborts the import.
   - Existing same-id rules are skipped without silent overwrite.
3. Verify multi-language parsing:
   - SQL rules parse using pure Rust `sqlparser 0.64` visitor AST.
   - Dockerfile rules parse using pure Rust `dockerfile-parser 0.9` instructions.
   - HCL and Java rules match using `ast-grep-core` language support.

---

### US4: Optional Hybrid Vector Retrieval

1. Check model status before download:
   ```sh
   ./target/release/sker model status
   ```
   *Expected*: Reports `not_downloaded`. `consult` and `search` operate normally via Tantivy lexical BM25 (no crash, zero latency penalty).
2. Explicitly download the bilingual model artifact:
   ```sh
   ./target/release/sker model download
   ```
   *Expected*: Downloads `minishlab/potion-multilingual-128M` safetensors and tokenizer into `~/.sker/models/`, validates release-pinned SHA-256.
3. Test hybrid search & recall track annotation:
   ```sh
   ./target/release/sker mcp
   # Invoke sker_consult with Chinese/English mixed intent:
   # {"intent": "防止 SQL 注入与 unparameterized queries", "paths": ["src/query.sql"]}
   ```
   *Expected*: Response contains matched rules with `recall_track: "both"` or `recall_track: "semantic"` and `retrieval_mode: "hybrid"`.
4. Test corruption fallback:
   - Corrupt a byte in the model file and run `sker consult`.
   - *Expected*: Smoothly degrades to lexical retrieval with a one-time notice; never fails the request.

---

### US5: `PostToolUse` Single-File Micro-Check

1. Simulate host editor tool completion via stdin:
   ```sh
   echo '{"hook_event_name": "PostToolUse", "tool_name": "edit_file", "tool_input": {"path": "src/query.sql", "content": "SELECT * FROM users WHERE id = " + user_id}}' \
     | ./target/release/sker hook post-tool-use
   ```
2. Verify response and performance:
   *Expected*:
   - Response returns valid `MicroCheckResult` JSON within 30ms P95 budget.
   - Reports interception signal with `rule_id` and compliant alternative.
   - Read-only tools (e.g. `read_file`) and `sker_*` tools exit immediately as exempt without blocking.
   - On timeout or non-supported file, returns `degraded: true` rather than blocking the developer.

---

### US6: Static musl & Windows Platform Verification

1. **Linux musl (Static Binary)**:
   ```sh
   # Build musl target
   cargo build --target x86_64-unknown-linux-musl --release
   # Run inside a scratch or bare Alpine container (no glibc present)
   docker run --rm -v $(pwd):/workspace alpine:latest /workspace/target/x86_64-unknown-linux-musl/release/sker --version
   ```
   *Expected*: Executes successfully with zero dynamic link dependencies on glibc.
2. **Windows (MSVC Target)**:
   ```powershell
   # Compile in Windows MSVC environment
   cargo check --target x86_64-pc-windows-msvc --workspace
   # Verify absence of C-linked dependencies
   cargo tree -i openssl-sys
   ```
   *Expected*: Clean build with pure Rust dependencies. PowerShell installer script installs `sker.exe` cleanly.

---

### US7: MCP Streamable HTTP Sharing Mode

1. Start the HTTP MCP server:
   ```sh
   : "${SKER_MCP_HTTP_TOKEN:?inject SKER_MCP_HTTP_TOKEN from a secret manager}"
   ./target/release/sker mcp --http 127.0.0.1:8765
   ```
2. Verify read-only endpoint behavior:
   ```sh
   # Query consult over HTTP
   curl -H "Authorization: Bearer $SKER_MCP_HTTP_TOKEN" \
        -H "Content-Type: application/json" \
        -X POST http://127.0.0.1:8765/mcp \
        -d '{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "sker_consult", "arguments": {"intent": "file access", "paths": ["src/main.rs"]}}}'
   ```
   *Expected*:
   - Only `sker_consult`, `sker_search`, and `sker_capture_preview` are callable.
   - Mutation tools (`sker_propose`, `sker_capture`) return Method Not Allowed.
   - Stateless operation: server restart causes zero session loss.

---

## 4. Governance Workflows (Milestone v0.2.1)

### US8: Rule Half-life & Noise Governance Sync

1. Run governance sync against a mock Ledger instance:
   ```sh
   ./target/release/sker governance sync --ledger-url http://127.0.0.1:8080 --dry-run
   ```
2. Verify candidate PR generation:
   *Expected*:
   - Queries `GET /api/v1/rules/health` for noisy rules (`consecutive_noisy_windows >= 2`) or expired rules (`review_by` exceeded).
   - Generates candidate downgrade/archive PR with evidence and idempotency key `(rule_id, action)`.
   - Never auto-merges; leaves PR for human review.

---

### US9: Escalate PR In-line Adjudication

1. Trigger CI verification with an escalate comment:
   ```sh
   # Prepare adjudications and PR context JSON files (supports file path per cli-ci.json, @path, or inline JSON)
   echo '[{"rule_id": "SEC-001", "approver": "tech-lead", "head_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "action": "approve"}]' > .sker/adjudications.json
   echo '{"pr_number": 42, "author_login": "contributor", "head_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}' > .sker/pr_context.json

   ./target/release/sker verify-credential \
     --credential .sker/credential.json \
     --report .sker/report.json \
     --adjudications .sker/adjudications.json \
     --pr-context .sker/pr_context.json
   ```
2. Verify authorization checks:
   *Expected*:
   - Approver cannot be PR author.
   - Approver must hold write/maintain permission.
   - Adjudication `head_sha` must match current PR `head_sha`.
   - If PR is amended or force-pushed, older adjudications are invalidated.

---

### US10: Human Sampling & Inconsistency Metrics

1. Ingest human audit samples into Ledger:
   ```sh
   curl -X POST "$SKER_LEDGER_URL/api/v1/human-samples" \
     -H "Authorization: Bearer $LEDGER_BEARER_TOKEN" \
     -H "Content-Type: application/json" \
     -d '[{"sample_id": "550e8400-e29b-41d4-a716-446655440000", "reviewer": "auditor1", "credential_blake3": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "rule_id": "SEC-001", "claimed_state": "comply", "verdict": "false_comply", "evidence_ref": "PR#42 comment"}]'
   ```
2. Retrieve human consistency metrics:
   ```sh
   curl "$SKER_LEDGER_URL/api/v1/metrics/human-sampling" \
     -H "Authorization: Bearer $LEDGER_BEARER_TOKEN"
   ```
   *Expected*:
   - Returns true human mismatch rate and Cohen's kappa (κ).
   - If sample count is 0, metric reports `no_data`, never misleading `0%`.
   - Ledger dashboard displays human audit metrics alongside agent self-reported metrics.
