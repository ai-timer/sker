# Feature Specification: Sker v0.2 — 联邦同步、零摩擦草拟与治理闭环

**Feature Branch**: `003-sker-v0.2`

**Created**: 2026-11-23

**Status**: Draft

**Input**: User description: "为 Sker v0.2 编写功能规约。严格遵守 constitution（纯 Rust 无 C/OpenSSL/ONNX-C++ 依赖、本地离线兜底、声明不是证据、人工签批唯一生效）。按真实使用优先级拆分十个用户故事并标注发布里程碑：v0.2.0 核心推广包（US1 远端联邦同步、US2 零摩擦规约草拟 capture、US3 高频生产栈预设包、US4 可选轻量混合向量检索、US5 PostToolUse 单文件实时微检、US6 Linux musl 全静态与 Windows 正式发布、US7 MCP Streamable HTTP 共享模式）；v0.2.1 治理闭环包（US8 半衰期与高噪自动治理 PR、US9 escalate PR 内交互裁决、US10 HumanSample 抽样核验闭环）。聚焦需求与 Given-When-Then 验收标准，不提前写死底层代码细节。"

**Constitution Alignment**: 本规约全部故事受 `.specify/memory/constitution.md` v1.0.0 约束：Git 唯一真源且人工签批唯一生效（原则 I）、核心工作流离线兜底（原则 II）、确定性与语义检查分离（原则 III）、上下文成本与规则数量解耦（原则 IV）、跨 Crate 共享 Schema（原则 V）、纯 Rust 无 C 链接依赖（Rust Constraints）。这些约束在各 FR 与验收场景中具体化，任何故事不得以便利为由违反。

## Clarifications

### Session 2026-11-23

- Q: 远端 Playbook 的 `extends` 在 v0.2.0 应支持哪些源形态？ → A: 双形态：通用 HTTPS 归档 URL（GitHub/GitLab Release 或仓库归档）+ HTTPS Git Tag 归档，均以内容哈希锁定；凭据仅经环境变量/宿主凭据机制注入，严禁明文写入 `.sker.yaml` / `.sker.lock`。
- Q: 已锁定的远端规约缓存应遵循什么更新与失效规则？ → A: 锁定缓存永久有效（无 TTL），离线永远可用；上游更新仅在显式同步命令时检测并提示，锁变更须用户显式确认；提供显式清理命令回收未锁定缓存。
- Q: 可选词向量模型的语言覆盖与防篡改机制？ → A: 单一中英双语轻量静态词向量模型；SHA-256 哈希随 Sker 发行版 pinned，下载后校验失败即拒绝启用并隔离文件；未下载时输出一次性明确离线降级提示。
- Q: HTTP 共享模式的工具集划分与认证边界？ → A: HTTP 暴露 consult/search + capture-preview（纯内存计算返回候选包预览，不写盘）；attest/propose/capture 落盘提交仅本地 stdio/CLI；认证为可选 Bearer 令牌（可配置强制），默认受信网络。
- Q: escalate 裁决的审批者资格与防绕过绑定？ → A: 裁决者须非 PR 作者本人，且具备该仓 Write/Maintain 权限或为涉事路径 CodeOwner；裁决以显式命令格式（`/sker approve-escalate <rule-id>`）作出并绑定当次 PR head_sha，head_sha 任何变化（含 force-push）即失效需重裁。

## User Scenarios & Testing *(mandatory)*

发布里程碑划分：

| 里程碑 | 定位 | 包含故事 |
|--------|------|----------|
| v0.2.0 核心推广包 | 让团队低摩擦接入并日常使用 Sker | US1–US7（P1–P3） |
| v0.2.1 治理闭环包 | 让规则库与 Agent 声明可被人类持续治理 | US8–US10（P4–P5） |

### User Story 1 - 远端联邦同步 (Priority: P1 · Milestone v0.2.0)

作为多仓库团队的规则维护者，我希望业务仓通过 `.sker.yaml` 的 `extends` 引用受保护的远端规约仓库归档/Tag，拉取后本地缓存并严格由 `.sker.lock` 锁定校验，以便中央负面知识可跨仓分发，且断网时仍能基于已锁定缓存安全完成全部核心工作流。

**Why this priority**: 联邦分发是中央 Playbook 触达多个业务仓的前提；没有可锁定、可离线降级的同步，中央规则无法规模化推广。

**Independent Test**: 准备一个受保护远端规约仓库与一个声明 `extends` 的业务仓，独立验证联网拉取锁定、断网降级、篡改拒绝与凭据失败提示四类路径。

**Acceptance Scenarios**:

1. **Given** `.sker.yaml` 声明了指向远端仓库特定 Tag/归档的 `extends` 且访问凭据有效，**When** 用户执行同步，**Then** 归档被拉取、完整性校验通过、写入本地缓存，且 `.sker.lock` 记录其精确版本与内容哈希；后续编译与检查只使用锁定版本。
2. **Given** `.sker.lock` 已锁定且对应本地缓存存在，**When** 网络不可达时运行 consult、check 或 CI，**Then** 工作流使用已锁定本地缓存完整完成，输出明确标识所用规则包版本，不发起阻塞性网络等待。
3. **Given** 远端归档内容与 `.sker.lock` 记录的哈希不一致（Tag 被移动或内容被篡改），**When** 同步或校验执行，**Then** 拒绝使用该内容并报告差异，不静默更新锁文件；锁的变更只能由用户显式操作触发。
4. **Given** 本地无缓存且网络不可达，**When** 用户尝试首次同步，**Then** 得到明确的失败原因与补救指引，不产出任何伪造规则；本仓本地规则的核心工作流不受影响。
5. **Given** 远端仓库受保护且凭据缺失、无效或过期，**When** 拉取执行，**Then** 报告鉴权失败及可操作的修复提示，凭据明文不出现在日志、缓存元数据或错误输出中。

---

### User Story 2 - 零摩擦规约草拟 `capture` (Priority: P1 · Milestone v0.2.0)

作为工程师或宿主 AI Agent，我希望通过 `sker capture`（CLI 与 MCP 工具两种形态）提交代码片段与结构化要素，由 Sker 本地完成结构模式推断，生成规范 Entry YAML、确定性检测器与正反 fixtures，经本地回归验证通过后产出 `pending` 候选，以便把一条负面知识沉淀为规则的成本降到接近零，且任何候选未经人工评审绝不生效。

**Why this priority**: 规则库增长的最大阻力是撰写成本；capture 把"发现一条教训"到"提交一条可评审候选"压缩为单次交互，是推广期的核心增长引擎。

**Independent Test**: 在无任何外部大模型密钥的离线环境中，分别经 CLI 与 MCP 提交可确定性与不可确定性两类样例，验证候选产物完整性、回归门禁与 pending 隔离。

**Acceptance Scenarios**:

1. **Given** 宿主提交了结构化要素（语言、意图描述、代码片段、期望约束），**When** 调用 capture，**Then** 产出候选包：符合共享 Schema 的 Entry YAML、确定性检测器、至少一组正例与反例 fixtures，全部可通过 Schema 校验。
2. **Given** 候选包已生成，**When** 本地回归执行，**Then** 正例 fixtures 全部触发、反例 fixtures 全部不触发；仅当全部通过时才产出 `pending` 候选，失败时报告失败样例且不产出可提交候选。
3. **Given** 一个 `pending` 候选已产出，**When** 尚无人工评审与合入，**Then** 该候选对 consult、check、CI 的结果零影响；系统不存在任何自动激活路径。
4. **Given** 环境未配置任何外部大模型密钥且完全离线，**When** 调用 capture，**Then** 全流程本地完成，不请求任何外部模型服务；结构模式推断由本地确定性分析承担。
5. **Given** 提交的片段无法推断出可确定性判定的模式（属语义判断范畴），**When** capture 评估，**Then** 诚实返回"不适合确定性检测器"的结论及原因，或产出明确标记为 semantic 的候选要素，绝不把语义问题伪装成确定性规则。
6. **Given** CLI 与 MCP 两种入口，**When** 提交相同的结构化要素，**Then** 产出等价的候选包结构与相同的回归结论，两形态共享同一 Tool/参数契约。

---

### User Story 3 - 高频生产栈预设包 (Priority: P1 · Milestone v0.2.0)

作为新接入团队的负责人，我希望 Sker 内置覆盖 SQL、Dockerfile、Terraform (HCL)、Java 的标准负面知识模板包，可通过命令离线浏览，并按语言选择性导入业务仓，每条规则自带正反 fixtures，以便接入当天即获得高频生产事故的防护，而不必从零撰写规则。

**Why this priority**: 预设包把"空规则库冷启动"变为"开箱即用"，直接决定推广期首批团队的去留。

**Independent Test**: 在全新业务仓中浏览四种语言预设、导入其中一种，验证 fixtures 回归、冲突处理与未导入语言零开销。

**Acceptance Scenarios**:

1. **Given** Sker 已安装且完全离线，**When** 用户执行预设浏览命令，**Then** 列出 SQL、Dockerfile、Terraform (HCL)、Java 四个预设包及各包内规则条目摘要（ID、意图、严重级别），无需网络。
2. **Given** 用户选择导入某一语言预设包，**When** 导入执行，**Then** 规则 Entry、检测器与正反 fixtures 写入业务仓规则目录，全部 fixtures 本地回归通过，导入的规则立即可被 consult 与 check 命中。
3. **Given** 业务仓已存在与预设同 ID 的规则，**When** 导入执行，**Then** 不静默覆盖既有规则；报告冲突明细并由用户显式选择跳过或重命名，默认跳过。
4. **Given** 仅导入了部分语言包，**When** 执行检查或咨询，**Then** 只有已导入规则参与，未导入包不产生任何上下文或运行开销（原则 IV）。
5. **Given** 预设包随发行版分发，**When** 校验其内容，**Then** 每条规则均附正反 fixtures 且随包回归通过，预设内容版本与发行版本可对应追溯。

