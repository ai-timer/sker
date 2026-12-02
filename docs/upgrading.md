**English** | [简体中文](zh-CN/upgrading.md)

# Upgrading Sker

This guide covers upgrading the `sker` CLI, upgrading the optional **Sker Ledger** container, and refreshing existing repositories after a release upgrade.

---

## 1. Upgrading the `sker` CLI

### Homebrew (macOS)
```bash
brew update
brew upgrade ai-timer/tap/sker
sker --version
```

### Shell Installer (macOS / Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.sh | sh
sker --version
```

### PowerShell Installer (Windows)
```powershell
irm https://github.com/ai-timer/sker/releases/download/v0.2.1/sker-installer.ps1 | iex
sker --version
```

### GitHub Actions
Update the `version` input or default action tag in your workflow if pinned, or use the `v0.2.1` release:
```yaml
- uses: ai-timer/sker/action@v0.2.1
```

---

## 2. Upgrading Sker Ledger (Optional)

Sker Ledger applies embedded SQL migrations automatically on startup against PostgreSQL 16+.

### Docker Compose
```bash
cd sker-ledger
# Ensure .env / SKER_LEDGER_VERSION points to v0.2.1 (or unset to use the compose default)
docker compose pull
docker compose up -d

# Verify health and schema readiness
curl -i http://localhost:8080/healthz
```

> **Note**: Never run `ghcr.io/ai-timer/sker-ledger` as a standalone container without `DATABASE_URL` and `LEDGER_BEARER_TOKEN`.

---

## 3. Existing Repository Upgrade Checklist

After upgrading the `sker` CLI, run the following in each repository:

1. **Rebuild `.sker/bundle.rkyv`**:
   ```bash
   sker compile
   ```
   *(Because `.sker/bundle.*` is gitignored, CI and local environments should always recompile after a CLI upgrade.)*
2. **Sync federated playbooks and refresh `.sker.lock`** (if using `extends` in `.sker.yaml`):
   ```bash
   sker sync
   sker compile --update-lock
   ```
3. **Verify environment and rules**:
   ```bash
   sker doctor
   sker check
   ```
4. **Refresh agent projections** (optional, if upgrading guidance/skills):
   ```bash
   sker agent list
   ```
