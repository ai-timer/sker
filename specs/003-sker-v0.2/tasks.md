# Tasks: Sker v0.2 — 联邦同步、零摩擦草拟与治理闭环

**Input**: Design documents from `/specs/003-sker-v0.2/` (`spec.md`, `plan.md`, `data-model.md`, `research.md`, `contracts/*`, `quickstart.md`)  
**Prerequisites**: `specs/003-sker-v0.2/plan.md`, `specs/003-sker-v0.2/spec.md`, `specs/003-sker-v0.2/contracts/*`  
**Execution Topology**:
- **Wave 1 (Phase 1)**: Foundational · 串行筑基（严格限制仅写 `crates/sker-schema/**`），定义全局共享类型与契约 Traits。
- **Wave 2 (Phase 2)**: Core Parallel Lanes · 全并行 [P]（Lane A / Lane B / Lane C / Lane D 目录写锁互斥）。
- **Wave 3 (Phase 3)**: Assembly, CI & Release Config · 全并行 [P]（Lane E / Lane F 目录写锁互斥）。
- **Wave 4 (Phase 4)**: Integration, Benchmarks & Release Gates · 分段门禁（v0.2.0 Gate 与 v0.2.1 Gate）。

> ⚠️ **CRITICAL PROTOCOL FOR PARALLEL SUBAGENTS**:
> 1. 并行 Lane Agent 拥有各自明确指定的目录写锁（Write Lock），**严禁跨目录修改代码**，**严禁修改 `tasks.md` 本文件**！
> 2. **Wave 2 与 Wave 3 期间，严禁任何 Lane Agent 修改根目录 `Cargo.toml`、`Cargo.lock`、`crates/sker-schema/**` 与 `specs/003-sker-v0.2/tasks.md`，所有共享类型与依赖均已在 Wave 1 冻结。**
> 3. 所有任务勾选与状态流转由主控 Coordinator 在合流验收通过后统一维护。
> 4. 每个任务均提供确定的验收命令，必须在所属目录内跑通。

---

## Phase 1: Foundational (Wave 1 · 串行筑基)

**Write Lock**: 根目录 `Cargo.toml`、`Cargo.lock` 与 `crates/sker-schema/**` (串行执行，阻塞后续全部 Lane)  
**Goal**: 在根目录预锁全量纯 Rust 依赖并剔除 C 依赖，在 `sker-schema` 中实现并根导出 Sker v0.2 的全部跨 Crate 共享数据模型、Enum、Trait 接口与错误类型，通过契约编译、单测与零 C 依赖门禁。