---

### User Story 4 - 可选轻量混合向量检索 (Priority: P2 · Milestone v0.2.0)

作为规则库规模较大的用户，我希望在保持默认纯词法检索（零模型下载、秒级离线启动）的前提下，按需显式下载一个轻量纯 Rust 可加载的静态词向量模型，启用语义+词法混合召回；未下载或模型不可用时平滑退回纯词法模式，以便同义表述的查询也能命中相关规则，而不牺牲离线与轻量默认体验。

**Why this priority**: 混合召回提升 consult 命中率，但必须是可选增强而非默认负担；默认体验不回退是本故事的硬边界。

**Independent Test**: 分别在"未下载模型""已下载模型""模型损坏"三种状态下执行同一组查询，验证默认零下载、混合召回增益与平滑降级。

**Acceptance Scenarios**:

1. **Given** 默认安装且未下载任何模型，**When** 用户执行 consult 或 search，**Then** 使用纯词法检索完成，全程零模型下载、离线可用，冷启动至可检索为秒级。
2. **Given** 用户显式执行模型下载命令，**When** 下载完成，**Then** 模型经随发行版 pinned 的 SHA-256 校验通过后启用；模型为覆盖中英混合意图的双语静态词向量、纯 Rust 运行时可加载推理，不引入任何 C/C++ 运行依赖（含 ONNX C++ 运行时）。
3. **Given** 模型已下载并启用，**When** 执行查询，**Then** 召回为语义+词法混合结果，词法命中不因启用语义而丢失；结果可区分召回来源轨道。
4. **Given** 模型文件缺失、损坏或校验失败，**When** 执行检索，**Then** 平滑退回纯词法模式并给出一次性提示，检索不中断、不报错阻塞。
5. **Given** 离线环境且模型未下载，**When** 用户尝试下载模型，**Then** 报告失败原因并保持词法模式，核心工作流不受影响。

---

### User Story 5 - `PostToolUse` 单文件实时微检 (Priority: P2 · Milestone v0.2.0)

作为使用 AI Agent 的工程师，我希望宿主每次工具写入文件后（PostToolUse），Sker 在 30ms 内仅对被修改的单文件执行确定性拦截与信号提醒，并按宿主协议把结果回注上下文，以便 Agent 在产生的同一轮就纠正违规，而只读操作与 Sker 自有工具完全不受阻塞。

**Why this priority**: 把反馈从"提交前"提前到"写入后毫秒级"，显著降低 Agent 违规扩散与返工；但预算极紧，必须严格限定单文件与确定性轨道。

**Independent Test**: 在配置了 PostToolUse Hook 的宿主中分别执行写入违规文件、写入合规文件、只读工具与 Sker 自有工具四类操作，验证时延、回注内容与零阻塞豁免。

**Acceptance Scenarios**:

1. **Given** 宿主完成一次文件写入工具调用，**When** PostToolUse Hook 触发，**Then** 仅对被修改单文件执行确定性检查与信号匹配，在 30ms 预算内返回，结果按宿主协议回注上下文。
2. **Given** 被修改文件确定违反 BLOCK 级规则，**When** 微检完成，**Then** 回注内容包含拦截信号、规则 ID 与至少一个符合规则的替代方向，Agent 可据此立即修正。
3. **Given** 工具调用为只读操作或 Sker 自有工具，**When** Hook 判定，**Then** 直接放行，不执行检查、不产生任何阻塞或回注噪音。
4. **Given** 被修改文件不在任何规则作用域内或命中显式豁免，**When** 微检执行，**Then** 无提醒输出，不误报。
5. **Given** 微检超时或内部错误，**When** 宿主等待结果，**Then** 按协议降级为无阻塞放行并如实标记"未完成微检"，绝不把未执行的检查伪装为已通过；权威判定仍由完整 check 与 CI 兜底（声明不是证据）。
6. **Given** 微检发现语义信号，**When** 回注结果，**Then** 信号明确标记为待语义判断而非确定性违规，不在微检轨道消耗语义判断（原则 III）。

---

### User Story 6 - Linux musl 全静态与 Windows 正式发布 (Priority: P3 · Milestone v0.2.0)

作为运维或 Windows 平台开发者，我希望 Sker 提供无 glibc 版本依赖的 Linux musl 全静态发行物，以及经过正式验收的 Windows 构建，以便在老旧服务器、精简容器与 Windows 开发机上直接安装使用。

**Why this priority**: 扩大可安装面是推广的必要条件，但不阻塞已支持平台的核心价值，故列 P3。

**Independent Test**: 在无 glibc 的容器/精简发行版与受支持的 Windows 版本上分别安装发行物，运行同一套核心验收用例集。

**Acceptance Scenarios**:

1. **Given** Linux musl 全静态发行物，**When** 在无 glibc 或 glibc 版本过旧的环境中运行，**Then** consult、check、capture、Hook、MCP 全部核心命令正常工作，无动态库缺失错误。
2. **Given** Windows 正式构建，**When** 在受支持 Windows 版本上执行安装与核心工作流，**Then** 与 Linux/macOS 同一套核心验收用例全部通过，路径与换行处理符合平台惯例。
3. **Given** 任一平台发行物，**When** 做依赖审计，**Then** 不存在 OpenSSL 或其他 C 库的动态/静态链接引入（Rust Constraints），musl 发行物通过全静态链接验证。
4. **Given** 发布流水线，**When** 打 Tag 发布，**Then** 各平台产物附完整性校验信息，验收用例集在发布前全部通过。

---

### User Story 7 - MCP Streamable HTTP 共享模式 (Priority: P3 · Milestone v0.2.0)

作为团队平台维护者，我希望 `sker mcp` 能以无状态 Streamable HTTP 模式提供共享的只读检索与咨询端点，Tool 契约与 stdio 模式完全一致，以便团队集中部署一个规则服务供多个 Agent/客户端复用，而无需每机每进程重复加载。

**Why this priority**: 共享部署降低团队运维成本，但 stdio 本地模式已覆盖核心场景，故列 P3。

**Independent Test**: 以 HTTP 模式启动服务，用同一 MCP 客户端契约测试集对照 stdio 模式的返回，验证一致性、只读边界与无状态性。

**Acceptance Scenarios**:

1. **Given** HTTP 模式已启动，**When** 多个客户端并发调用只读 Tool（consult、search、capture-preview），**Then** 返回结果与 stdio 模式对同一规则包同一请求的结果一致，capture-preview 仅返回候选包预览不产生任何服务端落盘，请求之间无会话状态依赖。
2. **Given** HTTP 共享模式，**When** 客户端尝试调用写盘型能力（attest、propose、capture 落盘提交），**Then** 该能力不被暴露或被明确拒绝，写盘型能力仅本地 stdio/CLI 可用。
3. **Given** 同一套 Tool 契约，**When** 客户端从 stdio 切换到 HTTP（或反向），**Then** Tool 名称、参数与返回结构无需任何改动。
4. **Given** 服务进程重启，**When** 客户端继续发起请求，**Then** 无会话丢失错误，服务无状态恢复。
5. **Given** HTTP 服务不可达，**When** 客户端本地已具备 Sker 与锁定规则包，**Then** 本地 stdio/CLI 工作流不受影响（原则 II：远端只是便利，不是依赖）。

---

### User Story 8 - 半衰期与高噪自动治理 PR (Priority: P4 · Milestone v0.2.1)

作为中央 Playbook 治理者，我希望 Sker 的治理同步能力对接 Ledger 健康度端点，对 180 天零命中、超 `reviewBy` 未复审或连续高噪（SNR >70%）的规则，自动向 Playbook 仓库发起降级/复审/归档候选 PR 并附统计证据，以便规则库的新陈代谢由数据驱动，而一切变更仍须人类合并才生效。

**Why this priority**: 治理闭环建立在 v0.2.0 推广产生的真实使用数据之上，故安排在 v0.2.1；它防止规则库随时间腐化为噪音源。

**Independent Test**: 构造含零命中、超期未复审、连续高噪与正常四类规则的 Ledger 健康度数据，独立验证候选 PR 的生成、证据、去重与人工生效边界。

**Acceptance Scenarios**:

1. **Given** 健康度数据显示某规则连续 180 天零命中，**When** 治理同步执行，**Then** 向 Playbook 仓库发起降级/归档候选 PR，附统计窗口、样本数与零命中证据；PR 未经人类合并不产生任何规则变更。
2. **Given** 某规则已超过其 `reviewBy` 日期且无复审记录，**When** 治理同步执行，**Then** 生成复审候选 PR 或等效复审提醒，明确指出超期时长。
3. **Given** 某规则在连续统计窗口中 SNR >70%，**When** 治理同步执行，**Then** 生成降级候选 PR，附噪音率计算依据与代表性误报样本；单窗口偶发高噪不立即触发（须"连续"）。
4. **Given** Ledger 健康度端点不可达，**When** 治理同步执行，**Then** 如实报告不可达并跳过本轮，不基于猜测数据生成 PR，本地核心工作流不受影响。
5. **Given** 同一规则已存在未合并的治理候选 PR，**When** 再次同步且结论不变或更新，**Then** 更新既有 PR 内容而非重复创建；结论已不成立时在 PR 中说明并建议关闭。
6. **Given** 任何治理候选 PR，**When** 由 Agent 发起，**Then** Agent 不批准、不合并自己或他人的候选 PR；生效仅经人类评审合并（原则 I）。

---

### User Story 9 - `escalate` PR 内交互裁决 (Priority: P5 · Milestone v0.2.1)

作为 PR 授权评审者，我希望当 CI 因 `escalate` 规则阻断时，能在 PR 评论中按明确格式对具体规则做出显式裁决批准，系统记录我的平台审计身份并绑定当次 diff，重跑或更新检查状态后放行合入，以便高危语义判断由人在环内完成，而不必绕开门禁。

