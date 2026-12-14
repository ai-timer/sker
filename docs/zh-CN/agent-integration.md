[English](../agent-integration.md) | **简体中文**

# AI 编码代理深度集成指南 (Agent Integration)

Sker 专为让各种 AI 编码助手（Codex、Claude Code、Antigravity、Cursor 等）无感遵守团队负面知识而设计。核心原则是：**规则扩充至 500+ 条时，常驻上下文成本严格保持为 $O(1)$**。

---

## 1. 代理两步工作协议 (Two-Step Protocol)

在执行 `sker init` 后，Sker 会按 `.sker.yaml` 中启用的 `agents` 列表，在各接入点的规则文件（默认始终包含 `AGENTS.md`，启用 `claude` 时含 `CLAUDE.md`、启用 `antigravity` 时含 `.agent/rules/sker.md` 等）中幂等注入受管理的微型指令块（< 300 tokens）：

```markdown
<!-- sker:managed:start -->
1. Read the matched rule and its scope.
2. Apply the rule, then run its positive and negative fixtures.
Before changing code: run `sker consult` for the relevant paths.
After changes: run `sker check` and resolve deterministic BLOCK findings.
<!-- sker:managed:end -->
```

这确保了无论 Agent 的上下文窗口有多大，它都不会被冗长的规则说明所淹没，而是通过“按需检索 + 事后校验”的方式高效工作。

---

## 2. 声明式 Agent 集成 (`sker agent`)

Sker 采用**表驱动声明式预设 + 自定义声明**结构适配长尾工具生态。内置预设：`universal` / `claude` / `codex` / `antigravity` / `cursor` / `codebuddy` / `windsurf` / `opencode`。

```bash
# 列出全部内置预设与当前仓库启用状态
sker agent list

# 幂等启用预设（写入 .sker.yaml、生成托管块与 MCP 配置并重新编译投影）
sker agent add codebuddy

# 自定义声明：适配任意冷门/自研工具
sker agent add custom --name inhouse-bot --rules-file .inhouse/rules.md --mcp-file .inhouse/mcp.json

# 移除集成
sker agent remove codebuddy

# 打印标准 5 行通用 mcpServers JSON 片段，供任意 MCP 工具直接复制
sker agent mcp-config
```

`sker init` 的默认行为是克制的：仅生成跨平台通用最小集（`.sker.yaml` + `.sker/rules/` + `AGENTS.md`）并自动完成初始编译；只有仓库内原本已存在对应宿主目录（如 `.claude/`、`.codex/`、`.codebuddy/`、`.cursor/`、`.agent/`）或显式传入 `--agent claude,codebuddy` 时才写入专属配置。仅在本机 `$HOME` 检测到工具时只打印 `hint`，绝不污染共享仓库。

对于不支持 MCP / AGENTS.md 的工具，可用 git 钩子兜底：

```bash
sker init --git-hooks   # 安装 .git/hooks/pre-commit 调用 sker check
```

### 内置预设落盘位置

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

> **默认 `universal` 与显式启用的区别**：未传 `--agent` 且仓内无宿主目录时，fallback 的 `universal` 只投影 `AGENTS.md`，**不会写入 `.mcp.json`**；此时 `sker doctor` 对缺失的 `.mcp.json` 输出 `SKIP optional universal MCP`（绝不判 FAIL）。仅当显式执行 `sker agent add universal`（或 `sker init --agent universal`）时才写入上表中的 MCP 配置；若 `.mcp.json` 已存在但损坏或缺少 `sker` 入口，doctor 仍会判 FAIL。

---

## 3. MCP 协议集成 (Model Context Protocol)

Sker 内置标准的 Model Context Protocol (MCP) 服务器，支持 Claude Desktop、Codex CLI、Cursor 等现代化 Agent 环境。

### 启动与测试 MCP 服务
```bash
sker mcp
```

### 对外暴露的核心 MCP 工具