- [x] T000 [US1-US7] 在根目录 `Cargo.toml` 的 `[workspace.dependencies]` 预先声明 Sker v0.2 全部新增纯 Rust 依赖与版本特征：`sqlparser = { version = "0.64", default-features = false, features = ["visitor"] }`、`dockerfile-parser = "0.9.0"`、`safetensors = "0.8"`、`tokenizers = { version = "0.23", default-features = false, features = ["fancy-regex"] }`、`flate2 = { version = "1.1", default-features = false, features = ["rust_backend"] }`、`tar = "0.4"`、`rmcp = { version = "3.10.0", features = ["transport-streamable-http-server"] }`；同时将 `tantivy` 0.27 特性调整为 `default-features = false, features = ["mmap", "stopwords", "lz4-compression", "stemmer"]`（彻底去除 `zstd-sys` 隐式 C 依赖）；并在 `crates/sker-retriever/Cargo.toml` 同步更新特性；验收: `cargo check --workspace`
- [x] T001 [US1] 在 `crates/sker-schema/src/sources.rs` 中实现 `RemotePlaybookRef`（含字段 `id: String [a-z0-9_-]`, `url: Url`, `token_env: Option<String>`, `subpath: Option<PathBuf>`）与 `RemoteLock`（含 `archive_sha256: String(64hex)` 与 `content_sha256: String(64hex)`，无 TTL 约束）；验收: `cargo test -p sker-schema -- sources`
- [x] T002 [US3] 在 `crates/sker-schema/src/rule.rs` 中扩展 `Language` 枚举支持 `sql`, `dockerfile`, `hcl`, `java`，并新增 `ParserEngine` 枚举（`ast-grep`, `regex`, `sqlparser`, `dockerfile-parser`）与 `RuleSignal.engine: Option<ParserEngine>`；验收: `cargo test -p sker-schema -- rule`
- [x] T003 [US2] 在 `crates/sker-schema/src/capture.rs` 中实现 `CaptureInput`、`CaptureReport`（`status: accepted | not_deterministic | regression_failed`）、`FixtureResult` 与 `CaptureProposal`（状态固定为 `pending`）；验收: `cargo test -p sker-schema -- capture`
- [x] T004 [US3] 在 `crates/sker-schema/src/preset.rs` 中实现 `PresetSummary`、`ConflictPolicy`（`Skip | Rename`）与 `ImportReport` 结构；验收: `cargo test -p sker-schema -- preset`
- [x] T005 [US4] 在 `crates/sker-schema/src/retrieval.rs` 中实现 `RetrievalMode`（`lexical | hybrid`）、`RecallTrack`（`lexical | semantic | both`）、`ModelManifest` 与 `VectorModelArtifact`（含 release-pinned SHA-256 与 `minishlab/potion-multilingual-128M` 默认元数据）；验收: `cargo test -p sker-schema -- retrieval`
- [x] T006 [US5] 在 `crates/sker-schema/src/microcheck.rs` 中实现 `MicroCheckRequest` 与 `MicroCheckResult`（含 `verdict: pass | intercept | degraded`，degraded 原因 `timeout | unsupported_path | binary | engine_error`，`alternatives` 与 `p95_latency_ms`）；验收: `cargo test -p sker-schema -- microcheck`
- [x] T007 [US8] 在 `crates/sker-schema/src/governance.rs` 中实现 `GovernanceCandidatePR`（幂等键 `(rule_id, action)`）与扩展 `HealthSnapshot`（新增 `consecutive_noisy_windows`, `review_by`, `days_since_last_hit`, `activated_at` 字段）；验收: `cargo test -p sker-schema -- governance`
- [x] T008 [US9] 在 `crates/sker-schema/src/adjudication.rs` 中实现 `EscalateAdjudication`（`rule_id`, `approver`, `head_sha: String(40hex)`, `action: approve | reject`, `adjudicated_at`）与 `AdjudicationContext`；验收: `cargo test -p sker-schema -- adjudication`
- [x] T009 [US10] 在 `crates/sker-schema/src/ledger.rs` 中实现 `HumanSample`（`sample_id: UUID`, `reviewer: String`, `credential_blake3: String(64hex)`, `rule_id: String`, `claimed_state`, `verdict: agree | false_comply`, `evidence_ref: Option<String>`）、`HumanSampleReceipt` 与 `HumanSampleMetrics`；验收: `cargo test -p sker-schema -- ledger`
- [x] T010 [US1] 在 `crates/sker-schema/src/traits.rs` 与 `crates/sker-schema/src/errors.rs` 中完整实现并根导出 `specs/003-sker-v0.2/contracts/crate-traits.rs` 声明的 8 个 Trait（`RemotePlaybookSync`, `CaptureEngine`, `PresetCatalog`, `VectorModelStore`, `MicroChecker`, `GovernanceProposer`, `AdjudicationVerifier`, `HumanSampleSink`）及 6 个对应错误枚举；验收: `cargo check -p sker-schema`
- [x] T011 [US1] 在 `crates/sker-schema/tests/contracts_v02.rs` 中编写契约编译断言与 JSON/YAML 序列化双向测试，验证与 `specs/003-sker-v0.2/contracts/entry-schema.json` 及 `cli-ci.json` 结构一致；并在 Phase 1 结项前强制运行零 C 负向依赖审计门禁：`cargo tree -i openssl-sys`、`cargo tree -i git2`、`cargo tree -i onig_sys`、`cargo tree -i zstd-sys` 计数全部为零，`esaxx-rs` 仅允许纯 Rust 形态（`cargo tree -i esaxx-rs -f "{p} [{f}]"` 严禁出现 `cpp` 特性），锁定干净 Cargo.lock；验收: `cargo test -p sker-schema --test contracts_v02 && cargo tree -i openssl-sys 2>&1 | grep -q 'did not match' && cargo tree -i git2 2>&1 | grep -q 'did not match' && cargo tree -i onig_sys 2>&1 | grep -q 'did not match' && cargo tree -i zstd-sys 2>&1 | grep -q 'did not match' && ! cargo tree -i esaxx-rs -f "{p} [{f}]" | grep -q 'cpp'`