**Why this priority**: 裁决交互是 escalate 状态的配套出口，依赖 CI 审计链已稳定运行，安排在 v0.2.1。

**Independent Test**: 在含 escalate 阻断的 PR 上分别用授权/未授权账号、规范/含糊评论、裁决后更新 diff 等组合验证放行与拒绝路径及审计记录。

**Acceptance Scenarios**:

1. **Given** CI 因某 `escalate` 规则阻断 PR，**When** 非 PR 作者且具备 Write/Maintain 权限或涉事路径 CodeOwner 资格的评审者发表 `/sker approve-escalate <rule-id>` 裁决评论，**Then** 系统记录裁决者平台身份、规则 ID 与当次 PR head_sha 绑定，重跑或更新检查状态后该阻断放行。
2. **Given** 评论者为 PR 作者本人或不具备该仓库授权评审资格，**When** 其发表批准评论，**Then** 不放行，并在检查输出中记录拒绝原因（含自批拒绝）。
3. **Given** 裁决已记录，**When** PR 的 head_sha 发生任何变化（含追加提交与 force-push），**Then** 原裁决失效，需针对新 head_sha 重新裁决。
4. **Given** 评论内容含糊（未指明规则、非显式批准措辞），**When** 系统解析，**Then** 不作为裁决生效，并提示正确格式；宁可拒绝也不猜测意图。
5. **Given** 任一已生效裁决，**When** 查询审计记录，**Then** 可追溯裁决者身份、时间、规则版本与 head_sha 绑定，记录不可被后续普通评论篡改。

---

### User Story 10 - `HumanSample` 抽样核验闭环 (Priority: P5 · Milestone v0.2.1)

作为质量负责人，我希望 Ledger 后端与看板能接收人类评审对 Agent `comply` / `not_triggered` 声明的抽样复核结果（Agree / False Comply），计算并展示真实人工抽样不符率与一致性指标，以便用人类证据而非 Agent 自我声明来度量遵守质量（声明不是证据）。

**Why this priority**: 抽样核验是治理数据的最终校准器，依赖 Ledger 与看板在前期已落地，安排在 v0.2.1 收尾。

**Independent Test**: 向 Ledger 提交 Agree 与 False Comply 两类复核样本（含缺失身份的反例），验证指标计算、零样本展示与看板呈现。

**Acceptance Scenarios**:

1. **Given** 一条 Agent `comply` 或 `not_triggered` 声明记录，**When** 人类评审提交 Agree 复核，**Then** 样本被记录（含评审者身份、被核声明引用、时间），一致性指标随之更新。
2. **Given** 人类评审发现声明与实际不符，**When** 提交 False Comply 复核并附证据引用，**Then** 样本被记录，真实人工抽样不符率上升并在看板可见。
3. **Given** 某规则或某 Agent 的抽样样本数为零，**When** 查看指标，**Then** 显示"无数据"而非 0% 不符率，避免把未抽样误读为完美遵守。
4. **Given** 看板已积累样本，**When** 质量负责人查看，**Then** 展示按统计窗口与样本数可解释的真实人工抽样不符率及一致性指标，且与 Agent 自报声明指标明确分列，不混同。
5. **Given** 复核提交缺失评审者身份或引用了不存在的声明，**When** 后端接收，**Then** 拒绝该样本并返回明确原因。
6. **Given** 抽样核验结果，**When** 其被用于规则治理，**Then** 仅作为治理信号输入（如 US8 的证据），不自动修改任何规则或凭据状态。

---

### Edge Cases

- `extends` 指向的远端 Tag 被删除但锁与缓存仍在：离线工作流继续可用；联网同步如实报告上游缺失，不删除本地缓存。
- 多个 `extends` 来源含同 ID 规则或版本冲突：编译按既定优先级与覆盖规则裁决，冲突不可静默，须可追溯到来源。
- capture 收到的片段语言不受支持或为空：返回明确的不支持/输入不足结论，不产出猜测性检测器。
- capture 生成的检测器在正反 fixtures 上表现不稳定（如依赖行号）：回归门禁必须拦截，不允许产出脆弱候选。
- 预设导入过程中断（部分写入）：导入具备原子性或可安全重入，不留下半套规则污染检查。
- 混合检索模型下载中途失败：不留损坏文件被误启用；校验失败的文件被隔离或清除并退回词法。
- PostToolUse 收到二进制文件、超大文件或一次写入多文件的事件：微检限定单文件预算内可处理的范围，超范围如实降级并交由完整 check 兜底。
- musl/Windows 上宿主 Hook 协议或路径语义差异：验收用例须覆盖平台差异，不允许"仅 Linux 通过"即发布。
- HTTP 共享端点收到超长/畸形请求或并发洪峰：只读端点有边界保护，不因单客户端异常拖垮共享服务。
- 治理同步在 Ledger 数据窗口不足（如规则上线不足 180 天）时：不误判零命中，须区分"无数据"与"零命中"。
- escalate 裁决评论在 PR 关闭后补发：不产生放行效果，审计如实记录。
- HumanSample 对同一声明重复提交复核：以可审计的方式处理（保留历史、指标按最新有效样本计算），不重复计数虚增样本。

