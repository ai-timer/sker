[English](../upgrading.md) | **简体中文**

# Sker 升级指南 (Upgrading)

本指南说明如何升级 `sker` CLI、升级可选的 **Sker Ledger** 容器以及升级后刷新已有业务仓库。

---

## 1. 升级 `sker` CLI

### npm（Node.js / TypeScript 项目）
```bash
npm install --save-dev @ai-timer/sker@0.3.0
npx --no-install sker --version
```
主包与五个平台子包必须保持同一版本，npm 会通过 `optionalDependencies` 一并解析。

### PyPI（Python 与多语言项目）
```bash
pip install --upgrade sker-cli==0.3.0
uvx --from sker-cli sker --version
```

### cargo-binstall（Rust 项目）
```bash
cargo binstall --git https://github.com/ai-timer/sker sker
```

### mise（按仓库锁定版本）
```toml
# .mise.toml
[tools]
"ubi:ai-timer/sker" = "0.3.0"
```
```bash
mise install
sker --version
```

### Homebrew (macOS)
```bash
brew update
brew upgrade ai-timer/tap/sker
sker --version
```

### Shell 一键安装器 (macOS / Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
sker --version
```

### PowerShell 安装器 (Windows)
```powershell
irm https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.ps1 | iex
sker --version
```

### GitHub Actions
在工作流中更新对应的 Action Tag 至 `v0.3.0`：
```yaml
- uses: ai-timer/sker/action@v0.3.0
```

> **从 v0.2.x 升级**：缺失魔数头或版本不匹配的 `.sker/bundle.rkyv` 会在下一次 `check` / `consult` / `search` / `hook` / `mcp` 时自动安全重建——不再报 `corrupt bundle archive`，也无需手动清理。若传了 `--no-auto-compile`，命令则以退出码 `2` 失败并提示先执行 `sker compile`。

---

## 2. 升级 Sker Ledger（可选组件）

Sker Ledger 启动时会自动对 PostgreSQL 16+ 执行内置 SQL 迁移。

### Docker Compose
```bash
cd sker-ledger
# 确认 .env 中 SKER_LEDGER_VERSION 为 v0.3.0（或留空使用 compose 默认值）
docker compose pull
docker compose up -d

# 验证健康状态与数据库迁移完成
curl -i http://localhost:8080/healthz
```

> **注意**：请勿在不传 `DATABASE_URL` 与 `LEDGER_BEARER_TOKEN` 的情况下单独启动 `ghcr.io/ai-timer/sker-ledger` 容器。

---

## 3. 已有项目升级检查清单

升级 `sker` CLI 后，请在业务仓库中依次执行：

1. **重建 `.sker/bundle.rkyv`**（可选——Auto-Compile 会自动完成）：
   ```bash
   sker compile
   ```
   *（由于 `.sker/bundle.*` 已被 `.gitignore` 忽略，全新克隆或升级后的下一次核心命令会自动重建产物；需要同时刷新 `AGENTS.md` / `SKILL.md` 投影时请显式执行 `sker compile`——Auto-Compile 绝不写入投影。）*
2. **只读校验产物新鲜度与投影漂移**（可安全用于 CI）：
   ```bash
   sker compile --check
   ```
3. **声明最低版本要求**，让过旧二进制快速失败：
   ```yaml
   # .sker.yaml
   min_version: "0.3.0"
   ```
   *（或提交 `.sker-version` 文件；两者同时存在且冲突时取更严格版本并提示来源。）*
4. **同步联邦规约并刷新 `.sker.lock`**（若 `.sker.yaml` 配置了 `extends`）：
   ```bash
   sker sync
   sker compile --update-lock
   ```
5. **校验环境与规则**：
   ```bash
   sker doctor
   sker check
   ```
6. **刷新 Agent 投影与便携 Wrapper**（可选）：
   ```bash
   sker agent list
   sker init --wrapper     # 重新生成 .sker/bin/skerw 与 .sker/bin/skerw.cmd
   ```
7. **Monorepo 子目录回归**：向上发现、活跃工作区与祖先继承均无需 `--repo`：
   ```bash
   cd apps/web && sker check
   ```
