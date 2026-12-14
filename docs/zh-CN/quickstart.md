[English](../quickstart.md) | **简体中文**

# 业务仓 5 分钟快速接入指南 (Quickstart)

欢迎使用 **Sker**！本教程将指导你在 5 分钟内为已有或新建的代码仓库接入 Sker 负面知识护栏与 Agent 合规门禁。

---

## 1. 安装 Sker CLI

> 以下各渠道分发的是同一份 `v0.3.0` 二进制。npm 与 PyPI 产物均由同版本 GitHub Release 归档打包，二进制与发布 `sha256.sum` 完全一致；版本规划见 [CHANGELOG.zh-CN.md](../../CHANGELOG.zh-CN.md)。

### 方式一：npm（Node.js / TypeScript 项目，零安装脚本）
```bash
npm install --save-dev @ai-timer/sker
npx --no-install sker --version
```
在 `npm install --ignore-scripts` 下 100% 可用：主包通过 `optionalDependencies` 解析五个平台子包（`darwin-arm64`、`darwin-x64`、`linux-x64-musl`、`linux-arm64-musl`、`win32-x64`），**不含任何安装期生命周期脚本**。

### 方式二：PyPI（Python 与多语言项目，预编译二进制 Wheel）
```bash
pip install sker-cli
uvx --from sker-cli sker --version
```
无需 Rust 工具链，也无需 C 编译器。

### 方式三：cargo-binstall（Rust 项目，免编译）
```bash
cargo binstall --git https://github.com/ai-timer/sker sker
```

### 方式四：mise（团队统一版本锁定）
```toml
# .mise.toml
[tools]
"ubi:ai-timer/sker" = "0.3.0"
```
```bash
mise install
sker --version
```
`mise` 为全团队锁定精确 CLI 版本，并与仓库的 `min_version` / `.sker-version` 声明协同工作。

### 方式五：官方一键安装脚本（macOS & Linux）
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
```
> 安装脚本会自动检测操作系统与架构，将预编译二进制下载并安装至 `~/.cargo/bin/sker`。请确保 `~/.cargo/bin` 已加入系统 `PATH`。

### 方式六：Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

### 方式七：源码编译安装
需要本地具备 Rust 1.85+（Edition 2024）环境：
```bash
git clone https://github.com/ai-timer/sker.git
cd sker
cargo install --path crates/sker-cli
```

验证安装：
```bash
sker --version
```

> **完全不想全局安装？** 直接看 [2.1 便携 Wrapper](#21-可选便携-wrapper-sker-init---wrapper)：`sker init --wrapper` 会生成可提交的 `.sker/bin/skerw`，队友与 AI 宿主无需预装任何 CLI。

---

## 2. 仓库初始化 (`sker init`)

进入你的项目根目录，运行初始化命令：

```bash
cd /path/to/your/project
sker init
```

`sker init` 会自动执行以下操作：
1. **识别语言环境**：自动检测项目使用的语言（Go、TypeScript/JavaScript、Python、Rust 等）；
2. **生成跨平台通用最小集**：根目录 `.sker.yaml`（工程主配置）、`.sker/rules/`（本地业务规则目录）与通用 `AGENTS.md` 常驻引导块（不超过 300 tokens）；
3. **幂等维护 `.gitignore`**：追加 Sker 可重建缓存与临时报告（`.sker/bundle.*`、`.sker/cache/`、`.sker/tmp/`、`.sker/check.json`、`.sker/report.json`、`*.sarif`、`sker-report.json`、`sker-check-report.json`）；**绝不忽略 `.sker/credential.json`**（Agent PR 必须提交凭据供 CI 验证）；
4. **自动初始编译**：生成 `.sker/bundle.rkyv`，`init` 后立刻运行 `sker check` / `sker doctor` 零报错可用。

**克制的按需接入**：仅当仓库内原本已存在对应宿主目录（`.claude/`、`.codex/`、`.codebuddy/`、`.cursor/`、`.agent/` 等）时，才写入该工具的专属规则与 MCP 配置；仅在本机 `$HOME` 检测到工具而仓内未启用时，只打印友好 `hint`，绝不污染共享仓库。也可显式启用或后续补充：

```bash
sker init --agent claude,codebuddy   # 显式启用指定集成
sker agent add cursor                # 后续按需补充
sker init --git-hooks                # 安装 pre-commit 钩子兜底任意工具
```

**生态感知接入**：`sker init` 还会探测 `package.json`（含是否已安装 `@ai-timer/sker`）、`pyproject.toml`、`Cargo.toml`、`.husky/`、`lefthook.yml` 与 `.pre-commit-config.yaml`，推荐对应的安装方式（npm `optionalDependencies` / PyPI Wheel + `pre-commit` / `cargo-binstall` + `mise`），并**优先生成可提交至 Git 的共享 Hook 配置**，而不是队友永远拿不到的 `.git/hooks/` 单机文件；`--git-hooks` 仍作为显式本地兜底保留。

### 2.1 可选：便携 Wrapper（`sker init --wrapper`）

```bash
sker init --wrapper
```

生成 `.sker/bin/skerw`（POSIX `sh`）与 `.sker/bin/skerw.cmd`（Windows）：体积极小、不依赖任何第三方运行时。提交后队友无需全局安装：

1. `./node_modules/.bin/sker`（npm 项目）
2. `PATH` 中的 `sker`
3. `~/.sker/cache/bin/vX.Y.Z/sker`

三者均未命中时，Wrapper 按锁定版本通过 HTTPS 下载官方产物、严格校验 SHA-256、原子写入缓存后执行。离线或禁止下载时默认**严格阻断**：输出 1 行安装命令并非零退出；非 CI 环境可通过 `.sker.yaml` 的 `wrapper.missing_policy: skip` 或环境变量 `SKER_WRAPPER_POLICY=skip` 启用渐进跳过（告警并以零退出码放行），`CI=true` 时始终严格。

当仓库使用 npm `@ai-timer/sker` 或已启用 Wrapper 时，`sker init` 与 `sker agent` 生成的 `.mcp.json` 及宿主 Hook 配置会自动采用 `npx --no-install sker` 或 `.sker/bin/skerw`，不再写死裸 `sker`，从而彻底消除队友打开 AI 宿主时的 `ENOENT` 启动失败。

---

## 3. 环境与健康诊断 (`sker doctor`)

运行环境就绪检查，验证 Git、编译器及规则加载状态：

```bash
sker doctor
```

若全部就绪，将显示（默认 `universal` 最小集示例，退出码 0）：
```text
PASS bundle hash
PASS AGENTS.md managed block <= 300 tokens
SKIP optional universal MCP (.mcp.json not present; run 'sker agent add universal' if using an MCP client)
SKIP optional Ledger: SKER_LEDGER_URL not configured
```

> 默认初始化不写入 `.mcp.json`，doctor 对其仅 SKIP 不 FAIL；`sker init` → `sker doctor` → `sker check` 在全新空仓中三者均以退出码 0 通过。

---

## 4. 存量债务冻结与清理 (`sker baseline`)

如果是向成熟的遗留项目中接入 Sker，现有代码中可能已存在存量违规。为了不阻断日常业务迭代，可以将存量问题一次性冻结：

```bash
# 扫描全仓并生成基线快照 .sker/baseline.json
sker baseline freeze

