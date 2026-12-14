[English](../cli-reference.md) | **简体中文**

# Sker CLI 完整命令与配置参考手册 (CLI Reference)

`sker` 是 Sker 离线优先规约引擎与合规门禁的统一命令行入口。

---

## 一、全局语法与退出码规范

```bash
sker [OPTIONS] <COMMAND>
```

### 全局选项
- `-h, --help`: 打印帮助信息
- `-V, --version`: 打印版本号
- `--no-auto-compile`: 为 `check`、`consult`、`search`、`hook`、`mcp` 关闭隐式 Auto-Compile（详见 [四、v0.3 新增命令与开关](#四v03-新增命令与开关)）

### 退出码说明

| 退出码 | 语义状态 | 含义与判定说明 |
| :---: | :--- | :--- |
| **`0`** | **Passed** | 检查完全通过，未发现任何阻断性违规；或人机验证成功通过。 |
| **`1`** | **Blocked** | 命中确定性 `BLOCK` 规则，或 Agent 凭据缺失/签名失效/被篡改。本地 `sker check` 与 CI 均阻断（pre-commit 钩子据此拦截提交）。 |
| **`2`** | **Incomplete** | 命中了需人工确认的高危语义规则（`pending_semantic`），或分析不完整。**对人类开发者 Fail-Open（允许合并），对 Agent PR 严格阻断**。 |

`sker compile --check` 使用独立的只读退出码：`0` 产物新鲜且投影零漂移、`1` 产物过期或 `AGENTS.md` / `SKILL.md` 投影漂移、`2` 配置非法 / `min_version` 不匹配 / I/O 错误。

### 工作区发现（Monorepo）

未传 `--repo` 时，Sker 自当前目录逐层向上查找最近的 `.sker.yaml`，到达 `.git` 边界（目录或工作树/子模块 `.git` 文件）即停止；该目录即活跃工作区，`.sker/bundle.rkyv`、`.sker/bundle.sha256`、`.sker/bundle.fingerprint` 与 `.sker/.compile.lock` 均落盘于此。祖先规则与 `extends` 自 `.git` 根向内继承叠加，子包不得降级祖先 `BLOCK` 级强制规则。显式 `--repo <path>` 始终优先于向上发现。

---

## 二、核心命令详述

### 1. `sker init`
在目标仓库初始化 Sker 环境（克制式默认，绝不污染共享仓库）。

```bash
sker init [--repo <REPO>] [--agent <LIST>] [--git-hooks] [--with-presets] [--wrapper]
```
- `--repo <REPO>`: 仓库根目录路径（默认: `.`）
- `--agent <LIST>`: 显式启用的 Agent 集成列表，逗号分隔（如 `--agent claude,codebuddy`）
- `--git-hooks`: 安装轻量 `.git/hooks/pre-commit` 钩子调用 `sker check`，兜底任意不支持 MCP/AGENTS.md 的工具
- `--with-presets`: 自动按探测到的项目语言导入对应的内置预设规则包
- `--wrapper`: 生成便携引导脚本 `.sker/bin/skerw`（POSIX `sh`）与 `.sker/bin/skerw.cmd`（Windows）
- **生态感知**：自动探测 `package.json`（含是否已安装 `@ai-timer/sker`）、`pyproject.toml`、`Cargo.toml`、`.husky/`、`lefthook.yml` 与 `.pre-commit-config.yaml`，推荐对应安装方式，并优先生成可提交至 Git 的共享 Hook 配置而非 `.git/hooks/` 单机目录；仓库使用 npm 或 Wrapper 时，生成的 `.mcp.json` 与宿主 Hook 配置采用 `npx --no-install sker` 或 `.sker/bin/skerw`，不再写死裸 `sker`。
- **默认动作（未传 `--agent`）**：检测仓库语言，生成 `.sker.yaml` + `.sker/rules/` + 通用 `AGENTS.md` 受控引导块，幂等向 `.gitignore` 追加 Sker 可重建缓存与临时报告（`.sker/bundle.*`、`.sker/cache/`、`.sker/tmp/`、`.sker/check.json`、`.sker/report.json`、`*.sarif`、`sker-report.json`、`sker-check-report.json`；**绝不忽略 `.sker/credential.json`**，Agent PR 必须提交凭据供 CI 验证），并自动执行一次初始编译生成 `.sker/bundle.rkyv`（`init` 后 `sker check` / `doctor` 即刻可用）。
- **按需专属目录**：仅当仓库内原本已存在对应宿主目录（`.claude/`、`.codex/`、`.codebuddy/`、`.cursor/`、`.agent/` 等）或显式传入 `--agent` 时，才写入该工具的专属规则与 MCP 配置；若仅在本机 `$HOME` 检测到工具而仓内未启用，只打印友好 `hint`（可用 `sker agent add <name>` 补充）。

---

### 2. `sker agent`
声明式 Agent 集成管理（表驱动内置预设 + 自定义声明）。

```bash
sker agent list [--repo <REPO>]
sker agent add <NAME> [--repo <REPO>]
sker agent add custom --name <N> --rules-file <PATH> [--mcp-file <PATH>] [--repo <REPO>]
sker agent remove <NAME> [--repo <REPO>]
sker agent mcp-config
```
- `list`: 列出全部内置预设（`universal` / `claude` / `codex` / `antigravity` / `cursor` / `codebuddy` / `windsurf` / `opencode`）及当前仓库启用状态。
- `add <NAME>`: 幂等注册预设进 `.sker.yaml` 的 `agents` 列表，生成对应托管块与 MCP 配置（不破坏现有 `.sker/rules/` 与 `baseline.json`），并重新编译投影。
- `add custom`: 注册自定义声明 `{ name, rules_file, mcp_file }`，适配任意冷门/自研工具。
- `remove <NAME>`: 从 `.sker.yaml` 移除该集成。
- `mcp-config`: 打印标准 5 行通用 `mcpServers` JSON 片段，供任意 MCP 工具直接复制使用。

---

### 3. `sker doctor`
检查并诊断当前开发环境的完整性与就绪状态。

```bash
sker doctor [--repo <REPO>]
```
- **动作**：验证 Git 仓库状态、Playbook 规则包有效性、编译器环境，并按 `.sker.yaml` 已启用的 `agents` 列表逐一核验各接入点的托管块（≤ 300 tokens）与 MCP/Hook 配置健康。

---

### 4. `sker compile`
将本地规则、Playbook 与 overrides 编译构建为只读规则包与极速离线缓存。

```bash
sker compile [--repo <REPO>] [--playbook <PATH>] [--out <DIR>] [--update-lock] [--check]
```
- `--check`: 只读校验编译产物新鲜度/完整性与 `AGENTS.md` / `SKILL.md` 投影漂移，不向工作区写入任何变更
- `--update-lock`: 当配置了 `extends` 联邦规约源时，锁定或刷新各源 SHA-256 摘要至 `.sker.lock`。若远端源内容漂移且未更新 lock，编译将 fail-closed 拒绝。
- **动作**：验证所有 YAML 格式与独立 `detector_content`，执行有向无环图（DAG）无环检验，拦截中央 BLOCK 局部降级（`CentralBlockDowngrade`），运行确定性规则的正反例夹具（fixtures）回归测试，生成 `.sker/bundle.json` 与 `.sker/bundle.rkyv`，并更新领域技能投影。

---

### 5. `sker check`
对 Git diff 变更行执行增量规约检查与合规判定。

```bash
sker check [OPTIONS]
```
- `--repo <REPO>`: 仓库根目录（默认: `.`）
- `--ci`: 启用 CI 严格权威重算模式（默认输出 SARIF 至 `.sker/report.sarif` 与 CheckReport 至 `.sker/report.json`，亦可由参数覆盖）。`.sker/bundle.*` 已被 gitignore，CI 检出后须先运行 `sker compile` 重建规则包（官方 GitHub Action 已自动执行此步骤）。
- `--sarif <SARIF>`: 指定 SARIF 2.1.0 报告输出文件路径（如 `sker-results.sarif`）
- `--json <JSON>`: 指定 CheckReport 结构化 JSON 报告输出文件路径（如 `sker-check-report.json`）
- `--base <BASE>`: 显式对比的目标 Git 基线引用（如 `origin/main`），对比 `<rev>..HEAD`；本地非 `--ci` 时叠加工作区增量；引用不存在时清晰报错。CI 中亦可由环境变量 `GITHUB_BASE_SHA` 提供。
- `--credential <CREDENTIAL>`: 指定 Agent 凭据文件路径（默认读取 `.sker/credential.json`）
- **增量范围判定**：
  - 本地（未传 `--ci` 且未传 `--base`）：只要工作区存在已暂存/未暂存/未跟踪（未被 `.gitignore` 忽略）的改动，即以 `HEAD`（0 次提交时为空树）为基线完整扫描工作区全部新增/修改行；Sker 自身运行产物（`.sker/bundle.*`、`.sker/baseline.json`、`.sker/credential.json` 等）自动跳过。仅当工作区完全干净时才回退对比 `parent..HEAD`（根提交安全回退空树）。
  - CI（`--ci` 且未传 `--base`）：对比 `parent..HEAD`；单根提交或浅克隆找不到父提交时安全回退空树对比。

---

### 6. `sker consult`
方案规划前检索。输入自然语言意图及涉及的文件路径，按需输出匹配的负面知识与规约提示。

```bash
sker consult [OPTIONS] <INTENT> [PATHS]...
```
- `<INTENT>`: 变更意图简述（如 `"refactor authentication using jwt"`）
- `[PATHS]...`: 预计变动的目录或文件路径（如 `src/auth/`）
- `--repo <REPO>`: 仓库根目录（默认: `.`）

---

### 7. `sker search`
基于 Tantivy 的全库离线全文与标签检索。

```bash
sker search [OPTIONS] <QUERY>
```
- `<QUERY>`: 检索关键词或标签（如 `"eval"`, `"sql-injection"`）
- `--repo <REPO>`: 仓库根目录（默认: `.`）

---

### 8. `sker attest`
为当前 Git diff 生成防篡改的 Agent 合规证明凭据（`.sker/credential.json`）。

```bash
sker attest [OPTIONS]
```
- `--semantic <SEMANTIC>`: 针对触发的语义规则提交的合规声明 JSON 数组，格式形如 `'[{"rule_id":"...","state":"comply","declaration":"...","evidence_path":"...","evidence_line":10}]'`（默认: `[]`）
- `--output <OUTPUT>`: 凭据文件输出路径（如 `.sker/credential.json`）
- `--repo <REPO>`: 仓库根目录（默认: `.`）
- **安全保障**：凭据内绑定当前生效规则包与增量 diff 的 BLAKE3 摘要，并使用 RFC 8785 规范化签名。若包含 `escalate` 状态，CI 门禁将阻断退出码 1 拒绝合并。

---

### 9. `sker baseline`
管理存量债务基线快照。

```bash
sker baseline <COMMAND> [--repo <REPO>]
```
- `freeze`: 扫描全仓并将当前存量违规条目冻结至 `.sker/baseline.json`。
- `list`: 列出已在基线中被豁免的存量违规条目。
- `update`: 根据代码移动或重构，更新锚定标记。
- `prune`: 扫描并修剪已在代码中被修复、不再命中的过时基线项。

---

### 10. `sker mcp`
启动遵循 Model Context Protocol (MCP) 规范的服务，默认使用 stdio 传输。

```bash
sker mcp [--repo <REPO>]
sker mcp --repo <REPO> --http 127.0.0.1:8765
```

- stdio 模式暴露 `sker_consult`、`sker_search`、`sker_capture`、`sker_attest`、`sker_propose`。
- `--http <ADDR>`: 启用 Streamable HTTP，仅暴露 `sker_consult`、`sker_search`、`sker_capture_preview`；`sker_attest`、`sker_propose`、`sker_capture` 等写工具返回 HTTP 405。
- HTTP 令牌优先从 `SKER_MCP_HTTP_TOKEN` 读取，也可用 `--token <TOKEN>` 显式传入；不要将令牌写入仓库配置或文档。非 loopback 监听必须提供令牌。
- `--allowed-hosts <HOSTS>`: 追加允许的 Host；监听未指定地址（如 `0.0.0.0` / `::`）时必须至少提供一个值。

---

### 11. `sker hook`
在 Agent 执行工具调用或保存代码时执行的本地拦截器。

```bash
sker hook [--repo <REPO>] [--event pre-tool-use|post-tool-use] [EVENT] [--hard-block] [--budget-ms <MS>]
```
- 默认事件为 `pre-tool-use`；也可将 `pre-tool-use` 或 `post-tool-use` 作为位置参数传入。
- `post-tool-use`: 对单个变更文件执行确定性微检，30 ms 看门狗超时或解析不支持时显式返回降级结果。
- `--hard-block`: 命中硬性 `BLOCK` 规则时返回非零状态码阻断写入。
- `--budget-ms <MS>`: `post-tool-use` 微检看门狗预算（毫秒），默认 `30`，透传给 `MicroCheckRequest.budget_ms`。仅供 Debug 构建下的功能集成测试放宽预算以抵御共享 CI 虚拟机抖动；生产 Hook 不应调高，30 ms SLA 仍由 Release 基准严格守卫。
- 在交互终端直接运行时会先向 `stderr` 打印等待提示（正常由 Agent Hook 管道喂入 JSON；可手动粘贴 JSON 后按 Ctrl+D 结束输入），`stdout` JSON 输出协议不变。

---

### 12. `sker propose`
由 Agent 或工程师快速提交新的团队防踩坑候选规约。

```bash
sker propose [OPTIONS] <ENTRY> <RATIONALE>
```
- `<ENTRY>`: 拟添加的 Entry YAML 文件路径
- `<RATIONALE>`: 增加该规则的背景、事故经验或设计理由

---

### 13. `sker replay`
历史影子回放。在两个 Git Commit 历史窗口之间重放当前规则包，评估新增规则对历史提交的影响。

```bash
sker replay [OPTIONS] <FROM> <TO>
```
- `<FROM>`: 起始 Commit 引用
- `<TO>`: 结束 Commit 引用

---

## 三、v0.2 新增命令

### 1. `sker sync`
按 `.sker.yaml` 的 `extends` 拉取并校验远端 Playbook 归档，更新 `.sker.lock` 与内容寻址缓存。

```bash
sker sync [--repo <REPO>]
```
- 使用 rustls 校验证书与主机名；本地测试可通过 `SKER_TLS_CA_FILE` 显式添加 PEM 根证书，不能关闭校验。
- 远端令牌只从配置中 `token_env` 指定的环境变量读取。
- 已锁定且缓存完整的源在断网时仍可由 `compile` 使用；显式 `sync` 在远端不可用时失败。

### 2. `sker cache prune`
删除未被任何 lock 引用的远端归档缓存目录。

```bash
sker cache [--repo <REPO>] prune
```
- 默认缓存根为 `~/.sker/cache/playbooks`；`SKER_CACHE_DIR` 会覆盖其父目录。

### 3. `sker capture`
从单个源文件与变更意图确定性地生成候选规则及正反例夹具。

```bash
sker capture --repo <REPO> --source <PATH> [--before <REV> --after <REV>] [OPTIONS]
```
- `--dry-run`: 只输出预览，不写提案。
- 持久化模式只创建 `.sker/proposals/` 下的 `pending` 提案，不修改当前生效 bundle。
- `--message <INTENT>`: 自然语言规则意图；未传 `--source` 时可通过 `--before` / `--after` 捕获 Git diff。
- 可选元数据：`--language`、`--expected forbid|require`、`--domain`、`--title`、`--synonyms`。

### 4. `sker rule template`
列出、预览或导入内置规则包（7 大语言栈：`go`、`python`、`typescript`、`java`、`sql`、`dockerfile`、`hcl`，`terraform` 为 `hcl` 别名）或外部 Playbook。

```bash
sker rule template list
sker rule template show <PACK> [RULE_ID] [--yaml] [--fixtures]
sker rule template import <PACK> [--repo <REPO>] [--only <ID1,ID2>] [--dry-run] [--from <PATH_OR_URL>] [--conflict skip|rename|overwrite]
```
- `--on-conflict` 是 `--conflict` 的别名。
- `--only`: 仅导入逗号分隔的指定 `rule_id`。
- `--dry-run`: 预览导入结果，不写入磁盘。
- `--from`: 从本地 Playbook 目录或远端 HTTPS `.tar.gz` 归档导入（支持 `pack` 为 `all`）。
- 导入时执行正反例夹具校验；同 ID 规则默认跳过，不静默覆盖。

### 5. `sker model`
管理可选的本地向量模型。

```bash
sker model status
sker model download [MODEL] [--url <URL>]
```
- 默认模型为 `minishlab/potion-multilingual-128M`；权重与 tokenizer 按发布固定 SHA-256 校验。
- 缺失模型时 `consult` / `search` 使用 Tantivy BM25；损坏权重被隔离为 `model.safetensors.corrupt`，不影响词法检索。
- 模型目录可通过 `SKER_MODEL_DIR` 隔离。

### 6. `sker governance sync`
从 Ledger 健康指标生成规则降级/归档候选，并以 `(rule_id, action)` 保持幂等。

```bash
sker governance sync --repo <REPO> [--ledger-url <URL>] [--playbook-repo <PATH>] [--dry-run]
```
- 已有开放候选 PR 会被更新，不重复创建；Agent 永不自动合并。
- Ledger 地址默认读取 `SKER_LEDGER_URL`；令牌读取 `LEDGER_BEARER_TOKEN` 或 `SKER_LEDGER_TOKEN`。
- `--dry-run` 只报告候选，不写 journal、不创建或更新 PR。

### 7. `sker verify-credential --adjudications`
校验 Agent 凭据与人工升级裁决。

```bash
sker verify-credential [--credential <PATH>] [--report <PATH>] [--adjudications <JSON_OR_@PATH>] [--pr-context <JSON_OR_@PATH>]
```
- 默认凭据为 `.sker/credential.json`，默认报告为 `sker-check-report.json`。
- 裁决审批人不能是 PR 作者。
- 权限仅接受 `write`、`maintain`、`codeowner`。
- `head_sha` 必须是与当前 PR 完全一致的 40 位小写十六进制提交哈希。

---

## 四、v0.3 新增命令与开关

### 1. Auto-Compile（隐式按需编译）

适用于 `check`、`consult`、`search`、`hook`、`mcp`。执行前会针对解析后的 `.sker.yaml` 配置链、`.sker.lock`、排序后的 `.sker/rules/**` 与 `.sker/detectors/**` 以及当前格式/Schema 版本计算确定性源码指纹，并与 `.sker/bundle.fingerprint` / `.sker/bundle.rkyv` 比对。

- **缺失或过期**：静默重建 `.sker/bundle.rkyv` 与 `.sker/bundle.sha256`，随后无中断继续执行原命令。
- **并发安全**：对 `.sker/.compile.lock` 使用 `std::fs::File::lock()` 独占锁，获取锁后二次校验指纹，清理残留 `.<name>.<pid>.tmp`，并通过 `fs::rename` 原子替换。
- **Git 隔离**：Auto-Compile 绝不创建或修改受 Git 跟踪的 `AGENTS.md` / `SKILL.md`。
- **旧格式缓存**：缺失魔数头或版本不匹配的 `.sker/bundle.rkyv` 自动安全重建，不再抛出晦涩的 `corrupt bundle archive`；正文截断或 SHA-256 不匹配仍按完整性错误明确报告。
- **远端水合**：`.sker.lock` 中未缓存的条目拉取到 `~/.sker/cache/playbooks/<sha256>/` 并严格校验 SHA-256；断网时输出明确可操作的错误，不生成伪造规则，也不修改 `.sker.lock`。
- **`hook --event post-tool-use`**：Auto-Compile 在 30 ms 看门狗启动**之前**完成，锁等待与重建耗时不占用单文件预算；`MicroCheckResult.auto_compiled` 标识本次是否触发了自动编译。

### 2. `sker compile --check`

```bash
sker compile --check
```

CI 只读门禁：同时校验（a）编译产物新鲜度与完整性、（b）受 Git 跟踪的 `AGENTS.md` / `SKILL.md` 与期望渲染投影是否一致；**不向工作区写入任何变更**。

| 退出码 | 含义 |
| :---: | :--- |
| `0` | 产物新鲜且校验通过，投影零漂移 |
| `1` | 存在投影漂移或产物过期/不匹配；具体文件路径输出到 stderr |
| `2` | 配置非法、`min_version` 不匹配或 I/O 错误 |

### 3. `--no-auto-compile`

```bash
sker check --no-auto-compile
sker consult --no-auto-compile "use raw sql query" src/db/
```

为 `check`、`consult`、`search`、`hook`、`mcp` 关闭隐式重建；产物缺失、过期、缺失魔数头或版本不匹配时立即以退出码 `2` 失败，并提示先执行 `sker compile`。

### 4. `min_version` / `.sker-version` 版本防护

```yaml
# .sker.yaml
min_version: "0.3.0"
```
```text
# .sker-version
0.3.0
```

两种声明方式均受支持；两者冲突时取更严格（更高）的 SemVer，并明确提示冲突来源。Monorepo 中以整条配置链上最严格的声明为准。该检查在**读取或重建任何缓存之前**执行：二进制版本过低时以退出码 `2` 中止，并输出当前版本、要求版本与升级指令。

### 5. 便携 Wrapper（`.sker/bin/skerw`）

```bash
sker init --wrapper
.sker/bin/skerw check
```

生成 `.sker/bin/skerw`（POSIX `sh`）与 `.sker/bin/skerw.cmd`（Windows）。解析顺序：

1. `./node_modules/.bin/sker`
2. `PATH` 中的 `sker`
3. `~/.sker/cache/bin/vX.Y.Z/sker`

均未命中时按锁定版本通过 HTTPS 下载官方产物、严格校验 SHA-256、原子写入缓存后执行；离线或禁止下载时默认严格阻断（输出 1 行安装命令并非零退出）。可通过 `.sker.yaml` 的 `wrapper.missing_policy: skip` 或环境变量 `SKER_WRAPPER_POLICY=skip` 启用渐进跳过，`CI=true` 时该策略被忽略、始终严格。

---

## 五、配置文件结构速查

### 1. 根目录工程配置 `.sker.yaml` (`schema_version: sker.config/v1`)
```yaml
schema_version: sker.config/v1
min_version: "0.3.0"   # 可选：仓库要求的最低 CLI 版本（另见 .sker-version）
languages:
  - rust
  - python
  - go
agents:            # 旧键 hosts / integrations 在反序列化时仍兼容
  - universal
  - claude
  - codex
  - antigravity
  - codebuddy
  - name: inhouse-bot        # 自定义声明项
    rules_file: .inhouse/rules.md
    mcp_file: .inhouse/mcp.json
extends:
  - path: ./playbook
  - url: "https://example.com/team-playbook.tar.gz"
    source_id: team-playbook
    token_env: SKER_REMOTE_TOKEN
rules: []
wrapper:           # 可选：便携 Wrapper 策略
  pinned_version: "0.3.0"
  missing_policy: strict   # strict（默认）| skip
```

凭据不得写入 YAML：Ledger 地址使用 `SKER_LEDGER_URL`，令牌使用 `LEDGER_BEARER_TOKEN` 或 `SKER_LEDGER_TOKEN` 环境变量；HTTP MCP 令牌使用 `SKER_MCP_HTTP_TOKEN`。

内置预设与落盘位置：

| 预设 | 规则文件 | MCP 配置 |
| :--- | :--- | :--- |
| `universal` | `AGENTS.md` | `.mcp.json` |
| `claude` | `CLAUDE.md` | `.claude/settings.json`（含 PreToolUse Hook） |
| `codex` | `AGENTS.md` | `.codex/config.toml` |
| `antigravity` | `.agent/rules/sker.md` | `.mcp.json` |
| `cursor` | `.cursorrules` | `.cursor/mcp.json` |
| `codebuddy` | `.codebuddy/rules/sker.md` | `.codebuddy/mcp.json` |
| `windsurf` | `.windsurfrules` | `.codeium/windsurf/mcp_config.json` |
| `opencode` | `AGENTS.md` | `opencode.json` |

### 2. 版本声明文件 `.sker-version`
```text
0.3.0
```
纯文本文件，声明仓库要求的最低 CLI 版本。当 `.sker.yaml` 的 `min_version` 与 `.sker-version` 同时存在且冲突时，取更严格（更高）版本并提示冲突来源。

### 3. 本地 Playbook 清单 `.sker/sker.yaml` (`schema_version: sker.playbook/v1`)
```yaml
schema_version: sker.playbook/v1
playbook_id: my-service-guardrails
description: 核心架构红线与合规边界
rules:
  - rules/no-raw-sql.yaml
  - rules/mandatory-telemetry.yaml
```
