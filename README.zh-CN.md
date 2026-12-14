[English](README.md) | **简体中文**

# Sker

> **面向 AI 编码代理（Coding Agents）的负面知识护栏与可审计合规编译器**
> 
> *Offline-first negative knowledge guardrails and auditable compliance compiler for AI coding agents.*

[![CI](https://github.com/ai-timer/sker/actions/workflows/ci.yml/badge.svg)](https://github.com/ai-timer/sker/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ai-timer/sker?include_prereleases)](https://github.com/ai-timer/sker/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

---

## 📚 文档中心 (Documentation)

| 文档指南 | 适用场景与内容简介 |
| :--- | :--- |
| 🚀 **[快速开始 (Quickstart)](docs/zh-CN/quickstart.md)** | 5 分钟在已有或全新业务仓中接入 Sker 全流程 |
| ✍️ **[规约编写与 Fixtures (Writing Rules)](docs/zh-CN/writing-rules.md)** | AST 语法规则、启发式语义规则、强制测试夹具与防投毒覆盖 |
| 🤖 **[Agent 深度集成 (Agent Integration)](docs/zh-CN/agent-integration.md)** | Codex / Claude Code / Antigravity / Cursor / CodeBuddy 声明式接入、MCP 工具与 Hook 拦截 |
| 🛡️ **[CI 权威重算与审计 (CI & Audit)](docs/zh-CN/ci-and-audit.md)** | GitHub Composite Action、SARIF 报告与人机混合判定模型 |
| 📊 **[Ledger 遥测与治理 (Ledger & Telemetry)](docs/zh-CN/ledger-and-telemetry.md)** | **可选组件**：GHCR 镜像一键部署监控大盘、CLI/CI 遥测端到端上报、7 项核心指标与 SNR 噪音率治理 |
| 🧩 **[预设库与生态 (Presets & Ecosystem)](docs/zh-CN/presets-and-ecosystem.md)** | 7 大语言栈 21 条内置预设规则、`extends` 订阅 vs `rule template import --from` 定制与共享 Playbook |
| ⬆️ **[升级指南 (Upgrading)](docs/zh-CN/upgrading.md)** | CLI 升级、Ledger 容器与数据库迁移、已有项目重建 `.sker/bundle.rkyv` 与同步 `.sker.lock` 清单 |
| 📖 **[CLI 完整命令参考 (CLI Reference)](docs/zh-CN/cli-reference.md)** | CLI 语法、Flags 参数、远端同步、HTTP MCP、Hook 与裁决配置参考 |

---

## 什么是 Sker？

在现代软件工程中，AI 编码代理极大提升了开发速度，但往往缺乏项目特有的上下文，频繁违反团队沉淀的架构红线、反复踩入历史故障深坑。传统的 Prompt 堆砌不仅容易引发模型遗忘，更在规则库扩大时导致上下文窗口爆炸。

**Sker** 将团队积累的“负面知识”（*What NOT to do*）编译为机器可执行、离线优先的规则包，通过分层护栏设计保证规则库在增至 500+ 条时仍维持 **$O(1)$ 的代理常驻上下文成本**，并对每一次代码合并提供不可抵赖的密码学凭据审计。

```mermaid
flowchart LR
    A["L1: 规划前检索<br/><code>sker consult</code> / MCP"] --> B["L2: 原生编码与保存<br/>Agent Tool Hook 拦截"]
    B --> C["本地增量检查<br/><code>sker check</code> + BLAKE3 凭据"]
    C --> D["L3: 权威 CI 门禁<br/>GitHub Action 独立重算"]
    D --> E["L4: 遥测与治理<br/>Sker Ledger SNR 监控"]
```

- **Rust 安全依赖约束**：不引入 `git2`、`openssl-sys`、`onig_sys`、`zstd-sys` 或 C++ 版 `esaxx-rs`；tree-sitter 与 ring 为既有解析/TLS 基线，跨 macOS、Linux 与 Windows 原生运行；
- **离线优先 (Offline-First)**：本地编译、语法分析与检索全程离线，零外部网络依赖；
- **存量债务安全基线 (Baseline)**：采用语法 AST 节点与规范化片段锚定，行号位移不失效；
- **绝对权威中心**：CI 独立检出全量重算，拒绝盲信本地声明，支持双人签批防规则投毒。

---

## v0.3.0 新特性速览

- **透明按需 Auto-Compile**：`check`、`consult`、`search`、`hook`、`mcp` 会比对源码指纹（`.sker.yaml` 链 + `.sker.lock` + `.sker/rules/**` + `.sker/detectors/**`）与已编译产物，缺失或过期时静默重建 `.sker/bundle.rkyv`；并发进程由 `.sker/.compile.lock` 独占锁串行化，且**绝不改脏受 Git 跟踪的 `AGENTS.md` / `SKILL.md`**。
- **CI 只读门禁**：`sker compile --check` 只读校验产物新鲜度与投影漂移（退出码 `0` / `1` / `2`，不写工作区）；`--no-auto-compile` 可在严格只读流水线中禁止隐式重建。
- **版本防错配**：`.sker/bundle.rkyv` 携带 16 字节魔数/Schema 版本头（旧版 v0.2 缓存自动安全重建，不再报晦涩的 `corrupt bundle archive`）；`.sker.yaml` 的 `min_version` 或 `.sker-version` 文件会在二进制版本过低时立即阻断并给出升级指引。
- **Monorepo 开箱即用**：不传 `--repo` 时自当前目录逐层向上查找最近的 `.sker.yaml`（到 `.git` 边界停止），产物落盘于该活跃目录，并从 `.git` 根向内继承祖先规则；子包可追加或收紧规则，但**不得静默降级祖先 `BLOCK` 级强制规则**。
- **零摩擦多生态分发**：零脚本 npm 包、预编译 PyPI Wheel、`cargo-binstall` 元数据、`mise` 版本锁定，以及便携 `.sker/bin/skerw` Wrapper 与统一的 MCP/Hook 解析链。

---

## 快速安装

> 以下各渠道分发的是同一份 `v0.3.0` 二进制。npm 与 PyPI 产物均由同版本 GitHub Release 归档打包，二进制与发布 `sha256.sum` 完全一致。

### 方式一：npm（Node.js / TypeScript 项目，零安装脚本）
```bash
npm install --save-dev @ai-timer/sker
npx --no-install sker --version
```
在 `npm install --ignore-scripts` 下 100% 可用：主包通过 `optionalDependencies` 声明五个平台子包（`darwin-arm64`、`darwin-x64`、`linux-x64-musl`、`linux-arm64-musl`、`win32-x64`），**不含任何安装期生命周期脚本**。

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

### 方式五：官方一键安装（macOS & Linux）
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
```

### 方式六：Homebrew (macOS)
```bash
brew install ai-timer/tap/sker
```

### 源码构建
```bash
cargo build --release -p sker
./target/release/sker --version
```

> **不想强制全局安装？** 执行一次 `sker init --wrapper` 并提交 `.sker/bin/skerw`（及 `.sker/bin/skerw.cmd`）：队友与 AI 宿主可直接执行该脚本，无需预装 CLI。详见 [Agent 深度集成](docs/zh-CN/agent-integration.md)。

---

## 5 分钟上手体验

```bash
# 1. 在项目根目录初始化 Sker 规约与 Agent 指导（自动生成 .sker.yaml、引导块与初始 bundle）
sker init --with-presets

# 2. 检查开发环境就绪状态
sker doctor

# 3. 冻结存量代码债务（后续日常检查仅关注 Git 增量 diff）
sker baseline freeze

# 4. 执行本地增量检查（缺失/过期的 bundle 由 Auto-Compile 静默重建）
sker check

# 5. Agent 规划前检索相关防踩坑提示
sker consult "use raw sql query" src/db/

# 6. 按需启用更多 Agent 集成（claude / codex / cursor / codebuddy / windsurf / opencode ...）
sker agent list
sker agent add codebuddy

# 7. 可选：生成可提交的便携 Wrapper，队友无需全局安装
sker init --wrapper

# 8. 可选：CI 只读漂移门禁
sker compile --check
```

> **Auto-Compile**：`git clone` / `git pull` 之后，`check` / `consult` / `search` / `hook` / `mcp` 会自动重建 `.sker/bundle.rkyv`，无需手动执行 `sker compile`；在严格只读流水线中可传 `--no-auto-compile` 禁止隐式重建。

> **Monorepo**：可在任意子目录直接运行。不传 `--repo` 时，Sker 自当前目录向上查找最近的 `.sker.yaml`（到 `.git` 边界停止），产物落盘于该活跃目录并继承祖先规则；子包可追加或收紧规则，但不得降级祖先 `BLOCK` 规则。显式 `--repo <path>` 始终优先。

---

## CI 门禁集成 (GitHub Action)

在项目 `.github/workflows/sker.yml` 中添加一行官方 Action 即可完成权威阻断与 PR 合规矩阵渲染：

```yaml
name: Sker Governance Gate

on:
  pull_request:
    branches: [main]

permissions:
  contents: read
  pull-requests: write   # 渲染 PR 幂等合规矩阵评论
  issues: write          # PR 评论 API 支持
  security-events: write # 上传 SARIF 报告到 GitHub Security

jobs:
  sker-check:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4
        with:
          fetch-depth: 0 # 拉取完整 Git 历史

      - name: Install Sker CLI（显式锁定版本）
        run: pip install sker-cli==0.3.0   # 或：npm install --save-dev @ai-timer/sker@0.3.0

      - name: Verify compiled bundle and projections（只读）
        run: sker compile --check

      - name: Run Sker CI Check
        uses: ai-timer/sker/action@v0.3.0
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
```

> `sker compile --check` 不写工作区：产物过期或 `AGENTS.md` / `SKILL.md` 投影漂移时退出码为 `1`；配置非法或 `min_version` 不满足时退出码为 `2`。

---

## 可选组件：Sker Ledger 遥测看板

**Sker Ledger 是可选的团队级度量与治理看板**，通过 GHCR 容器镜像 `ghcr.io/ai-timer/sker-ledger` 分发（推送 `v*` Tag 时由 CI 原生 linux/amd64 构建发布）。**仅使用 `sker` CLI 与 GitHub Action CI 门禁完全无需部署 Ledger 或 PostgreSQL**——本地检查、凭据审计与 CI 阻断均独立工作；遥测上报为 fail-open 异步设计，未配置 Ledger 时自动跳过。

需要团队级规则健康度看板时，无需克隆源码仓，直接下载公开编排文件一键拉起 PostgreSQL 16 + Ledger：

```bash
mkdir -p sker-ledger && cd sker-ledger
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.3.0/apps/sker-ledger/docker-compose.yml
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.3.0/apps/sker-ledger/.env.example
cp .env.example .env        # 编辑设置 LEDGER_BEARER_TOKEN
docker compose up -d        # 默认拉取公开镜像 ghcr.io/ai-timer/sker-ledger:v0.3.0
# 治理看板: http://localhost:8080/dashboard
```

> **提示**：Sker Ledger 依赖 PostgreSQL 16+，请勿在 Docker Desktop 中不传 `DATABASE_URL` 单独启动镜像。

详见 **[Ledger 遥测与治理](docs/zh-CN/ledger-and-telemetry.md)**。

---

## 开发者与源码构建

```bash
# 克隆仓库
git clone https://github.com/ai-timer/sker.git
cd sker

# 安装 Rust 编译产物
cargo install --path crates/sker-cli

# 运行全套本地测试
cargo test --workspace
```

详细参与规范请参阅 **[CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md)**。

---

## 许可证

本项目基于 [Apache License 2.0](LICENSE) 协议开源。