# 查看已冻结的存量条目清单
sker baseline list

# 随业务重构与清理，裁剪已解决的失效条目
sker baseline prune
```

> **注意**：Sker 的 Baseline 采用基于语法 AST 节点与规范化代码片段锚定，**代码行号变动或格式调整不会导致 Baseline 失效**！后续日常检查将只针对 Git diff 新增或修改的行生效。

---

## 5. 本地增量检查 (`sker check`)

在开发者或 Agent 修改代码后，只需毫秒级扫描本次 Git 变更：

```bash
# 检查当前工作区变更（已暂存 + 未暂存 + 未跟踪新文件；工作区干净时回退 parent..HEAD）
sker check

# 输出格式示例：
# 6caf3f1b...: 0 finding(s), 42 changed line(s)
# 退出码 0 代表检查通过；命中确定性 BLOCK 规则时退出码 1（pre-commit 钩子据此拦截）
```

如果在规划变更前需要查询项目是否存在特定限制，可直接运行：
```bash
sker consult "use raw sql query" src/database/
```

### 5.1 Auto-Compile（无需手动 `sker compile`）

`check`、`consult`、`search`、`hook`、`mcp` 会比对源码指纹（`.sker.yaml` 配置链 + `.sker.lock` + `.sker/rules/**` + `.sker/detectors/**`）与 `.sker/bundle.rkyv`，缺失或过期时静默重建——无论是刚 `git clone`、刚 `git pull` 拉到新规约，还是本机残留旧版 v0.2 缓存。

- 并发进程由 `.sker/.compile.lock` 独占文件锁串行化；重建先写临时文件再原子替换，任何并发读写都不会读到半成品。
- Auto-Compile **绝不**创建或修改受 Git 跟踪的 `AGENTS.md` / `SKILL.md`，`git status` 保持洁净。
- `.sker.lock` 中尚未缓存的远端条目会水合到 `~/.sker/cache/playbooks/<sha256>/` 并严格校验 SHA-256；断网时输出明确可操作的错误，绝不生成伪造规则，也不改写 `.sker.lock`。

```bash
# CI 只读门禁：同时校验产物新鲜度与 AGENTS.md / SKILL.md 投影漂移
sker compile --check          # 退出码 0 一致 / 1 漂移或过期 / 2 配置非法或 min_version 不匹配

# 严格只读流水线：禁止隐式重建
sker check --no-auto-compile  # 产物缺失/过期/旧格式时以退出码 2 失败，并提示先执行 `sker compile`
```

### 5.2 版本防护（`min_version` / `.sker-version`）

声明仓库要求的最低 CLI 版本：

```yaml
# .sker.yaml
min_version: "0.3.0"
```
```text
# .sker-version
0.3.0
```

两者同时存在且冲突时取更严格（更高）版本，并提示冲突来源；二进制版本过低时会在**读取或重建任何缓存之前**中止，错误信息包含当前版本、要求版本与升级指令。Monorepo 中以整条配置链上最严格的声明为准。

### 5.3 Monorepo 子目录直接使用

无需传 `--repo`，在任意子目录直接运行：

```bash
cd apps/web && sker check
```

Sker 自当前目录逐层向上查找最近的 `.sker.yaml`，到达 `.git` 边界（目录或工作树/子模块 `.git` 文件）即停止；该目录即**活跃工作区**，`.sker/bundle.rkyv`、`.sker/bundle.sha256` 与 `.sker/.compile.lock` 均落盘于此。祖先规则与 `extends` 从 `.git` 根向内继承叠加；子包可追加规则或收紧策略，但**不得静默屏蔽或降级祖先声明的 `BLOCK` 级强制规则**。显式 `--repo <path>` 始终优先于向上发现，保证脚本与 CI 的确定性。

---

## 6. GitHub Actions CI 权威门禁接入

在项目根目录下创建 `.github/workflows/sker.yml`：

```yaml
name: Sker Governance Gate

on:
  pull_request:
    branches: [main, master]

permissions:
  contents: read
  pull-requests: write   # 渲染 PR 幂等合规矩阵评论
  issues: write          # PR 评论 API
  security-events: write # 上传 SARIF 报告到 GitHub Security

jobs:
  sker-check:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout code
        uses: actions/checkout@v4
        with:
          fetch-depth: 0 # 必须拉取完整历史以计算准确增量 diff

      - name: Install Sker CLI（显式锁定版本）
        run: pip install sker-cli==0.3.0   # 或：npm install --save-dev @ai-timer/sker@0.3.0

      - name: Verify compiled bundle and projections（只读）
        run: sker compile --check

      - name: Run Sker Governance Gate
        uses: ai-timer/sker/action@v0.3.0
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

> 建议在 CI 中显式安装 CLI：Action 内置的兜底安装器锁定的是其自身发布版本，显式安装才能让 CLI 版本可控并与仓库 `min_version` 保持一致。

---

## 7. 常见故障排查

| 现象 | 原因 | 处理 |
| :--- | :--- | :--- |
| 提示缓存格式版本不兼容、要求执行 `sker compile`（退出码 `2`） | 传了 `--no-auto-compile`，而产物缺失、过期或为旧格式 | 执行 `sker compile`，或去掉 `--no-auto-compile` |
| 断网时报 `.sker.lock` 远端条目未缓存 | Auto-Compile 无法在离线状态水合远端规约 | 联网重试，或在有网机器执行 `sker sync`；Sker 绝不伪造规则，也不改写 `.sker.lock` |
| `min_version` 不匹配（退出码 `2`） | 本机二进制版本低于仓库要求 | 按 npm / PyPI / `cargo binstall` / `mise` 升级；错误信息会给出当前版本与要求版本 |
| `sker compile --check` 退出码 `1` | 产物过期，或 `AGENTS.md` / `SKILL.md` 投影漂移 | 执行 `sker compile`（该门禁本身不写工作区）并提交刷新后的投影 |
| `@ai-timer/sker: unsupported platform ...` | 当前 OS/CPU 无预编译平台包 | 改用 `cargo binstall --git https://github.com/ai-timer/sker sker` 或手动下载 Release 归档 |
| `.sker/bin/skerw` 输出 1 行安装命令并非零退出 | 默认严格阻断：本地无 `sker` 且无法下载缓存 | 安装 CLI，或在非 CI 环境配置 `wrapper.missing_policy: skip` / `SKER_WRAPPER_POLICY=skip` |
| `.sker/` 只读 | Auto-Compile 无法获取 `.sker/.compile.lock` 或替换产物 | 放开 `.sker/` 写权限，或预先编译后使用 `--no-auto-compile` |
| 子包规则看似缺失 | 未按预期发现父级 `.sker.yaml` 配置链 | 在目标目录运行，或显式传 `--repo <path>` |

至此，你的代码仓库已经具备了企业级 AI 编码代理负面知识防护体系！接下来可参阅：
- [如何编写规约与 Fixtures](writing-rules.md)
- [Agent 集成指南 (Codex/Claude/Cursor)](agent-integration.md)
