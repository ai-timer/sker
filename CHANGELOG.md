**English** | [简体中文](CHANGELOG.zh-CN.md)

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - Unreleased

### Added
- **Transparent Auto-Compile**: `check`, `consult`, `search`, `hook`, and `mcp` compute a deterministic source fingerprint over the `.sker.yaml` chain, `.sker.lock`, `.sker/rules/**`, and `.sker/detectors/**`, then silently rebuild `.sker/bundle.rkyv` and `.sker/bundle.sha256` when the bundle is missing or stale. Rebuilds serialize on the exclusive `.sker/.compile.lock` file lock, write temporary files followed by atomic renames, and never modify Git-tracked `AGENTS.md` / `SKILL.md`.
- **`sker compile --check`**: read-only CI gate verifying bundle freshness/integrity and `AGENTS.md` / `SKILL.md` projection drift (exit `0` fresh, `1` drift or staleness, `2` invalid configuration, `min_version` mismatch, or I/O error).
- **`--no-auto-compile`**: disables implicit rebuilds for `check`, `consult`, `search`, `hook`, and `mcp`; a missing, stale, legacy-headerless, or version-mismatched bundle fails with exit code `2` and instructs the user to run `sker compile`.
- **16-byte bundle header**: `.sker/bundle.rkyv` starts with magic `SKER`, `format_version`, `schema_version`, and `payload_len`; legacy or version-mismatched caches are rebuilt safely instead of surfacing `corrupt bundle archive`, while truncated or hash-mismatched payloads remain explicit integrity errors.
- **`min_version` guard**: `.sker.yaml` `min_version` and the `.sker-version` file declare the minimum CLI version; the stricter (higher) declaration wins with a warning naming both sources, and an outdated binary aborts with exit code `2` before reading or rebuilding any cache.
- **Monorepo upward discovery**: without `--repo`, Sker walks upward from the current directory to the nearest `.sker.yaml` (stopping at the `.git` directory or a worktree/submodule `.git` file), stores the bundle in that active root, inherits ancestor rules and `extends` from the `.git` root inward, and rejects sub-package attempts to downgrade ancestor `BLOCK` rules; an explicit `--repo <path>` always overrides discovery.
- **Zero-script npm distribution**: `@ai-timer/sker` plus five platform packages (`darwin-arm64`, `darwin-x64`, `linux-x64-musl`, `linux-arm64-musl`, `win32-x64`) resolved through `optionalDependencies`, with no `postinstall` or other install-time lifecycle scripts, and a launcher that forwards arguments, stdio, and exit codes to the native binary.
- **PyPI binary wheels**: `sker-cli` exposes the `sker` command for `pip install sker-cli` and `uvx --from sker-cli sker`, with no Rust toolchain or C compiler required.
- **`.pre-commit-hooks.yaml`**: repository-root hook manifest defining `sker-check` and `sker-compile-check`.
- **`cargo-binstall` metadata**: `[package.metadata.binstall]` maps the `cargo-dist` GitHub Release archives, including the Windows `.zip` override, for `cargo binstall --git https://github.com/ai-timer/sker sker`.
- **Portable wrapper**: `sker init --wrapper` generates `.sker/bin/skerw` (POSIX `sh`) and `.sker/bin/skerw.cmd` (Windows), resolving `./node_modules/.bin/sker` → `PATH` `sker` → `~/.sker/cache/bin/vX.Y.Z/`, downloading and SHA-256-verifying the pinned release when needed, and defaulting to fail-closed (one-line install command, non-zero exit) with an opt-in `skip` policy outside CI.
- **Unified MCP/Hook resolution**: `sker init` and `sker agent` emit `npx --no-install sker` or `.sker/bin/skerw` in `.mcp.json` and host hook configurations instead of a bare `sker` command.
- **Ecosystem-aware `sker init`**: detects `package.json`, `pyproject.toml`, `Cargo.toml`, `.husky/`, `lefthook.yml`, and `.pre-commit-config.yaml`, and prefers shareable Git hook configuration over `.git/hooks/`.
- **Isolated ecosystem publishing**: `.github/workflows/publish-ecosystems.yml` runs after the `Release` workflow via `workflow_run`, verifies downloaded archives with `sha256sum -c sha256.sum`, and publishes npm and PyPI artifacts behind step-level credential checks that skip cleanly when `NPM_TOKEN` / `PYPI_API_TOKEN` are absent and fail when a configured credential errors.

