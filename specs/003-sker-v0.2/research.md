# Research: Sker v0.2

**Feature**: [spec.md](spec.md) | **Date**: 2026-11-23

所有依赖事实均经 docs.rs / crates.io / 官方仓库查证（两个研究 Agent + 直接核验 model2vec-rs 0.5.0 Cargo.toml）。每项按 Decision / Rationale / Alternatives 记录。

## R1. 零 C 依赖红线的精确边界与依赖审计

**Decision**: 红线执行为 **zero `openssl-sys`、zero `git2`、zero `onig_sys`、zero `esaxx-rs/cpp`、zero `zstd-sys`（新增）**；既有基线中已含两处 C 编译事实并如实记录：tree-sitter 0.27 C 运行时（ast-grep-core 非可选依赖，`cc` 编译 lib.c）与 ring 的 C/asm（rustls crypto provider，v0.1 经 sqlx `tls-rustls-ring` 已入树）。v0.2 不新增任何 C 依赖，并**移除一处既有 C 依赖**（见 R2 tantivy 修正）。CI 增加负向依赖门禁：`cargo tree -i openssl-sys / git2 / onig_sys / zstd-sys` 必须为空（或报 package not found），esaxx-rs 仅允许纯 Rust 形态。

**Rationale**: 宪法 Rust Constraints 列举 OpenSSL/libgit2 类 C 链接库；tree-sitter 与 ring 属 v0.1 已批准基线（ast-grep 为宪法指定分析库，ring 为 sqlx 既定 TLS 后端）。纯 Rust TLS provider `rustls-rustcrypto` 官方 README 明确 "DO NOT USE IN PRODUCTION"，不可作为替换方案。

**Alternatives considered**: ① 全面清除 tree-sitter/ring —— 需替换宪法指定的 ast-grep 与既定 TLS 栈，且无生产级纯 Rust 替代，拒绝；② 放任默认特性 —— tantivy/tokenizers 默认特性会引入新 C 依赖，违反红线，拒绝。

来源: docs.rs/crate/tree-sitter/0.27.2/source/binding_rust/build.rs ; github.com/briansmith/ring ; github.com/RustCrypto/rustls-rustcrypto

## R2. tantivy 0.27 特性修正（既有 C 依赖移除）

**Decision**: workspace 改为 `tantivy = { version = "0.27", default-features = false, features = ["mmap", "stopwords", "lz4-compression", "stemmer"] }`。

**Rationale**: 查证发现 0.27 默认特性含 `columnar-zstd-compression` → tantivy-sstable → `zstd-sys`（C libzstd）。当前 workspace 用默认特性，即 v0.1 树中已存在 zstd-sys；v0.2 显式关闭。`lz4-compression` 走 `lz4_flex`（纯 Rust），stemmer 走 rust-stemmers（纯 Rust），mmap 走 memmap2（OS FFI，非 vendored C）。检索行为（内存索引 + BM25 + CJK 分词）不受影响。

**Alternatives considered**: 保留默认特性并把 zstd-sys 列入豁免 —— 不必要，关闭后无功能损失（内存索引不用 columnar zstd 压缩），拒绝。

来源: docs.rs/crate/tantivy/0.27.0/source/Cargo.toml.orig ; docs.rs/crate/tantivy-sstable/0.27.0/features

## R3. ast-grep-language 0.51.3 语言覆盖与多语言分发层

**Decision**: 确认 `SupportLang` 29 变体含 **`Hcl` 与 `Java`**，**不含 `Sql` 与 `Dockerfile`**。HCL/Java 直接走 ast-grep 结构模式；SQL 用纯 Rust `sqlparser 0.64`（`features = ["visitor"]`，Generic/Ansi/PostgreSql/MySql 方言 + Visitor AST 谓词）；Dockerfile 用纯 Rust `dockerfile-parser 0.9.0`（pest 语法，`Dockerfile::parse` / `Instruction` 枚举）。统一封装为 `crates/sker-analyzer` 内按 `Language` 分发的引擎层，`RuleSignal` 增加可选 `engine` 字段（`ast-grep`/`sqlparser`/`dockerfile`，缺省按语言推断）。