**Checkpoint**: 根依赖预锁完成、五大禁入 C 依赖全部清零、`sker-schema` 导出全部 v0.2 公共契约，`cargo test -p sker-schema && cargo check --workspace` 通过。

---

## Phase 2: Core Parallel Lanes (Wave 2 · 全并行 [P])

**Directory Write Locks**: 严格限制各自目录，互不重叠。

### Lane A — Compiler & Presets (Write Lock: `crates/sker-compiler/**`, `presets/**`)

- [x] T012 [P] [US1] 在 `crates/sker-compiler/Cargo.toml` 中配置 `flate2`、`tar`、`ureq` workspace 依赖引用，确保使用根目录预锁定的纯 Rust 版本；验收: `cargo check -p sker-compiler`
- [x] T013 [P] [US1] 在 `crates/sker-compiler/src/remote.rs` 中实现 `RemotePlaybookSync`，使用 `ureq 3.5.2` (rustls+ring) + `flate2 1.1` (rust_backend) + `tar 0.4` 拉取远端 tar.gz 归档，凭据仅从 `token_env` 指定的环境变量解析，计算并核验归档 SHA-256；验收: `cargo test -p sker-compiler -- remote`
- [x] T014 [P] [US1] 在 `crates/sker-compiler/src/sources.rs` 中实现双 SHA-256 校验与无 TTL 内容寻址缓存 `~/.sker/cache/playbooks/<sha256>/`，并将远端哈希锁入 `.sker.lock`；网络断开时如果缓存与 lock 匹配则静默放行；验收: `cargo test -p sker-compiler -- sources`
- [x] T015 [P] [US1] 在 `crates/sker-compiler/src/cache.rs` 中实现缓存清理逻辑，仅清理未在任何 `.sker.lock` 登记的失效缓存目录；验收: `cargo test -p sker-compiler -- cache`
- [x] T016 [P] [US3] 在 `presets/preset-sql/` 目录下编写 SQL 静态规则（注入防御、无限制查询限制、Drop 拦截）及其 positive/negative fixtures；验收: `cargo test -p sker-compiler --test preset_fixtures`
- [x] T017 [P] [US3] 在 `presets/preset-dockerfile/` 目录下编写 Dockerfile 规则（非 root 用户、latest 标签禁用、敏感密钥扫描）及其 positive/negative fixtures；验收: `cargo test -p sker-compiler --test preset_fixtures`
- [x] T018 [P] [US3] 在 `presets/preset-hcl/` 目录下编写 Terraform/HCL 规则（安全组开放、明文凭证、S3 公开读写）及其 positive/negative fixtures；验收: `cargo test -p sker-compiler --test preset_fixtures`
- [x] T019 [P] [US3] 在 `presets/preset-java/` 目录下编写 Java 规则（反序列化风险、未加盐哈希、XXE 注入）及其 positive/negative fixtures；验收: `cargo test -p sker-compiler --test preset_fixtures`
- [x] T020 [P] [US3] 在 `crates/sker-compiler/src/presets.rs` 中实现 `PresetCatalog` Trait，利用 `include_dir` / `include_str!` 编译期内嵌 `presets/` 目录，实现 `list` 与 `import`（支持 ConflictPolicy::Skip 与 Rename），以 `hcl` 为标准包名并支持 `terraform` 别名映射，导入前必须跑通 `validate_fixtures`；验收: `cargo test -p sker-compiler -- presets`
- [x] T021 [P] [US1] 在 `crates/sker-compiler/tests/remote_sync.rs` 中编写 Mock HTTP Server 远端拉取、恶意 SHA-256 投毒阻断、网络断开离线降级读取缓存的集成测试；验收: `cargo test -p sker-compiler --test remote_sync`

### Lane B — Analyzer & Capture & Microcheck (Write Lock: `crates/sker-analyzer/**`)

