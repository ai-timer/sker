[English](CHANGELOG.md) | **简体中文**

# 更新日志 (Changelog)

本项目的所有重要变更都将记录在此文件中。

格式基于 [Keep a Changelog](https://keepachangelog.com/en/1.0.0/)，
并且本项目遵循 [语义化版本控制 (Semantic Versioning)](https://semver.org/spec/v2.0.0.html)。

## [Unreleased]

## [0.3.0] - 2026-12-22

### Added
- **透明按需 Auto-Compile**：`check`、`consult`、`search`、`hook`、`mcp` 会针对 `.sker.yaml` 配置链、`.sker.lock`、`.sker/rules/**` 与 `.sker/detectors/**` 计算确定性源码指纹；当产物缺失或过期时静默重建 `.sker/bundle.rkyv` 与 `.sker/bundle.sha256`。重建由 `.sker/.compile.lock` 独占文件锁串行化，先写临时文件再原子替换，且**绝不修改受 Git 跟踪的 `AGENTS.md` / `SKILL.md`**。
- **`sker compile --check`**：只读 CI 门禁，同时校验编译产物新鲜度/完整性与 `AGENTS.md` / `SKILL.md` 投影漂移（退出码 `0` 一致、`1` 存在漂移或过期、`2` 配置非法/`min_version` 不匹配/I/O 错误）。
- **`--no-auto-compile`**：为 `check`、`consult`、`search`、`hook`、`mcp` 关闭隐式重建；产物缺失、过期、缺失魔数头或版本不匹配时立即以退出码 `2` 失败，并提示先执行 `sker compile`。
- **16 字节 Bundle 头**：`.sker/bundle.rkyv` 以魔数 `SKER`、`format_version`、`schema_version` 与 `payload_len` 开头；旧格式或版本不匹配的缓存自动安全重建，不再抛出晦涩的 `corrupt bundle archive`；截断或哈希不匹配的产物仍按完整性错误明确报告。
- **`min_version` 版本防护**：支持 `.sker.yaml` 的 `min_version` 与 `.sker-version` 文件声明最低 CLI 版本；两者冲突时取更严格（更高）版本并提示冲突来源；二进制版本过低时在读取或重建缓存前以退出码 `2` 中止。
- **Monorepo 子目录向上发现**：未传 `--repo` 时，自当前目录逐层向上查找最近的 `.sker.yaml`（到达 `.git` 目录或工作树/子模块 `.git` 文件即停止），产物落盘于该活跃目录，并从 `.git` 根向内继承祖先规则与 `extends`；子包不得静默降级祖先 `BLOCK` 级强制规则；显式 `--repo <path>` 始终优先。
- **零脚本 npm 分发**：`@ai-timer/sker` 主包 + 五个平台子包（`darwin-arm64`、`darwin-x64`、`linux-x64-musl`、`linux-arm64-musl`、`win32-x64`）通过 `optionalDependencies` 解析，主包与子包均不含 `postinstall` 等安装期生命周期脚本；JS 入口完整透传参数、标准流与退出码。
- **PyPI 二进制 Wheel**：PyPI 分发包名固定为 `sker-cli` 并暴露 `sker` 命令，支持 `pip install sker-cli` 与 `uvx --from sker-cli sker`，无需 Rust 工具链或 C 编译器。
- **`.pre-commit-hooks.yaml`**：仓库根目录提供标准 Hook 清单，定义 `sker-check` 与 `sker-compile-check`。
- **`cargo-binstall` 元数据**：`[package.metadata.binstall]` 精确映射 `cargo-dist` GitHub Release 归档（含 Windows `.zip` 覆盖），支持 `cargo binstall --git https://github.com/ai-timer/sker sker`。
- **便携 Wrapper**：`sker init --wrapper` 生成 `.sker/bin/skerw`（POSIX `sh`）与 `.sker/bin/skerw.cmd`（Windows），按 `./node_modules/.bin/sker` → `PATH` `sker` → `~/.sker/cache/bin/vX.Y.Z/` 顺序解析，缺失时按锁定版本下载并校验 SHA-256 后缓存；默认严格阻断（输出 1 行安装命令并非零退出），非 CI 环境可选 `skip` 策略。
- **MCP/Hook 统一解析链**：`sker init` 与 `sker agent` 生成的 `.mcp.json` 及宿主 Hook 配置自动采用 `npx --no-install sker` 或 `.sker/bin/skerw`，不再写死裸 `sker` 命令。
- **生态感知 `sker init`**：自动探测 `package.json`、`pyproject.toml`、`Cargo.toml`、`.husky/`、`lefthook.yml` 与 `.pre-commit-config.yaml`，优先生成可提交至 Git 的共享 Hook 配置而非 `.git/hooks/` 单机目录。
- **隔离式生态发布流水线**：`.github/workflows/publish-ecosystems.yml` 通过 `workflow_run` 在 `Release` 完成后触发，使用 `sha256sum -c sha256.sum` 校验下载归档，并以 Step 级凭据判空实现隔离发布：未配置 `NPM_TOKEN` / `PYPI_API_TOKEN` 时安全跳过并记录审计状态，凭据已配置但发布失败时报错暴露真实故障。

### Changed
- `PostToolUse` 微检在启动 30 ms 看门狗之前完成 Auto-Compile，锁等待与重建耗时不再占用单文件预算；`MicroCheckResult.auto_compiled` 标识本次是否触发了自动编译。
- 英文与简体中文双语文档已同步覆盖 Auto-Compile、`min_version` / `.sker-version`、Monorepo 用法、npm/PyPI/`cargo-binstall`/`mise` 安装、`.sker/bin/skerw`、MCP/Hook 解析、共享 Git Hook 与故障排查。

### Compatibility
- `sker check --ci` 的调用方式、退出码、原子输出规则与 CheckReport Schema 保持不变；v0.2 命令与裁决语义完全向后兼容。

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