**Rationale**: 用户判断经查证成立。ast-grep 自定义语言注册仅存在于 `ast-grep-dynamic`（libloading 加载编译好的 .so/.dylib），非纯 Rust 注册路径，不可用于 SQL/Dockerfile。sqlparser 与 dockerfile-parser 均无 C 编译。

**Alternatives considered**: ① ast-grep-dynamic 动态语法 —— 引入运行时动态库加载与分发负担，拒绝；② 正则近似 SQL/Dockerfile —— 误报率高且违反结构检测定位，拒绝；③ tree-sitter-sql/dockerfile 直连 —— 新增 vendored C 语法，违反红线，拒绝。

来源: docs.rs/ast-grep-language/0.51.3 SupportLang ; docs.rs/sqlparser/0.64.0 ; docs.rs/dockerfile-parser/latest ; docs.rs/ast-grep-dynamic

## R4. US1 远端拉取栈：ureq + flate2 + tar

**Decision**: 复用既有 `ureq 3.5.2`（默认 rustls+ring、gzip；CLI 已在 telemetry 使用），新增直接依赖 `flate2 1.1`（默认 `rust_backend` = miniz_oxide 纯 Rust）与 `tar 0.4`（纯 Rust）。双源形态：通用 HTTPS 归档 URL 与 GitHub/GitLab Tag 归档端点（`/archive/refs/tags/<tag>.tar.gz` 类），Bearer 凭据仅经 `.sker.yaml` 的 `token_env` 指定环境变量注入。内容寻址缓存 `~/.sker/cache/playbooks/<sha256>/`；`.sker.lock` 沿用既有 SHA-256 联邦哈希（`LockSource.content_hash`），远端扩展另锁归档字节 SHA-256。新命令 `sker sync`（等价 `compile --update-lock` 的显式锁更新入口）与 `sker cache prune`。

**Rationale**: 与 v0.1 哈希/锁语义完全一致（勘察确认 `load_federated_sources` 已存在、仅本地路径）；ureq 默认无 OpenSSL；flate2 C 后端严格 opt-in。无 TTL、显式更新、断网降级均已冻结于 spec FR-001–004。

**Alternatives considered**: reqwest（未入树、依赖面大）、gix clone（拉全量历史过重且 Tag 归档语义更贴合锁定），拒绝。

来源: docs.rs/crate/ureq/3.5.2/features ; docs.rs/crate/flate2/1.1.11/features ; crates.io/crates/tar

## R5. US4 静态词向量推理：自研薄加载层（关键修正）

**Decision**: **不直接采用 `model2vec-rs`**。在 `sker-retriever` 内实现薄静态词向量层：`safetensors 0.8`（纯 Rust）+ `tokenizers 0.23`（**`default-features = false, features = ["fancy-regex"]`**）+ unicode-normalization；推理 = tokenize → 查表 → mean pooling → L2 归一化（Model2Vec 公开算法，约数百行）。

**Rationale**: 直接核验 model2vec-rs 0.5.0 Cargo.toml：虽 `tokenizers = { version = "0.21", default-features = false }`，但其自身 `default = ["onig", "hf-hub"]` 重新启用 tokenizers/onig（C）+ esaxx_fast（C++）；**其 `fancy-regex` 特性也同时启用 `esaxx_fast`（C++）**，唯一无 C 路径是 `wasm`（unstable）特性，不适合生产。tokenizers 0.23 默认特性含 `onig`（C Oniguruma）与 `esaxx_fast`（esaxx-rs/cpp C++）双重陷阱；纯 Rust 配方必须同时关闭两者，仅留 `fancy-regex`（esaxx-rs 在 tokenizers 内部已 default-features=false）。

**Alternatives considered**: ① model2vec-rs `wasm` 特性 —— unstable 标记且语义面向 wasm，拒绝；② fork/patch model2vec-rs —— 维护负担大于自研薄层，拒绝；③ candle/ort 推理运行时 —— C/C++ 依赖，违反红线，拒绝。

