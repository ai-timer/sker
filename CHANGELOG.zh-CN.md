[English](CHANGELOG.md) | **简体中文**

# 更新日志 (Changelog)

本项目的所有重要变更都将记录在此文件中。

格式基于 [Keep a Changelog](https://keepachangelog.com/en/1.0.0/)，
并且本项目遵循 [语义化版本控制 (Semantic Versioning)](https://semver.org/spec/v2.0.0.html)。

## [Unreleased]

## [0.2.0] - 2026-11-30

### Added
- **远程规约库联邦（Remote playbook federation）**：支持通过 HTTPS 同步归档（基于 rustls 进行证书与主机名校验）、归档/内容 SHA-256 固定、内容寻址缓存、离线锁定缓存编译以及安全缓存清理。
- **确定性规则捕获（Deterministic rule capture）**：结构化提案合成并自动生成正例/反例（positive/negative fixtures）；预览模式为只读，持久化捕获仅创建待审核提案。
- **内置预设包（Embedded preset packs）**：通过 `sker rule template list/import` 提供 SQL、Dockerfile、HCL 与 Java 规则包。
- **可选混合检索（Optional hybrid retrieval）**：支持发布版本固定的 safetensors 模型与分词器 SHA-256 校验、损坏隔离，以及未安装模型时的 Tantivy BM25 回退。
- **Streamable HTTP MCP**：基于令牌认证的只读暴露 `sker_consult`、`sker_search` 与 `sker_capture_preview`；变更类工具返回 HTTP 405 拒绝。
- **PostToolUse 微检查（PostToolUse micro-check）**：单文件确定性检查，支持显式降级结果与 30 ms P95 性能预算。
- **治理与人工评审（Governance and human review）**：幂等治理 PR 更新、非作者/权限/当前 `head_sha` 裁决绑定、HumanSample 采集、误合规率（false-compliance rate）与 Cohen's kappa 指标。
- **跨平台发布计划**：支持 Linux musl（x86_64/aarch64）、Windows x86_64 MSVC 与 PowerShell 安装器目标。

### Fixed
- 修复 fixture 与 detector 路径解析：现相对于各自加载的规则源（包括远程缓存根目录与 `--repo` 编译）进行解析，不再依赖进程当前工作目录。
- 本地 HTTPS 测试 fixture 使用专用的 CA 签发 localhost 叶证书，无需禁用证书或主机名校验。
- `review_by` / `reviewBy` 在端到端全链路中采用强类型 `CalendarDate`（`YYYY-MM-DD`，OpenAPI `format: date`）：入库时拒绝 RFC3339 时间戳并返回 HTTP 422，rule-health 响应返回纯日历日期，且 `sker-schema` 与 `rule_health.sql` 中的逾期边界均与 `CalendarDate::is_overdue_at` 一致（规则自 `review_by` 次日 00:00 UTC 起算逾期，评审当日不计逾期）。

### Compatibility
- Workspace、安装器、GitHub Action 与 Ledger 镜像默认值统一为 `0.2.0` / `v0.2.0`。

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