- [x] T022 [P] [US3] 在 `crates/sker-analyzer/src/lang/sql.rs` 中集成 `sqlparser 0.64`（features=["visitor"]），实现 SQL AST Visitor 模式遍历与规则断言（支持 Generic, Ansi, PostgreSql, MySql 方言）；验收: `cargo test -p sker-analyzer -- lang::sql`
- [x] T023 [P] [US3] 在 `crates/sker-analyzer/src/lang/dockerfile.rs` 中集成 `dockerfile-parser 0.9.0`，解析 Dockerfile 指令列表并执行结构规则匹配；验收: `cargo test -p sker-analyzer -- lang::dockerfile`
- [x] T024 [P] [US3] 在 `crates/sker-analyzer/src/lang/ast_grep.rs` 中扩展 ast-grep 语言分发，映射 `Language::Hcl` 至 `ast_grep_language::SupportLang::Hcl`，`Language::Java` 至 `SupportLang::Java`；验收: `cargo test -p sker-analyzer -- lang::ast_grep`
- [x] T025 [P] [US3] 在 `crates/sker-analyzer/src/rules.rs` 中统一多语言分发层，根据 `rule.engine` 字段将代码路由至 ast-grep / sqlparser / dockerfile-parser 引擎进行确定性检查；验收: `cargo test -p sker-analyzer -- rules`
- [x] T026 [P] [US2] 在 `crates/sker-analyzer/src/capture/generalize.rs` 中实现纯 Rust 离线结构模式泛化算法，从代码片段或 Git diff 提取最小语法树特征（禁止调用任何外部 LLM）；验收: `cargo test -p sker-analyzer -- capture::generalize`
- [x] T027 [P] [US2] 在 `crates/sker-analyzer/src/capture/fixtures.rs` 中实现正反 fixtures 自动合成，并在内存中运行双向回归测试（正向触发 BLOCK，反向洁净放行）；对于无法确定性抽象的输入诚实返回 `not_deterministic`；验收: `cargo test -p sker-analyzer -- capture::fixtures`
- [x] T028 [P] [US2] 在 `crates/sker-analyzer/src/capture.rs` 中实现 `CaptureEngine` Trait，输出 `pending` 状态 Proposal 至 `.sker/proposals/`，并提供内存无落盘的 `capture_preview`；验收: `cargo test -p sker-analyzer -- capture`
- [x] T029 [P] [US5] 在 `crates/sker-analyzer/src/microcheck.rs` 中实现 `MicroChecker` Trait，利用热驻留 bundle 与单文件 globset 剪枝，预编译 ast-grep/sql/dockerfile 模式，对单文件修改进行极速增量检查；验收: `cargo test -p sker-analyzer -- microcheck`
- [x] T030 [P] [US5] 在 `crates/sker-analyzer/src/microcheck/runner.rs` 中加入执行看门狗超时机制（30ms 预算），若超时、文件超大或为二进制，诚实返回 `degraded: true`，绝不伪装为 pass；验收: `cargo test -p sker-analyzer -- microcheck::runner`
- [x] T031 [P] [US2] 在 `crates/sker-analyzer/tests/v02_analyzer_regressions.rs` 中编写 4 门新语言规则匹配、capture 正反回归门禁、microcheck 30ms 降级等回归测试集；验收: `cargo test -p sker-analyzer --test v02_analyzer_regressions`

### Lane C — Retriever & MCP HTTP (Write Lock: `crates/sker-retriever/**`, `crates/sker-mcp/**`)