## Requirements *(mandatory)*

### Functional Requirements

**宪法级约束（适用全部故事）**

- **FR-C01**: 全部新增能力 MUST 保持纯 Rust 依赖边界：不引入需要 C 链接的库（含 OpenSSL、libgit2、ONNX C++ 运行时）；任何例外须先修订 Constitution。
- **FR-C02**: consult、check 与 CI MUST 在完全离线环境下完成；远端同步、模型下载、共享 HTTP、Ledger 对接均为可选增强，不可用时必须安全降级并如实标识。
- **FR-C03**: Agent 的一切声明（含 comply、not_triggered、微检通过）MUST NOT 被当作证据；权威结论只能来自确定性重算或人类评审记录。
- **FR-C04**: 任何规则的新增、变更、降级、归档与例外 MUST 仅经人类评审合并生效；系统 MUST NOT 提供自动激活或 Agent 自批路径。
- **FR-C05**: 确定性检查与语义判断 MUST 分轨呈现；任何输出不得把语义问题表述为确定性结论。
- **FR-C06**: 新增规则、预设与检索能力 MUST NOT 使常驻上下文成本随规则数量线性增长；按需检索仅取当前任务所需上下文。

**US1 远端联邦同步**

- **FR-001**: `.sker.yaml` 的 `extends` MUST 支持两种源形态：通用 HTTPS 归档 URL（GitHub/GitLab Release 资产或仓库归档）与 HTTPS Git Tag 归档，均以内容哈希锁定；凭据 MUST 仅经环境变量或宿主凭据机制注入，严禁明文写入 `.sker.yaml`、`.sker.lock` 或缓存元数据，不落盘明文、不入日志。
- **FR-002**: 同步 MUST 校验拉取内容完整性，写入本地缓存，并将精确版本与内容哈希记入 `.sker.lock`；编译与检查 MUST 只消费锁定版本。
- **FR-003**: `.sker.lock` 的变更 MUST 仅由用户显式操作触发；上游更新检测 MUST 仅发生在显式同步命令中且只提示不自动改锁；内容与锁不一致时 MUST 拒绝使用并报告，不静默更新。
- **FR-004**: 已锁定缓存 MUST 永久有效（无 TTL），断网时系统 MUST 使用已锁定本地缓存完成核心工作流并标识缓存版本；无缓存且断网时 MUST 明确失败，不伪造规则。系统 MUST 提供显式清理命令，仅回收未被任何锁引用的缓存。

**US2 零摩擦规约草拟 capture**

- **FR-005**: 系统 MUST 提供 `sker capture` 的 CLI 与 MCP 两种形态，共享同一输入契约（语言、意图、代码片段、期望约束等结构化要素）并产出等价候选包；MCP HTTP 共享形态仅提供 capture-preview（不写盘），落盘提交仅本地形态。
- **FR-006**: capture MUST 全程本地离线完成结构模式推断，不依赖内置外部大模型密钥，不请求外部模型服务。
- **FR-007**: 候选包 MUST 含符合共享 Schema 的 Entry YAML、确定性检测器与正反 fixtures；MUST 通过本地回归（正例全触发、反例全不触发）后方可产出。
- **FR-008**: 回归通过的产物 MUST 为 `pending` 候选，对现行 consult/check/CI 零影响，直至人工评审合入；回归失败 MUST 报告失败样例且不产出可提交候选。
- **FR-009**: 无法确定性判定的输入 MUST 被诚实标记为不适合确定性检测器（或明确为 semantic 候选要素），不得伪装。

**US3 高频生产栈预设包**

- **FR-010**: 发行版 MUST 内置 SQL、Dockerfile、Terraform (HCL)、Java 四个负面知识预设包，每条规则附正反 fixtures 且随包回归通过。
- **FR-011**: 用户 MUST 能离线浏览预设包及条目摘要，并按语言选择性导入业务仓；导入后规则立即可被 consult/check 命中。
- **FR-012**: 导入遇同 ID 冲突 MUST 报告且不静默覆盖，由用户显式选择处理方式（默认跳过）；导入过程 MUST 原子或可安全重入。

**US4 可选轻量混合向量检索**

- **FR-013**: 默认检索 MUST 保持纯词法、零模型下载、离线秒级可用；混合能力 MUST 为显式可选启用。
- **FR-014**: 模型下载 MUST 由用户显式触发；模型 MUST 为覆盖中英混合意图的双语轻量静态词向量，纯 Rust 运行时可加载推理；其 SHA-256 哈希 MUST 随 Sker 发行版 pinned，下载后校验失败 MUST 拒绝启用并隔离文件。
- **FR-015**: 启用混合模式后召回 MUST 为语义+词法合并结果且不丢失词法命中；模型未下载时 MUST 输出一次性明确离线降级提示；模型缺失、损坏或校验失败时 MUST 平滑退回纯词法，不中断检索。

**US5 PostToolUse 单文件实时微检**

