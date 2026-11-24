# Implementation Plan: Sker v0.2 — 联邦同步、零摩擦草拟与治理闭环

**Branch**: `003-sker-v0.2` | **Date**: 2026-11-23 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `/specs/003-sker-v0.2/spec.md`

## Summary

在既有七成员 Rust workspace 上原地扩展，交付两个里程碑：**v0.2.0 核心推广包**（US1 远端联邦同步、US2 capture 草拟、US3 四语言预设包、US4 可选双语混合检索、US5 PostToolUse 微检、US6 musl/Windows 发布、US7 MCP Streamable HTTP）与 **v0.2.1 治理闭环包**（US8 治理候选 PR、US9 escalate PR 内裁决、US10 HumanSample 抽样核验）。技术路径：ureq+flate2+tar 内容寻址缓存与 SHA-256 锁；ast-grep（HCL/Java）+ sqlparser（SQL）+ dockerfile-parser（Dockerfile）多语言分发层；safetensors+tokenizers 纯 Rust 配方自研薄词向量层（不采用 model2vec-rs，其特性会引入 C/C++）；rmcp 3.10 `transport-streamable-http-server` 挂载既有 axum 0.8；tantivy 关闭默认 zstd 特性移除既有 C 依赖；dist 0.34 追加 musl 双架构与 Windows MSVC + powershell installer。全部跨 Crate 类型入 `sker-schema`，契约冻结于本目录 `contracts/`。

## Technical Context

**Language/Version**: Rust edition 2024（workspace 既定）

**Primary Dependencies**: 既有：ast-grep-core/language/config 0.51.3、gix 0.90.0、rmcp 3.10.0（**新增特性 `transport-streamable-http-server`**）、tantivy 0.27（**改 `default-features=false, features=["mmap","stopwords","lz4-compression","stemmer"]`，移除 zstd-sys**）、blake3、sha2、rkyv 0.8、schemars 1.2、serde/serde_yaml_ng、tokio、clap、globset、axum 0.8、sqlx 0.8（rustls）、ureq 3.5.2。新增：`flate2 1.1`（rust_backend）、`tar 0.4`、`sqlparser 0.64`（visitor）、`dockerfile-parser 0.9`、`safetensors 0.8`、`tokenizers 0.23`（**`default-features=false, features=["fancy-regex"]`**）、`unicode-normalization 0.1`。禁止引入：openssl-sys、git2、onig_sys、esaxx-rs/cpp、zstd-sys、ONNX 运行时（research.md R1–R6）。

**Storage**: 本地：`.sker.yaml`/`.sker.lock`/`.sker/bundle.rkyv`/`.sker/proposals/`（既有）+ `~/.sker/cache/playbooks/<sha256>/`（内容寻址缓存）+ `~/.sker/models/<model_id>/`（可选模型）+ `presets/`（内嵌预设源）。服务端：Ledger PostgreSQL 16+ 新增 `human_samples` 表与抽样指标视图（迁移 0003）。

**Testing**: `cargo test --workspace && cargo clippy --workspace -- -D warnings`（宪法门禁）；每 Crate 单元 + 边界测试；每条确定性规则正反 fixtures；新增负向依赖门禁（`cargo tree -i` 审计禁入 crate）；契约测试对照 `contracts/` 冻结文件；musl/Windows 发布前同一核心验收用例集（quickstart.md）。

**Target Platform**: v0.2.0 阻塞验收：macOS arm64/x86_64、Linux GNU x86_64/arm64（既有）+ **Linux musl x86_64/arm64（全静态）+ Windows x86_64 MSVC（正式）**。

**Project Type**: 多 Crate Rust CLI/编译器/分析器/检索器 + 本地与共享 MCP 服务 + 可选治理 Web 服务 + GitHub composite action。

**Performance Goals**: PostToolUse 单文件微检 P95 ≤30ms（参考环境热缓存）；默认检索冷启动 ≤2s 零模型下载；本地增量 check P95 ≤200ms（既有）；常驻指导 ≤300 tokens（既有）。

**Constraints**: consult/check/CI 完全离线；锁定缓存无 TTL；凭据仅环境变量注入严禁入 yaml/lock；模型 SHA-256 随发行版 pinned；HTTP 共享端点严格只读（consult/search/capture_preview）；Agent 声明不是证据；一切规则变更仅人工合并生效；上下文成本与规则数解耦。