来源: docs.rs/crate/model2vec-rs/0.5.0/source/Cargo.toml.orig（直接核验）; docs.rs/crate/tokenizers/0.23.2/source/Cargo.toml.orig ; docs.rs/crate/esaxx-rs/features ; docs.rs/safetensors/0.8.0

## R6. US4 模型选型：potion-multilingual-128M（体积如实披露）

**Decision**: 默认模型 `minishlab/potion-multilingual-128M`（MIT，256 维，101 语言含中英，bge-m3 蒸馏）。**体积事实：F32 safetensors ≈ 512MB + tokenizer.json ≈ 18.6MB**，非"小文件"；作为显式可选一次性下载可接受（spec 假设：体积与下载耗时不计入默认体验指标）。SHA-256 随发行版编译期 pinned；下载源可配置。int8 量化（~128MB）列为后续打包优化，不在 v0.2.0 验收范围。

**Rationale**: 中英混合意图覆盖是 spec 澄清 Q3 的硬要求；potion-base-8M（30MB）仅英文，不满足。512MB 一次性下载换零运行时 C 依赖与秒级默认启动，符合宪法权衡。

**Alternatives considered**: potion-base-8M（英文 only，拒绝）；自训双语小模型（超出范围，拒绝）；ONNX 导出（ONNX C++ 运行时禁止，拒绝）。

来源: huggingface.co/minishlab/potion-multilingual-128M ; huggingface.co/minishlab/potion-base-8M

## R7. US4 混合召回策略

**Decision**: 默认纯 tantivy BM25（含既有 CJK unigram/bigram 分词与同义词索引期扩展）不变；启用混合后 = 词法 BM25 候选 ∪ 向量余弦 top-k，融合排序（词法命中保底不丢失），结果标注 `recall_track`。模型缺失/损坏 → 平滑退回词法 + 一次性提示。向量计算为纯 Rust 点积（256 维 × 规则数量级，内存索引，无 ANN 索引库需求）。

**Rationale**: 规则库 500+ 量级下暴力余弦足够（毫秒级），避免引入 hnsw/faiss 类 C++ 依赖；保持 retriever 现有"每查询内存重建"模式可先行复用，持久化索引为后续优化。

**Alternatives considered**: 独立向量索引库（C++ 风险 + 规模不需要）、语义替换词法（丢词法命中，违反 FR-015），拒绝。

## R8. US7 rmcp 3.10.0 Streamable HTTP（关键修正）

**Decision**: workspace rmcp 增加特性 `transport-streamable-http-server`。查证修正：**axum 0.8 在 rmcp 中仅为 dev-dependency**；`StreamableHttpService<S, M>` 是 `tower_service::Service<http::Request<B>>`，挂载到本项目既有的 axum 0.8 router。无状态共享配置：`NeverSessionManager` + `StreamableHttpServerConfig { legacy_session_mode: false, json_response: true, .. }`；**`allowed_hosts` 默认仅 loopback，共享部署必须显式配置**。Bearer 认证无内置服务端中间件，用自有 axum middleware 实现（可选、可配置强制）。HTTP router 仅注册 `sker_consult`/`sker_search`/`sker_capture_preview` 三个只读工具。

**Rationale**: 与既有 axum 0.8（ledger 已用）复用同一 HTTP 栈；无状态语义由 rmcp 原生支持，重启零会话丢失。

**Alternatives considered**: 自写 HTTP/SSE 协议层（重复造轮子且契约漂移风险）、rmcp 升级 3.11（非必要，3.10 已具备全部所需），拒绝。

来源: docs.rs/crate/rmcp/3.10.0/source/Cargo.toml.orig ; docs.rs/rmcp/3.10.0 StreamableHttpService / StreamableHttpServerConfig

## R9. US6 dist 0.34 全平台目标