### Changed
- `PostToolUse` micro-checks run Auto-Compile before starting the 30 ms watchdog, so lock wait and rebuild time never consume the single-file budget; `MicroCheckResult.auto_compiled` records that a rebuild happened.
- Bilingual documentation (English and Simplified Chinese) now covers Auto-Compile, `min_version` / `.sker-version`, Monorepo usage, npm/PyPI/`cargo-binstall`/`mise` installation, `.sker/bin/skerw`, MCP/Hook resolution, shared Git hooks, and troubleshooting.

### Compatibility
- The `sker check --ci` invocation, exit codes, atomic report writing, and CheckReport schema are unchanged; v0.2 commands and adjudication semantics remain backward compatible.

## [0.2.0] - 2026-11-30

### Added
- **Remote playbook federation**: HTTPS archive sync with rustls certificate and hostname verification, archive/content SHA-256 pinning, content-addressed cache, offline locked-cache compilation, and safe cache pruning.
- **Deterministic rule capture**: structural proposal synthesis with generated positive/negative fixtures; preview is read-only and persisted capture creates a pending proposal only.
- **Embedded preset packs**: SQL, Dockerfile, HCL, and Java rules available through `sker rule template list/import`.
- **Optional hybrid retrieval**: release-pinned safetensors model and tokenizer SHA-256 validation, corruption quarantine, and Tantivy BM25 fallback when no model is installed.
- **Streamable HTTP MCP**: token-authenticated read-only exposure of `sker_consult`, `sker_search`, and `sker_capture_preview`; mutation tools are rejected with HTTP 405.
- **PostToolUse micro-check**: single-file deterministic checks with explicit degraded outcomes and a 30 ms P95 performance budget.
- **Governance and human review**: idempotent governance PR updates, non-author/permission/current-`head_sha` adjudication binding, HumanSample ingestion, false-compliance rate, and Cohen's kappa metrics.
- **Cross-platform release plan**: Linux musl (x86_64/aarch64), Windows x86_64 MSVC, and PowerShell installer targets.

### Fixed
- Fixture and detector paths now resolve relative to each loaded rule source, including remote cache roots and `--repo` compilation, instead of depending on the process working directory.
- Local HTTPS test fixtures use a dedicated CA-signed localhost leaf without disabling certificate or hostname verification.
- `review_by` / `reviewBy` is a strongly typed `CalendarDate` (`YYYY-MM-DD`, OpenAPI `format: date`) end to end: RFC3339 timestamps are rejected with HTTP 422 at ingestion, rule-health responses echo plain calendar dates, and the overdue boundary matches `CalendarDate::is_overdue_at` (a rule is overdue from 00:00 UTC the day after `review_by`, never on the review day itself) in both `sker-schema` and `rule_health.sql`.

### Compatibility
- Workspace, installer, GitHub Action, and Ledger image defaults are unified at `0.2.0` / `v0.2.0`.

## [0.1.1-preview] - 2026-11-22