- [x] T032 [P] [US4] 在 `crates/sker-retriever/src/vector/weights.rs` 中利用 `safetensors 0.8`（纯 Rust）实现权重张量安全读取，内存对齐加载 F32 静态词向量矩阵；验收: `cargo test -p sker-retriever -- vector::weights`
- [x] T033 [P] [US4] 在 `crates/sker-retriever/src/vector/tokenizer.rs` 中配置 `tokenizers = { version = "0.23", default-features = false, features = ["fancy-regex"] }`，严格关闭 `onig` 与 `esaxx_fast` 特性，实现纯 Rust 分词器加载；验收: `cargo tree -i onig_sys 2>&1 | grep -q 'did not match' && ! cargo tree -i esaxx-rs -f "{p} [{f}]" | grep -q 'cpp'`
- [x] T034 [P] [US4] 在 `crates/sker-retriever/src/vector/infer.rs` 中实现静态词向量推理流水线：分词 → 词向量查表 → Mean Pooling → 纯 Rust L2 归一化；验收: `cargo test -p sker-retriever -- vector::infer`
- [x] T035 [P] [US4] 在 `crates/sker-retriever/src/hybrid.rs` 中实现混合融合算法：Tantivy BM25 词法得分与 Dense 余弦相似度进行倒数排名融合（RRF），召回结果标注 `recall_track: lexical | semantic | both`；验收: `cargo test -p sker-retriever -- hybrid`
- [x] T036 [P] [US4] 在 `crates/sker-retriever/src/model_store.rs` 中实现 `VectorModelStore` Trait：支持从官方源或镜像源下载 `minishlab/potion-multilingual-128M`，校验 release-pinned SHA-256；若模型损坏或不存在，记录一次性提示并平滑降级为 Tantivy 词法检索；验收: `cargo test -p sker-retriever -- model_store`
- [x] T037 [P] [US7] 在 `crates/sker-mcp/Cargo.toml` 中配置 `rmcp = { version = "3.10.0", features = ["transport-streamable-http-server"] }` 与 `axum 0.8`；验收: `cargo check -p sker-mcp`
- [x] T038 [P] [US7] 在 `crates/sker-mcp/src/http.rs` 中实现无状态 Streamable HTTP 服务：使用 `NeverSessionManager`，设置 `legacy_session_mode: false`, `json_response: true`，将 `StreamableHttpService` 挂载到 axum 0.8 Router；验收: `cargo test -p sker-mcp -- http`
- [x] T039 [P] [US7] 在 `crates/sker-mcp/src/http/routes.rs` 中限制暴露接口，严格仅注册只读工具（`sker_consult`, `sker_search`, `sker_capture_preview`），任何写/修改工具请求返回 Method Not Allowed；验收: `cargo test -p sker-mcp -- http::routes`
- [x] T040 [P] [US7] 在 `crates/sker-mcp/src/http/auth.rs` 中实现 host 校验（`allowed_hosts` 默认仅允许 loopback 127.0.0.1 / ::1）与可选 Bearer Token 认证中间件；验收: `cargo test -p sker-mcp -- http::auth`
- [x] T041 [P] [US5] 在 `crates/sker-mcp/src/hook.rs` 中扩展 Hook 处理：拦截 `hook_event_name == "PostToolUse"`，提取被写入的文件路径并转发给 `MicroChecker`，只读工具与 `sker_*` 工具跳过；验收: `cargo test -p sker-mcp -- hook`
- [x] T042 [P] [US7] 在 `crates/sker-mcp/tests/http_contracts.rs` 与 `crates/sker-retriever/tests/hybrid_retrieval.rs` 中编写 HTTP MCP 只读端点、Bearer 校验及向量混合召回集成测试；验收: `cargo test -p sker-mcp --test http_contracts && cargo test -p sker-retriever --test hybrid_retrieval`

### Lane D — Governance Ledger (Write Lock: `apps/sker-ledger/**`)