| 工具名称 | 参数 | 职责描述 |
| :--- | :--- | :--- |
| `sker_consult` | `intent` (string), `paths` (array) | **方案规划前调用**：根据意图与目标文件路径，按需检出相关架构红线与替代方案 |
| `sker_search` | `query` (string) | **离线词法搜索**：通过 Tantivy 离线检索规则库；可选模型启用时保留词法召回 |
| `sker_capture` | 源文件与变更意图 | **候选规则捕获**：确定性生成正反例夹具与待审提案 |
| `sker_attest` | `semantic_verdicts` (object) | **合规凭据签发**：对高危语义规则提供声明，生成绑定的防篡改凭据 |
| `sker_propose` | `entry_yaml` (string), `rationale` (string) | **新规约提案**：由 Agent 提议将刚踩过的新坑沉淀为待审条目 |

### Streamable HTTP 只读共享模式

```bash
# 由 CI 或 secret manager 注入，勿写入文件
: "${SKER_MCP_HTTP_TOKEN:?set SKER_MCP_HTTP_TOKEN before starting HTTP MCP}"
sker mcp --repo . --http 127.0.0.1:8765
```

HTTP 模式仅暴露 `sker_consult`、`sker_search`、`sker_capture_preview`；`sker_capture`、`sker_attest`、`sker_propose` 等写工具由服务端拦截并返回 HTTP 405。非 loopback 地址必须提供令牌；监听未指定地址（如 `0.0.0.0` / `::`）时还必须通过 `--allowed-hosts` 至少指定一个允许的 Host。令牌只从环境变量或启动参数注入，不写入 `.mcp.json`、`.sker.yaml` 或文档。

### 客户端接入配置示例

#### Claude Code / Claude Desktop (`.claude/settings.json`)
```json
{
  "mcpServers": {
    "sker": {
      "command": "sker",
      "args": ["mcp"]
    }
  }
}
```

#### Codex (`.codex/config.toml`)
```toml
# sker:managed:start
[mcp_servers.sker]
command = "sker"
args = ["mcp"]
# sker:managed:end
```

#### Antigravity (`~/.gemini/antigravity/mcp_config.json`)
```json
{
  "mcpServers": {
    "sker": {
      "command": "sker",
      "args": ["mcp"]
    }
  }
}
```

#### CodeBuddy (`.codebuddy/mcp.json`)
```json
{
  "mcpServers": {
    "sker": {
      "command": "sker",
      "args": ["mcp"]
    }
  }
}
```

#### 任意其他 MCP 工具
运行 `sker agent mcp-config` 获取通用片段直接复制：
```json
{
  "mcpServers": {
    "sker": { "command": "sker", "args": ["mcp"] }
  }
}
```

---

## 4. 编辑器与工具拦截 Hook (`sker hook`)

当 Agent 尝试通过工具直接写入违规代码时，可在 Tool Use 前后挂载 `sker hook` 进行即时拦截：

```bash
# 写入前检查（默认事件）
sker hook --hard-block

# 写入后单文件微检；超时或不支持解析时显式降级
sker hook --event post-tool-use
```

`post-tool-use` 读取宿主 Hook JSON 中的单个文件路径与内容，仅运行作用域匹配的确定性规则，避免全仓扫描；Release 基准以 1000 次检查的 P95 ≤ 30 ms 为预算。只读工具与 `sker_*` 工具会快速豁免。

> **Auto-Compile 与 30 ms 预算隔离**：`sker hook --event post-tool-use` 会在看门狗启动**之前**完成产物刷新，锁等待与重建耗时不计入单文件预算——`git pull` 新规约后的首次编辑不再误报 `Degraded`；`MicroCheckResult.auto_compiled` 标识本次是否触发了自动编译。传 `--no-auto-compile` 可禁止隐式重建（产物缺失或过期时以退出码 `2` 失败）。

在 Claude Code 中可将其配置为 Tool Call 拦截器，一旦生成的文件命中了确定性 `BLOCK` 规则，Hook 会在写入前向 Agent 吐出清晰的错误及建议替换方案，迫使 Agent 自动进行重试修复。

> 在交互终端直接运行 `sker hook` 时，会先向 `stderr` 打印等待提示（正常由 Agent Hook 管道喂入 PreToolUse JSON；手动调试可粘贴 JSON 后按 Ctrl+D / Ctrl+C），`stdout` 的 JSON 输出协议保持不变。

---

## 5. 防篡改 Agent 凭据签发 (`sker attest`)

当代码修改完成并经过本地检查后，Agent 可通过 `sker attest` 生成加密签名的合规凭据：

