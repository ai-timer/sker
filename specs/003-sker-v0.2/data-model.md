# Data Model: Sker v0.2

**Feature**: [spec.md](spec.md) | **Plan**: [plan.md](plan.md)

所有跨 Crate 共享类型 MUST 定义于 `crates/sker-schema` 并从 crate 根重导出（宪法原则 V）。本文只声明实体、字段、关系与状态迁移；序列化细节以 `contracts/` 冻结文件为准。既有 v0.1 类型（`RuleEntry`、`RuleBundle`、`AgentCredential`、`Proposal`、`GovernanceEvent`、`HealthNotice` 等）保持不变，v0.2 仅做向后兼容扩展。

## 实体时间与序列化边界规范

- 领域模型内部禁止使用裸 `String` 表达精确时间点或日历日期；
- 所有精确时间点统一使用 `Timestamp`（序列化为固定 UTC `Z` 的 RFC 3339 字符串，JsonSchema `format: "date-time"`）；
- 日历日期（如 `review_by`）统一使用 `CalendarDate`（序列化为 `YYYY-MM-DD`，JsonSchema `format: "date"`）；
- 字符串格式化与解析只发生在 `serde` / `sqlx` I/O 边界，业务代码只调用 `Timestamp::now()` 与强类型比较。

## 1. 远端联邦同步（US1）

### RemotePlaybookRef（扩展既有 `ExtendsConfig::Detailed`）

`.sker.yaml` 中一条远端来源声明。本地路径形态保持 v0.1 语义不变。

| 字段 | 类型 | 约束 |
|---|---|---|
| `source_id` | String | 必填（远端形态）；锁与缓存的稳定标识 |
| `kind` | RuleSourceKind | 沿用 `central_playbook` / `business_lock` |
| `url` | String | HTTPS URL；两种形态：`archive_url`（GitHub/GitLab Release 资产或仓库归档）或 `git_tag`（仓库 + Tag，按平台归档端点解析） |
| `ref` | String | `git_tag` 形态必填：Tag 名；`archive_url` 形态可选：版本标注 |
| `token_env` | String | 环境变量名（如 `PLAYBOOK_TOKEN`）；**只存变量名，严禁存凭据值**（FR-001） |
| `version` | String | 锁定的版本标注，默认取 `ref` |

校验：URL 必须为 `https://`；`token_env` 不得出现在 `.sker.lock` 的值位置以外任何序列化产物中的凭据明文；解析时环境变量缺失 → 明确鉴权错误（不静默匿名重试受保护源）。

### LockEntry（扩展既有 `LockSource`）

| 字段 | 类型 | 约束 |
|---|---|---|
| `kind` / `source_id` / `version` / `path` / `content_hash` | 既有 | `content_hash` 为 SHA-256（与 v0.1 联邦哈希一致） |
| `remote` | Option\<RemoteLock\> | 远端来源必填 |
| `remote.url` | String | 拉取时的归档 URL（git_tag 形态记录解析后的归档端点） |
| `remote.ref` | String | 声明的 Tag/版本 |
| `remote.archive_sha256` | String | 归档字节流的 SHA-256；与 `content_hash`（解包后规则内容哈希）分别锁定传输与内容 |

规则：锁变更仅由 `sker sync` / `compile --update-lock` 显式触发（FR-003）；校验失败 → `CompileError::LockMismatch`，不静默更新；已锁定缓存无 TTL（FR-004）。

### CachedArchive（本地缓存，非共享序列化类型）

内容寻址目录 `~/.sker/cache/playbooks/<archive_sha256>/`：解包后的规约树 + `manifest.json`（source_id、url、ref、archive_sha256、content_hash、fetched_at）。`sker cache prune` 仅删除未被任何 `.sker.lock` 引用的目录。缓存目录不是真源；删除后联网可重建，断网且无缓存则明确失败。

## 2. 零摩擦草拟 capture（US2）

### CaptureInput（新增，CLI 与 MCP 共享契约）

| 字段 | 类型 | 约束 |
|---|---|---|
| `language` | Language | 扩展枚举（见 §5）；不支持 → 明确拒绝 |
| `intent` | String | 1..4000 字符，负面知识的自然语言描述 |
| `snippet` | String | 代码片段，1..64KiB |
| `expected` | enum `forbid` / `require` | 期望约束方向 |
| `domain` / `title` / `synonyms` | 可选 | 宿主结构化要素；缺省由推断补全 |

### CaptureCandidate（复用既有 `Proposal`，state 恒为 `Pending`）