- [x] T043 [P] [US10] 在 `apps/sker-ledger/migrations/0003_human_samples.sql` 中新增 `human_samples` 表（主键 `sample_id UUID`, 字段 `reviewer VARCHAR`, `credential_blake3 CHAR(64)`, `rule_id VARCHAR`, `claimed_state VARCHAR`, `verdict VARCHAR`, `evidence_ref TEXT`, `reviewed_at TIMESTAMPTZ`，建立 `(credential_blake3, rule_id, reviewer)` 复合索引）；验收: `cargo test -p sker-ledger -- migrations`
- [x] T044 [P] [US10] 在 `apps/sker-ledger/src/routes/human_samples.rs` 中实现 `POST /api/v1/human-samples` 接收端点：校验 reviewer 平台身份（缺失拒绝），同三元组重复提交保留最新样本；验收: `cargo test -p sker-ledger -- routes::human_samples`
- [x] T045 [P] [US10] 在 `apps/sker-ledger/src/metrics/human_sampling.rs` 中实现纯 SQL 派生视图与 Rust 计算层：真实人工抽样不符率 `false_comply / total`，以及人机一致性 Cohen's kappa $\kappa = (p_o - p_e) / (1 - p_e)$；零样本时如实输出 `no_data`；验收: `cargo test -p sker-ledger -- metrics::human_sampling`
- [x] T046 [P] [US10] 在 `apps/sker-ledger/src/routes/metrics.rs` 中实现 `GET /api/v1/metrics/human-sampling` 查询接口，响应指标数据；验收: `cargo test -p sker-ledger -- routes::metrics`
- [x] T047 [P] [US8] 在 `apps/sker-ledger/src/routes/health.rs` 中扩展 `GET /api/v1/rules/health` 响应结构，填入 `consecutive_noisy_windows`, `review_by`, `days_since_last_hit`, `activated_at` 供 governance-sync 使用；验收: `cargo test -p sker-ledger -- routes::health`
- [x] T048 [P] [US10] 在 `apps/sker-ledger/src/dashboard.html` 中新增人工抽样看板卡片，将人工抽样指标与 Agent 自报不符率分列呈现；验收: 访问 Dashboard 页面无渲染错误
- [x] T049 [P] [US10] 在 `apps/sker-ledger/tests/ledger_v02_contracts.rs` 中编写 OpenAPI 契约测试、Kappa 边界计算（完全一致/完全相反/零样本）与重复样本幂等测试；验收: `cargo test -p sker-ledger --test ledger_v02_contracts`

**Checkpoint**: Lane A–D 全部独立单元与单 crate 契约测试通过，无任何 C 依赖泄露。

---

## Phase 3: Assembly, CI & Release Config (Wave 3 · 全并行 [P])

**Directory Write Locks**: 严格限制 `crates/sker-cli/**` 与 `action/**` / `.github/**` / `dist-workspace.toml`。

### Lane E — CLI Assembly (Write Lock: `crates/sker-cli/**`)

- [ ] T050 [P] [US1] 在 `crates/sker-cli/src/commands/sync.rs` 中装配 `sker sync` 与 `sker cache prune` 命令；验收: `cargo test -p sker-cli -- commands::sync`
- [ ] T051 [P] [US2] 在 `crates/sker-cli/src/commands/capture.rs` 中装配 `sker capture` 命令，支持 `--source`, `--before`, `--after`, `--dry-run` 选项，将 Proposal 写入 `.sker/proposals/`；验收: `cargo test -p sker-cli -- commands::capture`
- [ ] T052 [P] [US3] 在 `crates/sker-cli/src/commands/preset.rs` 中装配 `sker preset list` 与 `sker preset import <pack>` 命令；验收: `cargo test -p sker-cli -- commands::preset`
- [ ] T053 [P] [US4] 在 `crates/sker-cli/src/commands/model.rs` 中装配 `sker model download`（支持 `--url` 与环境变量 `HF_ENDPOINT` 镜像）与 `sker model status` 命令；验收: `cargo test -p sker-cli -- commands::model`
- [ ] T054 [P] [US7] 在 `crates/sker-cli/src/commands/mcp.rs` 中扩展 `sker mcp` 命令支持 `--http <bind_addr>` 与 `--token <secret>` 启动 Streamable HTTP 模式；验收: `cargo test -p sker-cli -- commands::mcp`
- [ ] T055 [P] [US5] 在 `crates/sker-cli/src/commands/hook.rs` 中装配 `sker hook post-tool-use` 命令，从 stdin 接收 JSON 并输出 `MicroCheckResult`；验收: `cargo test -p sker-cli -- commands::hook`
- [ ] T056 [P] [US8] 在 `crates/sker-cli/src/commands/governance.rs` 中实现 `sker governance sync` 命令：读取 Ledger Health 端点，识别连续高噪与超期规则，向 Playbook 仓库幂等提交候选 PR（幂等键 `rule_id + action`），本地状态记录已提 PR，Agent 绝不执行合并；验收: `cargo test -p sker-cli -- commands::governance`
- [ ] T057 [P] [US9] 在 `crates/sker-cli/src/commands/verify_credential.rs` 中扩展 `sker verify-credential`，对齐 `contracts/cli-ci.json` 规范支持 `--adjudications <path>` 与 `--pr-context <path>` 参数（优先读取 JSON 文件路径，并兼容 `@path` 与行内 JSON 字符串）执行 escalate 裁决有效性校验；验收: `cargo test -p sker-cli -- commands::verify_credential`
- [ ] T058 [P] [US1] 在 `crates/sker-cli/tests/cli_v02_assembly.rs` 中编写 CLI 新增命令的端到端集成测试；验收: `cargo test -p sker-cli --test cli_v02_assembly`

