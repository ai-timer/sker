[English](../upgrading.md) | **简体中文**

# Sker 升级指南 (Upgrading)

本指南说明如何升级 `sker` CLI、升级可选的 **Sker Ledger** 容器以及升级后刷新已有业务仓库。

---

## 1. 升级 `sker` CLI

### Homebrew (macOS)
```bash
brew update
brew upgrade ai-timer/tap/sker
sker --version
```

### Shell 一键安装器 (macOS / Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.sh | sh
sker --version
```

### PowerShell 安装器 (Windows)
```powershell
irm https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.ps1 | iex
sker --version
```

### GitHub Actions
在工作流中更新对应的 Action Tag 至 `v0.2.1`：
```yaml
- uses: ai-timer/sker/action@v0.2.1
```

---

## 2. 升级 Sker Ledger（可选组件）

Sker Ledger 启动时会自动对 PostgreSQL 16+ 执行内置 SQL 迁移。

### Docker Compose
```bash
cd sker-ledger
# 确认 .env 中 SKER_LEDGER_VERSION 为 v0.2.1（或留空使用 compose 默认值）
docker compose pull
docker compose up -d

# 验证健康状态与数据库迁移完成
curl -i http://localhost:8080/healthz
```

> **注意**：请勿在不传 `DATABASE_URL` 与 `LEDGER_BEARER_TOKEN` 的情况下单独启动 `ghcr.io/ai-timer/sker-ledger` 容器。

---

## 3. 已有项目升级检查清单

升级 `sker` CLI 后，请在业务仓库中依次执行：

1. **重建 `.sker/bundle.rkyv`**：
   ```bash
   sker compile
   ```
   *（由于 `.sker/bundle.*` 已被 `.gitignore` 忽略，升级 CLI 后务必重新编译规则包。）*
2. **同步联邦规约并刷新 `.sker.lock`**（若 `.sker.yaml` 配置了 `extends`）：
   ```bash
   sker sync
   sker compile --update-lock
   ```
3. **校验环境与规则**：
   ```bash
   sker doctor
   sker check
   ```
4. **检查 Agent 集成状态**（可选）：
   ```bash
   sker agent list
   ```