**Decision**: `dist-workspace.toml` targets 追加 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`（两者均官方支持，static musl）与 `x86_64-pc-windows-msvc`；installers 追加 `"powershell"`（Windows irm|iex）。`msvc-crt-static` 默认 true（静态 CRT）。musl 构建需 runner 具备 C/asm 工具链（ring），dist 生成的 CI 已处理。Windows 适配策略：路径用 `std::path` 与 dunce 类规范化、Hook stdin/stdout JSON 协议不变、action bash 脚本仅 CI Linux runner 运行不受影响、CLI 安装文档提供 PowerShell 一行命令。

**Rationale**: cargo-dist 0.34.0 官方配置参考明确列出全部三个目标与 powershell installer；ring 在 musl x86_64/aarch64 均可构建。aarch64-musl 一并纳入（官方支持，边际成本低）。

**Alternatives considered**: 仅 x86_64-musl（arm64 容器场景缺失）、Windows GNU 目标（MSVC 为官方主流且静态 CRT 默认），拒绝。

来源: axodotdev.github.io/cargo-dist/book/reference/config.html ; crates.io/crates/cargo-dist

## R10. US5 PostToolUse 微检实现路径

**Decision**: 扩展现有 `sker-mcp/src/hook.rs`（现仅 PreToolUse）：识别 `hook_event_name == "PostToolUse"`，从 `tool_input.file_path|path|target_path` 取单文件，复用已编译 bundle（rkyv 内存加载）与 analyzer 单文件路径做确定性匹配 + 信号提取；只读工具与 `sker_*` 工具沿用现有豁免判定直接放行。30ms P95 预算：常驻 bundle 缓存 + 预编译模式 + 单文件作用域裁剪；超时/超范围如实输出 degraded 状态。

**Rationale**: 勘察确认 hook 输入/输出协议与豁免逻辑已存在，扩展面最小；analyzer 的 globset 作用域与 ast-grep 匹配可直接按单文件复用。

**Alternatives considered**: 独立微检二进制（冷启动超预算）、全量 check 复用（200ms 预算不满足 30ms），拒绝。

## R11. v0.2.1 治理闭环对接

**Decision**: US8 `sker governance sync` 读 Ledger `GET /api/v1/rules/health`（扩展 `consecutive_noisy_windows`/`review_by`/`days_since_last_hit` 字段），经 GitHub/GitLab REST API（ureq）向 Playbook 仓提候选 PR；幂等键 = `rule_id + action`，本地状态文件记录 PR 映射与证据哈希。US9 action 脚本解析 `/sker approve-escalate <rule-id>` 评论，经平台 API 复核非作者 + Write/Maintain/CodeOwner + head_sha 绑定，`sker verify-credential` 增加裁决输入校验。US10 Ledger 新增 `human_samples` 表 + `POST /api/v1/human-samples` + 抽样指标端点；Cohen's kappa 内联实现：κ = (p_o − p_e)/(1 − p_e)，2×2 表 p_o=(a+d)/N，p_e=[(a+b)(a+c)+(c+d)(b+d)]/N²，零样本 no_data。

**Rationale**: 全部复用既有 axum/sqlx/ureq/action 脚本模式；kappa 无需新依赖。

**Alternatives considered**: Webhook 实时治理（离线兜底复杂化，批量同步足够）、独立权限体系（spec 澄清已定以平台权限为准），拒绝。

来源: en.wikipedia.org/wiki/Cohen%27s_kappa ; 既有 apps/sker-ledger 与 action/ 勘察

## R12. 预设包分发形态

**Decision**: 四个预设包（SQL/Dockerfile/HCL/Java）以 YAML + fixtures 文件形式随源码仓库 `presets/` 目录维护，编译期 `include_str!`/`include_dir` 类方式内嵌进 `sker` 二进制；`sker preset list` 离线浏览、`sker preset import <lang>` 写入业务仓。每包发布前经 `validate_fixtures` 全量回归。

**Rationale**: 零网络依赖、版本与发行版天然对应（FR-010）；与既有 fixtures 回归门禁复用。

**Alternatives considered**: 运行时远端下载预设（违反离线浏览要求）、独立发行物（版本漂移风险），拒绝。

## 未决项

无。全部 Technical Context 未知项已解析；spec 澄清 Q1–Q5 已冻结边界决策。