### Lane F — CI Action, Release & Build Config (Write Lock: `action/**`, `.github/workflows/**`, `dist-workspace.toml`)

- [ ] T059 [P] [US9] 在 `action/scripts/adjudicate.sh` 中实现 `/sker approve-escalate <rule-id>` PR 评论解析，调用平台 API 复核裁决者非 PR 作者且具备 Write/Maintain/CodeOwner 权限，并提取当前 PR `head_sha`；验收: `bash action/scripts/test-action.sh`
- [ ] T060 [P] [US9] 在 `action/scripts/verify-pr.sh` 中接入裁决结果，调用 `sker verify-credential --adjudications ...`，确保 head_sha 严格绑定，任何新的 push 立即使旧裁决失效；验收: `bash action/scripts/test-action.sh`
- [ ] T061 [P] [US8] 在 `.github/workflows/governance-sync.yml` 中编写定时触发 `sker governance sync` 的 GitHub Actions workflow 模板；验收: `actionlint .github/workflows/governance-sync.yml` 或语法检查
- [ ] T062 [P] [US6] 在 `dist-workspace.toml` 中配置构建目标，新增 `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-pc-windows-msvc`，并在 installers 中新增 `"powershell"`；验收: `cargo check --workspace`
- [ ] T063 [P] [US6] 在 `.github/workflows/ci.yml` 中新增专门的依赖禁入门禁步骤，执行：  
  `cargo tree -i openssl-sys && exit 1 || true`  
  `cargo tree -i git2 && exit 1 || true`  
  `cargo tree -i onig_sys && exit 1 || true`  
  `cargo tree -i zstd-sys && exit 1 || true`  
  `cargo tree -i esaxx-rs -f "{p} [{f}]" | grep -q 'cpp' && exit 1 || true`  
  验收: 在本地执行上述检查均正常通过
- [ ] T064 [P] [US9] 在 `action/scripts/test-action.sh` 中增加 escalate 自签被阻、非作者通过、head_sha 变更失效的完整测试用例；验收: `bash action/scripts/test-action.sh`

**Checkpoint**: CLI 全部命令装配完毕，GitHub Action 与打包配置就绪，CI 禁入依赖检查通过。

---

## Phase 4: Integration, Benchmarks & Release Gates

**Goal**: 合流所有分支，分段执行 Milestone v0.2.0 与 Milestone v0.2.1 的完整性门禁与压测。

### Milestone v0.2.0 Gate (US1–US7) 🎯

- [ ] T065 [P] [US1-US7] 在 `crates/sker-cli/tests/e2e_v020.rs` 中运行 Sker v0.2.0 端到端完整测试：远端同步 → 预设导入 → 规则 capture 泛化 → 混合检索 → HTTP MCP 只读查询 → 微检触发；验收: `cargo test -p sker-cli --test e2e_v020`
- [ ] T066 [P] [US5] 在 `benches/post_tool_use_bench.rs` 中编写 Criterion 基准测试，在常驻 bundle 缓存下验证 1000 次单文件 PostToolUse 微检，断言 P95 耗时 ≤ 30ms；验收: `cargo bench --bench post_tool_use_bench`
- [ ] T067 [P] [US6] 执行 Linux musl 与 Windows 跨平台构建验收：  
  1. `cargo check --target x86_64-pc-windows-msvc --workspace`（纯 Rust 源码兼容性验证）；  
  2. musl 容器静态产物验证：在 Alpine/Scratch 容器中运行静态编译二进制 `sker --version` 验证零 glibc 链接；  
  验收: 跨平台编译与容器内执行成功无动态链接错误