- **FR-016**: Hook 能力 MUST 扩展支持 PostToolUse 事件：仅对被修改单文件执行确定性检查与信号匹配，在 30ms 预算内完成并按宿主协议回注结果。
- **FR-017**: 微检 MUST 对只读工具与 Sker 自有工具直接放行，零阻塞零噪音；BLOCK 发现 MUST 附规则 ID 与替代方向。
- **FR-018**: 微检超时或出错 MUST 如实降级为无阻塞放行并标记未完成，不得伪装为已通过；语义信号 MUST 标记为待语义判断，不在微检内做语义裁决。

**US6 Linux musl 与 Windows 发布**

- **FR-019**: 发布 MUST 提供 Linux musl 全静态发行物，在无 glibc 依赖环境通过全部核心验收用例；MUST 提供经同一验收用例集的 Windows 正式构建。
- **FR-020**: 各平台发行物 MUST 通过无 C 库链接审计与完整性校验信息随附；发布前验收用例集 MUST 全部通过。

**US7 MCP Streamable HTTP 共享模式**

- **FR-021**: `sker mcp` MUST 支持无状态 Streamable HTTP 模式，仅暴露只读 consult/search 与 capture-preview（纯内存计算返回候选包预览，不写盘、不产出 pending 文件）；所暴露 Tool 的名称、参数与返回结构 MUST 与 stdio 模式同名 Tool 一致。
- **FR-022**: attest、propose、capture 落盘提交等写盘型能力 MUST 仅在本地 stdio/CLI 提供，HTTP 端点不暴露或明确拒绝；请求间 MUST 无会话状态依赖，重启不丢会话。认证 MUST 支持可选 Bearer 令牌且可配置为强制，默认部署于受信网络。
- **FR-023**: HTTP 端点 MUST 具备请求边界保护；HTTP 不可达 MUST NOT 影响本地 stdio/CLI 工作流。

**US8 半衰期与高噪自动治理 PR**

- **FR-024**: 治理同步 MUST 能对接 Ledger 健康度端点，识别三类治理对象：连续 180 天零命中、超 `reviewBy` 未复审、连续统计窗口 SNR >70%；阈值与窗口 MUST 可配置且默认如上。
- **FR-025**: 对识别对象系统 MUST 自动向 Playbook 仓库发起降级/复审/归档候选 PR，附统计窗口、样本数与证据；数据不足 MUST 区分"无数据"与"零命中"，不误判。
- **FR-026**: 治理候选 PR MUST 去重（同规则未合并 PR 更新而非重复创建）；Ledger 不可达 MUST 如实跳过本轮；一切变更仅经人类合并生效，Agent MUST NOT 批准或合并。

**US9 escalate PR 内交互裁决**

- **FR-027**: CI MUST 支持授权评审者在 PR 评论中以显式命令格式（`/sker approve-escalate <rule-id>`）对指定 `escalate` 规则做裁决批准；裁决者 MUST 非 PR 作者本人，且具备该仓库 Write/Maintain 权限或为涉事路径 CodeOwner，资格以宿主平台权限判定。
- **FR-028**: 裁决 MUST 记录裁决者平台身份、时间、规则 ID 与当次 PR head_sha 绑定，形成不可篡改的审计记录；head_sha 发生任何变化（含 force-push）后原裁决 MUST 失效，须针对新 head_sha 重新裁决。
- **FR-029**: 未授权、格式含糊或未指明规则的评论 MUST NOT 放行；有效裁决后重跑或更新检查状态 MUST 放行对应阻断。

**US10 HumanSample 抽样核验闭环**

- **FR-030**: Ledger 后端 MUST 接收人类评审对 Agent `comply`/`not_triggered` 声明的抽样复核（Agree / False Comply），样本 MUST 含评审者身份、被核声明引用与时间；缺失身份或无效引用的提交 MUST 拒绝。
- **FR-031**: 系统 MUST 基于真实人工样本计算不符率与一致性指标，按统计窗口与样本数可解释；零样本 MUST 显示"无数据"而非 0%。
- **FR-032**: 看板 MUST 将人工抽样指标与 Agent 自报声明指标明确分列展示；重复复核 MUST 可审计处理且不虚增样本；抽样结果 MUST 仅作为治理信号，不自动修改规则或凭据。

### Key Entities