```bash
# 为本次针对 git diff 的修改生成凭据
sker attest --semantic '[{"rule_id":"cross-service-notification","state":"comply","declaration":"Reviewed logic","evidence_path":"src/service.go","evidence_line":10}]' --output .sker/credential.json
```

### 凭据结构与密码学绑定
生成的 `.sker/credential.json` 包含：
- **`bundle_sha256`**：绑定当前生效的规则包哈希；
- **`diff_tree_hash`**：基于当前 Git 增量变更计算的 BLAKE3 哈希；
- **`semantic_verdicts`**：针对高危语义规则做出的明确遵守声明；
- **`credential_blake3`**：依据 RFC 8785（JSON Canonicalization Scheme）对凭据规范化后计算的 BLAKE3 摘要。

> **防篡改保障**：如果人类或恶意脚本在签发后篡改了凭据中的任何字段，或者进一步修改了代码导致 Git diff 发生变化，CI 权威门禁在重新计算时将发现哈希不一致，立刻予以阻断！

---

## 6. MCP/Hook 统一解析链

在 `.mcp.json` 或宿主 Hook 配置中写死裸 `sker` 命令，会在任何未全局安装的队友机器上以 `ENOENT` 启动失败。`sker init` 与 `sker agent` 因此按仓库生态自动选择执行入口：

| 仓库形态 | 生成的执行入口 |
| :--- | :--- |
| `package.json` 中含 `@ai-timer/sker` | `npx --no-install sker` |
| 存在 `.sker/bin/skerw`（`sker init --wrapper`） | `.sker/bin/skerw` |
| 二者皆无 | `sker`（依赖全局安装） |

```json
{
  "mcpServers": {
    "sker": { "command": "npx", "args": ["--no-install", "sker", "mcp"] }
  }
}
```
```json
{
  "mcpServers": {
    "sker": { "command": ".sker/bin/skerw", "args": ["mcp"] }
  }
}
```

`npx --no-install` 运行时绝不下载，只解析已安装的包，因此在 `--ignore-scripts` 企业环境与离线机器上同样可用。

### 便携 Wrapper（`.sker/bin/skerw`）

```bash
sker init --wrapper      # 生成 .sker/bin/skerw（POSIX sh）与 .sker/bin/skerw.cmd（Windows）
.sker/bin/skerw check    # 无需任何全局安装即可运行
```

解析顺序（本地快速路径，不发起网络请求）：`./node_modules/.bin/sker` → `PATH` 中的 `sker` → `~/.sker/cache/bin/vX.Y.Z/sker`。均未命中时按锁定版本通过 HTTPS 下载官方产物、严格校验 SHA-256、原子写入缓存后执行；校验失败则删除临时文件并拒绝执行。离线或禁止下载时默认**严格阻断**：输出 1 行安装命令并非零退出；可通过 `.sker.yaml` 的 `wrapper.missing_policy: skip` 或环境变量 `SKER_WRAPPER_POLICY=skip` 改为告警并以 `0` 退出，`CI=true` 时该策略被忽略。

---

## 7. 共享 Git Hook 集成

`.git/hooks/` 无法随 Git 提交，安装其中的钩子只在执行 `sker init` 的那台机器上生效。`sker init` 会探测仓库已有的 Hook 管理器，并优先生成可共享的配置：

| 探测到 | 共享接入方式 |
| :--- | :--- |
| `.husky/` | `.husky/pre-commit` 中调用 `sker check` |
| `lefthook.yml` | 在 `lefthook.yml` 的 `pre-commit` 中登记命令 |
| `.pre-commit-config.yaml` | `repo: https://github.com/ai-timer/sker`，使用 `sker-check` 与 `sker-compile-check` |
| 均未探测到 | `sker init --git-hooks` 作为显式本地兜底 |

```yaml
# .pre-commit-config.yaml
repos:
  - repo: https://github.com/ai-timer/sker
    rev: v0.3.0
    hooks:
      - id: sker-check
      - id: sker-compile-check
```

`sker-check` 对仓库执行 `sker check`；`sker-compile-check` 执行只读的 `sker compile --check` 漂移门禁。两者均通过 `sker-cli` Wheel 安装，无需 Rust 工具链。