- [ ] T068 [US1-US7] 对照 `specs/003-sker-v0.2/quickstart.md` 第 1–3 节执行全部验收指令，验证无任何流程阻塞；验收: 手动或脚本执行 quickstart 对应命令通过

### Milestone v0.2.1 Gate (US8–US10) 🏁

- [ ] T069 [P] [US8-US10] 在 `crates/sker-cli/tests/e2e_v021_governance.rs` 中运行治理全链路测试：Ledger 产生高噪规则 → `governance sync` 提 PR → PR 内 `/sker approve-escalate` 评论裁决 → CI 放行 → 人工抽样写入 Ledger → Cohen's kappa 达标；验收: `cargo test -p sker-cli --test e2e_v021_governance`
- [ ] T070 [US1-US10] 执行 Constitution 宪法级终极质量门禁：  
  `cargo test --workspace && cargo clippy --workspace -- -D warnings && action/scripts/test-action.sh`  
  验收: 全部 Crate 测试、Clippy 与 Action 测试 100% PASS，0 warning
- [ ] T071 [US1-US10] 同步并更新 `README.md` 与用户手册文档，将 v0.2.0/v0.2.1 的新增特性、CLI 命令、预设包列表与 MCP HTTP 接入指南更新完整；验收: `git diff` 确认文档更新详实无遗漏

---

## Dependencies & Execution Order

```
[Phase 1: Foundational Wave 1 (T000–T011)]
               │
               ▼ (T011 契约通过与依赖门禁归零后解锁 Wave 2)
  ┌────────────┬────────────┬────────────┬────────────┐
  │   Lane A   │   Lane B   │   Lane C   │   Lane D   │
  │ Compiler & │ Analyzer & │ Retriever& │ Governance │
  │  Presets   │  Capture   │  MCP HTTP  │   Ledger   │
  │ (T012–021) │ (T022–031) │ (T032–042) │ (T043–049) │
  └────────────┴────────────┴────────────┴────────────┘
               │
               ▼ (Lane A–D 全部完成并通过单 Crate 测试后解锁 Wave 3)
         ┌─────────────┬─────────────┐
         │   Lane E    │   Lane F    │
         │CLI Assembly │CI & Release │
         │ (T050–058)  │ (T059–064)  │
         └─────────────┴─────────────┘
               │
               ▼ (装配完成进入 Phase 4 发布门禁)
    [Milestone v0.2.0 Gate: T065–T068]
               │
               ▼
    [Milestone v0.2.1 Gate: T069–T071]
```

### Parallel Execution Examples per Wave

#### Wave 2 并行执行示例（4 个独立 Agent）
```bash
# Agent A (Compiler / Presets):
cargo test -p sker-compiler

# Agent B (Analyzer / Capture / Microcheck):
cargo test -p sker-analyzer

# Agent C (Retriever / MCP HTTP):
cargo test -p sker-retriever && cargo test -p sker-mcp

# Agent D (Ledger):
cargo test -p sker-ledger
```

#### Wave 3 并行执行示例（2 个独立 Agent）
```bash
# Agent E (CLI Assembly):
cargo test -p sker-cli

# Agent F (CI Action & Dist Config):
bash action/scripts/test-action.sh && cargo check --workspace
```

---

## Implementation Strategy & MVP Delivery

1. **MVP 范围（Milestone v0.2.0 优先交付）**:
   - 核心推进：完成 Phase 1 → Phase 2 (Lane A, B, C) → Phase 3 (Lane E, F 部分) → Phase 4 (v0.2.0 Gate)。
   - 交付产物：可独立离线运行的 Sker v0.2.0 二进制，支持远端归档锁定、规则 capture、SQL/Dockerfile/HCL/Java 预设包、双语静态向量混合检索、30ms PostToolUse 微检、只读 HTTP MCP 与 musl/Windows 跨平台包。
2. **增量交付（Milestone v0.2.1 治理闭环）**:
   - 进阶推进：完成 Phase 2 (Lane D) → Phase 3 (Lane E, F 治理部分) → Phase 4 (v0.2.1 Gate)。
   - 交付产物：Sker v0.2.1 治理生态，支持自动化治理候选 PR、PR 内裁决验证流与 HumanSample 人工一致性度量。