**Scale/Scope**: 20 人多语言团队、500+ 规则；语言面扩展至 Go/Python/TS/YAML-Infra/Rust + SQL/Dockerfile/HCL/Java；10 个用户故事、两个发布里程碑。

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate | Status | Evidence |
|---|---|---|
| I. Git 唯一真源，人工签批唯一生效 | PASS | capture 产物恒 pending（FR-008）；治理仅候选 PR（FR-026）；escalate 裁决须非作者授权人类（FR-027）；HumanSample 不改规则（FR-032） |
| II. 核心工作流离线 | PASS | 锁定缓存无 TTL 断网可用（FR-004）；模型未下载退回词法（FR-015）；HTTP/Ledger 不可达不阻塞本地（FR-023/026） |
| III. 确定性/语义分轨 | PASS | capture 不可确定性输入诚实拒绝（FR-009）；微检语义信号仅标记不裁决（FR-018）；契约 track 字段保留 |
| IV. 上下文成本与规则数解耦 | PASS | 预设按需导入（FR-012）；检索仅取相关上下文；常驻指导上限不变 |
| V. 跨 Crate 共享 Schema | PASS | 全部新类型入 sker-schema（data-model.md）；contracts/crate-traits.rs 冻结边界 |
| Rust Constraints（零新增 C） | PASS | 新增依赖全纯 Rust（research.md R1–R6）；tantivy 特性修正移除既有 zstd-sys；tokenizers 关 onig+esaxx_fast；不采用 model2vec-rs 默认/fancy-regex 特性（含 C/C++）；既有 tree-sitter/ring C 基线见 Complexity Tracking |
| Quality Gates | PASS | 每 Crate 单元/边界测试 + 规则正反 fixtures + 负向依赖审计 + 发布验收用例集（quickstart.md） |

### Post-design Constitution Check

| Principle | Status | Design evidence |
|---|---|---|
| Git 唯一真源 | PASS | Proposal 状态机 pending→in_review→merged 全人工；GovernanceCandidatePR 仅人类合并；EscalateAdjudication 绑定 head_sha 防追加绕过 |
| 离线兜底 | PASS | 缓存/词法/本地 stdio 三层降级路径均冻结于契约；sync/模型下载/governance 全部显式触发 |
| 双轨分离 | PASS | entry-schema engine 字段按语言分发仍属确定性轨道；CaptureReport `not_deterministic` 诚实结论；MicroCheckResult degraded 状态不伪装 |
| 有界上下文 | PASS | MCP 输出仅选中规则；capture_preview 返回单候选；HTTP 无全库导出工具 |
| 共享 Schema | PASS | data-model.md 全部实体标注 sker-schema 归属；contracts 五文件与之一致 |
| Rust 约束 | PASS | 无新 C 依赖；依赖审计门禁入 CI；ring/tree-sitter 为 v0.1 已批准基线且未扩大 |
| Quality gates | PASS | quickstart.md 含 workspace 测试、clippy、契约测试、四语言 fixtures、musl/Windows 验收与依赖审计命令 |

无宪法违规需要豁免；无新增依赖例外。

## Project Structure

### Documentation (this feature)

```text
specs/003-sker-v0.2/
├── plan.md              # This file
├── research.md          # Phase 0：12 项依赖查证与决策
├── data-model.md        # Phase 1：实体/字段/状态迁移
├── quickstart.md        # Phase 1：端到端验证指南
├── contracts/           # Phase 1：冻结契约（见下）
│   ├── crate-traits.rs
│   ├── entry-schema.json
│   ├── mcp-tools.json
│   ├── ledger-openapi.yaml
│   ├── cli-ci.json
│   └── README.md
└── tasks.md             # Phase 2 output ($speckit-tasks - NOT created by $speckit-plan)
```

### Source Code (repository root)

```text
crates/
├── sker-schema/src/
│   ├── traits.rs            # + RemotePlaybookSync / CaptureEngine / PresetCatalog /
│   │                        #   MicroChecker / GovernanceProposer / AdjudicationVerifier
│   ├── errors.rs            # + SyncError / CaptureError / PresetError / GovernanceError /
│   │                        #   AdjudicationError / HumanSampleError
│   ├── rule.rs              # Language + sql/dockerfile/hcl/java；RuleSignal + engine
│   ├── sources.rs (新)      # RemotePlaybookRef / RemoteLock / CachedArchiveMeta
│   ├── capture.rs (新)      # CaptureInput / CaptureReport / FixtureResult
│   ├── retrieval.rs (新)    # RetrievalMode / RecallTrack / ModelManifest
│   ├── governance.rs (新)   # GovernanceCandidatePR / HealthSnapshot 扩展
│   ├── adjudication.rs (新) # EscalateAdjudication / AdjudicationContext
│   └── ledger.rs            # + HumanSample / HumanSampleVerdict / 抽样 MetricKey
├── sker-compiler/src/
│   ├── sources.rs           # extends 双远端形态解析 + token_env；sync/prune 入口
│   └── remote.rs (新)       # ureq+flate2+tar 拉取、SHA-256 双锁、内容寻址缓存
├── sker-analyzer/src/
│   ├── lang/ (新)           # 多语言分发层：ast-grep(Hcl/Java) / sql.rs(sqlparser) /
│   │                        #   dockerfile.rs(dockerfile-parser)
│   ├── capture.rs (新)      # 结构模式泛化 + fixtures 生成 + 回归门禁
│   └── credential_verify.rs # + 裁决绑定校验（head_sha/非作者/权限）
├── sker-retriever/src/
│   ├── lib.rs               # tantivy 特性修正；混合融合排序
│   └── vector.rs (新)       # safetensors+tokenizers 薄加载层、SHA-256 pinned 校验、降级
├── sker-mcp/src/
│   ├── hook.rs              # + PostToolUse 单文件微检（30ms 预算、degraded 如实）
│   ├── tools.rs             # + sker_capture / sker_capture_preview
│   └── http.rs (新)         # axum 0.8 挂载 StreamableHttpService（NeverSessionManager、
│                            #   legacy_session_mode=false、json_response、allowed_hosts、
│                            #   可选 Bearer middleware、只读工具子集）
├── sker-cli/src/commands/
│   ├── sync.rs (新)         # sker sync / sker cache prune
│   ├── capture.rs (新)      # sker capture
│   ├── preset.rs (新)       # sker preset list / import
│   ├── model.rs (新)        # sker model download / status
│   ├── governance.rs (新)   # sker governance sync（v0.2.1）
│   └── interaction.rs       # mcp --http <addr>；verify-credential 裁决输入
├── presets/ (新，仓库根)     # preset-{sql,dockerfile,hcl,java}/ 规则 YAML + fixtures
├── apps/sker-ledger/
│   ├── migrations/0003_human_samples.sql (新)
│   ├── src/routes.rs        # + POST /api/v1/human-samples、GET /api/v1/metrics/human-sampling
│   ├── src/health.rs        # + consecutive_noisy_windows / review_by / days_since_last_hit
│   └── src/dashboard.html   # + 抽样核验面板（人工指标与自报指标分列）
├── action/
│   ├── scripts/verify-pr.sh # + escalate 裁决解析与平台复核
│   └── scripts/adjudicate.sh (新) # /sker approve-escalate 评论 → 裁决 JSON → verify-credential
└── dist-workspace.toml      # + musl 双架构、windows-msvc、powershell installer
```