- **RemotePlaybookRef**: `extends` 中的一条远端规约来源声明：源形态（HTTPS 归档 URL 或 Git Tag 归档）、仓库/归档地址、鉴权方式引用；不含凭据明文。
- **LockEntry**: `.sker.lock` 中对某来源的锁定记录：精确版本、内容哈希、缓存位置标识；变更须显式操作。
- **CachedArchive**: 已拉取并通过校验的远端规约归档本地副本，与 LockEntry 一一对应。
- **CaptureCandidate**: capture 产出的 `pending` 候选包：Entry YAML、确定性检测器、正反 fixtures、回归结论与来源要素；人工合入前不生效。
- **PresetPack**: 按语言组织的负面知识模板包：规则条目集合、每条的正反 fixtures、包版本。
- **VectorModelArtifact**: 可选下载的中英双语轻量静态词向量模型文件及随发行版 pinned 的 SHA-256 校验元数据；缺失或校验失败时系统退回词法。
- **MicroCheckResult**: PostToolUse 微检的回注结果：目标文件、确定性发现/信号、完成状态（含如实的未完成标记）。
- **GovernanceCandidatePR**: 治理同步产出的候选 PR：目标规则、治理类型（降级/复审/归档）、统计证据、去重标识；仅人类合并生效。
- **EscalateAdjudication**: 一次 escalate 裁决记录：裁决者平台身份（非 PR 作者）、规则 ID、PR head_sha 绑定、时间、有效性状态。
- **HumanSample**: 一条人工抽样复核记录：评审者身份、被核声明引用、结论（Agree / False Comply）、证据引用、时间。
- **HealthSnapshot**: Ledger 健康度端点提供的规则级统计视图：命中数、SNR、reviewBy 状态、统计窗口与样本数。

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 断网环境下，基于已锁定缓存的 consult、check、CI 核心验收用例 100% 完成；内容篡改场景 100% 被拒绝且锁不被静默更新。
- **SC-002**: 用户在无外部模型密钥的离线环境中，从提交结构化要素到获得经回归验证的 `pending` 候选，单条规则全程不超过 5 分钟且无需手写 YAML；未合入候选对现行检查的影响为 0。
- **SC-003**: 四个语言预设包开箱可离线浏览；任一包导入后 1 分钟内其规则可被咨询命中，包内正反 fixtures 通过率 100%。
- **SC-004**: 默认安装零模型下载，冷启动至可检索不超过 2 秒；模型缺失/损坏场景 100% 平滑退回词法且检索不中断。
- **SC-005**: PostToolUse 单文件微检在参考环境下 P95 不超过 30ms；只读与 Sker 自有工具的额外阻塞为 0；超时/出错场景 0 次"伪装已通过"。
- **SC-006**: musl 全静态发行物在至少 2 类无 glibc 依赖环境（如精简容器与旧发行版）通过全部核心验收用例；Windows 构建通过同一用例集 100%。
- **SC-007**: HTTP 与 stdio 模式对契约测试集中同一只读请求的结果一致率 100%；服务重启后客户端请求 0 会话丢失错误；写入类请求 100% 被拒绝或不暴露。
- **SC-008**: 满足治理条件（180 天零命中 / 超期未复审 / 连续高噪）的规则 100% 被识别并生成附证据的候选 PR；未经人类合并的自动生效事件为 0；重复 PR 创建为 0。
- **SC-009**: escalate 裁决 100% 可追溯到裁决者平台身份与 head_sha 绑定；未授权、PR 作者自批或含糊评论的放行事件为 0；head_sha 变化后旧裁决失效 100%。
- **SC-010**: 看板展示的不符率完全基于真实人工样本并附样本数与窗口；零样本显示"无数据"的正确率 100%；人工指标与 Agent 自报指标 0 混同。

## Assumptions

- 远端仓库鉴权凭据由环境变量或宿主凭据机制提供；Sker 不内置、不存储任何长期凭据明文（与 v0.1 凭据实践一致）。
- 锁文件更新、预设导入、模型下载均为显式用户命令触发；系统不做后台静默更新。
- capture 的"宿主结构化要素"由调用方（人或宿主 Agent）提供；宿主自身是否使用大模型不在 Sker 边界内，Sker 本地推断不依赖外部模型。
- 混合检索模型为单一中英双语轻量静态词向量（非上下文推理大模型），SHA-256 随发行版 pinned；下载源可配置，默认源随文档公布；模型体积与下载耗时不计入默认体验指标。
- 30ms 微检预算在参考硬件与热缓存条件下以 P95 度量；冷启动首次调用允许一次性预热，预热不阻塞宿主（如实降级）。
- "连续高噪"默认定义为连续 2 个统计窗口 SNR >70%，窗口长度沿用 Ledger 现行统计窗口；两者均可配置。
- SNR 公式沿用 v0.1 定义：SNR = (not_triggered_in_logic + 人工覆写) / 总触发次数；零样本显示无数据。
- HTTP 共享模式默认部署于受信网络；可选 Bearer 令牌（可配置强制）作为边界保护，完整多租户鉴权不在 v0.2 范围。
- escalate 裁决的"授权评审者"= 非 PR 作者本人，且具备宿主平台该仓 Write/Maintain 权限或涉事路径 CodeOwner 资格；不自建独立权限体系。
- Windows 受支持版本与 Linux/macOS 验收用例集的具体清单在 plan 阶段确定；本规约只约束"同一用例集、同等通过"。
- 治理候选 PR 的目标仓库与发起身份沿用现有 Playbook 仓库与 CI 凭据机制；Agent 发起身份可被平台识别且无合并权限。
- v0.2.1 故事依赖 v0.1 已交付的 Ledger、CI 审计与凭据能力，以及 v0.2.0 产生的使用数据；不重做既有能力。