产物包 = `RuleEntry`（deterministic，含正反 fixtures 文件）+ 回归结论。落盘于 `.sker/proposals/prop-<blake3[..12]>.json` 与配套 fixtures 文件；`proposal_id` 沿用 blake3 派生。新增 `CaptureReport`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `status` | enum `pending_created` / `not_deterministic` / `regression_failed` / `unsupported_language` | 诚实分轨结论（FR-009） |
| `entry` | Option\<RuleEntry\> | 仅 `pending_created` 时存在 |
| `fixture_results` | Vec\<FixtureResult\> | 逐 fixture 的触发/不触发实测 |
| `reason` | String | 非成功状态的机器可读原因 |

状态迁移：`pending_created` →（人工评审）`InReview` →（人工合并）`Merged`；不存在自动激活路径（FR-C04）。`regression_failed` 不产生可提交候选。HTTP 形态仅返回 `CaptureReport` 预览（capture-preview），不落盘。

## 3. 预设包（US3）

### PresetPack（随发行版内嵌，只读）

| 字段 | 类型 | 约束 |
|---|---|---|
| `pack_id` | String | `preset-sql` / `preset-dockerfile` / `preset-hcl` / `preset-java` |
| `language` | Language | 每包单一语言 |
| `version` | String | 与发行版本对应 |
| `entries` | Vec\<RuleEntry\> | 每条含正反 fixtures，随包回归通过（FR-010） |

导入 = 将 entries 与 fixtures 写入业务仓 `.sker/rules/` 与 fixtures 目录；同 `rule_id` 冲突默认跳过并报告（FR-012）；导入原子或可安全重入。导入后无独立运行时实体——规则即普通本地规则。

## 4. 可选混合检索（US4）

### VectorModelArtifact（本地文件 + 内嵌 pinned 清单）

| 字段 | 类型 | 约束 |
|---|---|---|
| `model_id` | String | 默认 `potion-multilingual-128M`（中英覆盖，见 research.md） |
| `sha256` | String | **随 Sker 发行版编译期内嵌 pinned**；下载后校验失败拒绝启用并隔离文件（FR-014） |
| `files` | 清单 | 静态词向量 safetensors + tokenizer 配置 |
| `path` | 本地 | `~/.sker/models/<model_id>/` |

### RetrievalMode（查询期状态，非持久实体）

`lexical`（默认，零下载）| `hybrid`（模型就绪且显式启用）。模型缺失/损坏 → 平滑退回 `lexical` + 一次性提示；`ConsultResponse`/`SearchResponse` 增加可选 `retrieval_mode` 与逐命中 `recall_track`（lexical / semantic / both），词法命中不因混合丢失（FR-015）。

## 5. 多语言分发层（US2/US3 共用）

`Language` 枚举扩展：`go, python, typescript, yaml, infra, rust, any` → 追加 **`sql, dockerfile, hcl, java`**（entry-schema 同步，见 contracts）。分析引擎按语言分发：

| 语言 | 引擎 | 模式语义 |
|---|---|---|
| go/python/typescript/yaml/rust/hcl/java | ast-grep（hcl/java 经 `SupportLang`，已核实支持） | 结构模式 / detector YAML |
| sql | 纯 Rust `sqlparser` AST 谓词 | 声明式检测器（语句类型 + 结构谓词） |
| dockerfile | 纯 Rust 指令解析器 | 指令级谓词（指令名 + 参数模式） |

`RuleSignal` 增加可选 `engine` 字段（`ast-grep` / `sqlparser` / `dockerfile`），缺省按语言推断；显式声明与语言不匹配 → Schema 校验拒绝。

## 6. PostToolUse 微检（US5）

### MicroCheckResult（扩展现有 `HookOutput`，协议见 contracts/mcp-tools.json hook 节）

| 字段 | 类型 | 约束 |
|---|---|---|
| `hookEventName` | String | `PostToolUse` |
| `additionalContext` | String | 回注宿主的发现/信号文本；无发现时为空 |
| `micro_check` | 对象 | `status`: `completed` / `skipped_readonly` / `skipped_sker_tool` / `out_of_scope` / `degraded_timeout` / `degraded_error` / `degraded_oversize`；`rule_ids`；`elapsed_ms` |

规则：仅单文件、仅确定性轨道 + 语义信号标记（不裁决）；超时/出错/超范围如实标记 degraded，绝不伪装 completed（FR-018）；只读与 `sker_*` 工具零阻塞放行。30ms P95 预算（SC-005）。

## 7. MCP HTTP 共享模式（US7）

无新增持久实体。会话无状态：每请求携带可选 `bundle_sha256` 校验服务端规则包一致性。暴露工具子集 `sker_consult` / `sker_search` / `sker_capture_preview`；写盘型（`sker_attest` / `sker_propose` / capture 落盘）不注册到 HTTP router（FR-022）。认证：可选 Bearer 令牌（环境变量注入，可配置强制）。

## 8. 治理候选 PR（US8，v0.2.1）