**Structure Decision**: 原地扩展七成员 workspace，不新增 Crate（宪法边界最小化）；多语言引擎、向量层、HTTP 传输均为既有 Crate 内新模块。全部交换类型入 `sker-schema`。契约冻结目录沿用 v0.1 模式（`specs/*/contracts/`），实现以 `include_str!` 对照冻结文件做契约测试。

### 里程碑与实施顺序

| 阶段 | 内容 | 依赖 |
|---|---|---|
| M0 基础 | tantivy 特性修正 + 依赖审计门禁 + Language/engine schema 扩展 + crate-traits 冻结类型落地 | 无 |
| M1（v0.2.0 P1） | US1 remote.rs+sync/prune → US3 预设包（依赖多语言层）→ US2 capture（依赖多语言层+validate_fixtures） | M0 |
| M2（v0.2.0 P2） | US4 vector.rs+混合召回；US5 PostToolUse 微检 | M0 |
| M3（v0.2.0 P3） | US6 dist 目标+验收用例集；US7 http.rs 只读共享 | M1/M2 |
| M4（v0.2.1） | US8 governance sync（依赖 Ledger health 扩展）→ US9 裁决链（action+verify-credential）→ US10 HumanSample（Ledger 迁移+看板） | v0.2.0 发布 |

### Windows / musl 适配策略（US6）

- **路径与换行**：全部文件操作经 `std::path::Path`；fixture/锁路径序列化统一 `/` 分隔、读取时平台规范化；文本比较沿用既有 whitespace 规范化锚点。
- **Hook/MCP 协议**：stdin/stdout JSON 行协议与平台无关；Windows 宿主适配文档给出 PowerShell 注册示例；`sker hook` 退出码语义不变。
- **安装**：dist `powershell` installer（irm|iex）+ 既有 shell installer（macOS/Linux）；musl 产物全静态，无 glibc 依赖，容器/旧发行版直接运行。
- **CI 脚本边界**：`action/` bash+Node 脚本仅运行于 GitHub Linux runner，不受 Windows 目标影响；Windows 验收对象是 `sker` 二进制本身（install/compile/consult/check/capture/hook/mcp 用例集）。
- **musl 注意**：ring C/asm 在 musl 双架构可构建（dist CI 已处理）；验收含无 glibc 容器运行测试。

### 30ms 微检预算设计（US5）

常驻热缓存（bundle rkyv 一次加载）→ 单文件作用域裁剪（globset 先筛规则）→ 预编译 ast-grep 模式匹配 + 信号提取 → 结果 JSON 回注。超时/超大文件/二进制 → 如实 degraded 放行，完整 check 与 CI 兜底。P95 以参考环境基准测试验证（benches 新增 post_tool_use 基准）。

## Complexity Tracking

> 无新增宪法违规。以下为既有基线的如实披露（非本特性引入的例外）：

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|-------------------------------------|
| tree-sitter C 运行时（既有，ast-grep-core 非可选依赖） | 宪法指定 ast-grep 为结构分析库，其依赖树自带 C 运行时；v0.1 已入树 | 替换 ast-grep 需修订宪法且无纯 Rust 等价结构匹配库 |
| ring C/asm（既有，rustls crypto provider） | sqlx `tls-rustls-ring` 与 ureq 默认 TLS 后端；v0.1 已入树 | 纯 Rust provider rustls-rustcrypto 官方标注不可生产使用 |
| zstd-sys（既有，tantivy 默认特性） | **本特性移除**：改非默认特性，无功能损失 | 保留即违反零新增 C 红线的精神，已修正 |