### Changed
- **统一包名为 `sker`**：CLI crate 的 `[package].name` 由 `sker-cli` 改为 `sker`（目录仍为 `crates/sker-cli/`，二进制名仍为 `sker`）。Homebrew 公式统一为 `sker.rb`（`brew install ai-timer/tap/sker`），安装脚本统一为 `sker-installer.sh`，产物为 `sker-<target>.tar.xz`；`cargo-dist` 不再为 Ledger 生成安装器。
- **`sker init` 最小化原则**：未传 `--agent` 时仅生成 `.sker.yaml`、`.sker/rules/`、`AGENTS.md`、`.gitignore` 与 `.sker/bundle.*`；$HOME 探测只打印 `hint`，绝不注入宿主配置；默认 `universal` 不写 `.mcp.json`。
- **`sker doctor`**：默认 `universal` 缺失 `.mcp.json` 时输出 `SKIP optional universal MCP`（不再判 FAIL）；`init` → `doctor` → `check` 在全新空仓全部退出码 0。
- **统一 `.gitignore`**：init 与本仓一致忽略 `.sker/bundle.*`、`.sker/cache/`、`.sker/tmp/`、`.sker/check.json`、`.sker/report.json`、`*.sarif`、`sker-report.json`、`sker-check-report.json`；**绝不忽略 `.sker/credential.json`**（Agent PR 凭据必须可提交）。CI（本仓 workflow 与复合 Action）在 `check --ci` 前先 `sker compile` 重建规则包。
- **Sker Ledger 转为可选组件**：通过 `ghcr.io/ai-timer/sker-ledger` 容器镜像分发（`v*` Tag 触发原生 linux/amd64 构建），`docker-compose.yml` 默认拉取镜像开箱即用；仅使用 `sker` CLI 与 CI 门禁完全无需部署 Ledger 或 PostgreSQL。

### Fixed
- **非规约作用域文件不再误触发 incomplete（exit 2）**：仅当变更文件命中至少一条激活确定性规约的 scope（且未命中 exemptions）却无解析器时才记入 `unsupported_paths`；LICENSE、Dockerfile、.sql、.html 等无覆盖文件不再阻断。

## [0.1.0-preview] - 2026-11-19

Sker 首个公开预览版发布！面向 AI 编码代理（Coding Agents）的负面知识护栏与可审计合规编译器。

### Added
- **Core Architecture & Schema (`sker-schema`)**:
  - 定义 Playbook、Rule Entry、CheckReport、Credential、Baseline 等核心类型；
  - 基于 RFC 8785 规范化 JSON 与 BLAKE3 实现防篡改凭据校验。
- **Compiler & Fixture Harness (`sker-compiler`)**:
  - 支持多源规则解析、无环 DAG 验证及依赖校验；
  - 强制确定性规则正例/反例（positive/negative fixtures）自动化回归。
- **Incremental Analyzer (`sker-analyzer`)**:
  - 基于纯 Rust `gix` 实现毫秒级增量 Git diff 提取；
  - 集成 `ast-grep` 支持 Go、Python、TypeScript、YAML 等多语言语法规则检测。
- **Offline Retriever (`sker-retriever`)**:
  - 基于 Tantivy 构建离线词法与路径标签索引，保持 Agent 常驻上下文 O(1) 成本。
- **Model Context Protocol (`sker-mcp`)**:
  - 实现 MCP 协议规范，为 Coding Agents 提供 `sker_consult` 与 `sker_search` 工具。
- **Unified CLI (`sker-cli`)**:
  - 提供 `compile`, `check`, `consult`, `search`, `attest`, `propose`, `replay`, `init`, `doctor`, `baseline`, `mcp`, `hook` 等 12 个子命令。
- **GitHub Composite Action (`action/`)**:
  - 生产级 PR 门禁，支持 SARIF 上传、幂等合规矩阵评论与 Agent 凭据验证。
- **Ledger Telemetry Server (`apps/sker-ledger`)**:
  - 基于 Axum 与 SQLx 的异步遥测账本，监控规则触发率与信噪比（SNR）。
- **Multi-Platform Release Pipeline**:
  - 基于 `cargo-dist` 自动化跨平台构建（macOS/Linux aarch64 & x86_64）及 Homebrew Tap 发布。