### HealthSnapshot（扩展既有 `HealthNotice` 消费端）

Ledger `/api/v1/rules/health` 返回；治理判定输入。扩展字段：`consecutive_noisy_windows`（连续高噪窗口数，默认阈值 2）、`review_by`（来自 `rule_lifecycles`）、`days_since_last_hit`、`sample_count`。**零样本 = 无数据 ≠ 零命中**（FR-025）：规则激活不足 180 天不判 `suspected_dead`。

### GovernanceCandidatePR（本地幂等状态 + 远端 PR）

本地 `.sker/governance.json`（或 Ledger 侧表，见 plan）记录映射：

| 字段 | 类型 | 约束 |
|---|---|---|
| `rule_id` | String | 目标规则 |
| `action` | enum `downgrade` / `review` / `archive` | 治理类型 |
| `pr_url` / `pr_number` | String / u64 | 已发起的候选 PR |
| `evidence_digest` | String | 统计证据哈希；证据变化 → 更新既有 PR，不重复创建（FR-026） |
| `state` | enum `open` / `merged` / `closed_stale` | 结论不成立 → 建议关闭 |

状态迁移：识别 → open（Agent 发起）→ 人类合并 merged / 人类关闭 closed_stale。Agent 无批准/合并权限（FR-C04）。Ledger 不可达 → 跳过本轮并如实报告。

## 9. escalate 裁决（US9，v0.2.1）

### EscalateAdjudication（新增共享类型）

| 字段 | 类型 | 约束 |
|---|---|---|
| `rule_id` | String | 被裁决的 escalate 规则 |
| `approver_login` / `approver_id` | String / u64 | 宿主平台身份；**非 PR 作者**（FR-027） |
| `approver_permission` | enum `write` / `maintain` / `codeowner` | 资格判定结果，平台 API 查证 |
| `head_sha` | String | 裁决时 PR head commit SHA；任何变化（含 force-push）→ 失效（FR-028） |
| `pr_number` / `comment_id` | u64 | 定位裁决评论 `/sker approve-escalate <rule-id>` |
| `approved_at` | RFC3339 | 审计时间 |
| `validity` | enum `valid` / `stale_head` / `revoked` | 派生状态 |

来源：CI 从 PR 评论解析 + 平台 API 复核身份/权限/head_sha；裁决记录以审计事件进 Ledger（不可被普通评论篡改）。含糊评论不生效（FR-029）。

## 10. HumanSample（US10，v0.2.1）

### HumanSample（新增共享类型 + Postgres 表 `human_samples`）

| 字段 | 类型 | 约束 |
|---|---|---|
| `sample_id` | UUID | 幂等主键 |
| `reviewer` | String | 评审者身份（平台 login），缺失拒绝（FR-030） |
| `credential_blake3` | String(64hex) | 被核声明的凭据绑定 |
| `rule_id` | String | 被核规则 |
| `claimed_state` | enum `comply` / `not_triggered_in_logic` | 被核声明 |
| `verdict` | enum `agree` / `false_comply` | 人工结论 |
| `evidence_ref` | String | `false_comply` 必填证据引用 |
| `reviewed_at` | RFC3339 | |

重复提交：同 `(credential_blake3, rule_id, reviewer)` 保留历史、按最新有效样本计指标，不虚增（Edge case）。派生指标（视图 `human_sample_metrics`）：真实人工抽样不符率 = false_comply / 有效样本数；人机一致性 Cohen's kappa（两评级者：Agent 声明 vs 人工复核）；零样本 → `no_data` 而非 0%（FR-031）。看板与 Agent 自报 `declaration_mismatch_rate` 分列（FR-032）。抽样结果只作治理信号，不自动改规则（FR-032）。

## 关系图（文字）

```
.sker.yaml RemotePlaybookRef ──sync──▶ CachedArchive ──verify──▶ LockEntry(.sker.lock)
LockEntry ──compile──▶ RuleBundle ──▶ consult/check/CI（离线）
CaptureInput ──capture──▶ CaptureCandidate(Proposal, pending) ──人工合并──▶ RuleEntry
PresetPack ──import──▶ RuleEntry(+fixtures)
RuleBundle ──retriever──▶ RetrievalMode(lexical|hybrid ◀─ VectorModelArtifact)
工具写入 ──PostToolUse──▶ MicroCheckResult ──回注──▶ 宿主上下文
HealthSnapshot(Ledger) ──governance sync──▶ GovernanceCandidatePR ──人类合并──▶ Playbook 变更
PR 评论 ──解析+平台复核──▶ EscalateAdjudication ──绑定 head_sha──▶ CI 放行
AgentCredential 声明 ──人工抽样──▶ HumanSample ──▶ 不符率/kappa 指标 ──▶ 治理信号
```