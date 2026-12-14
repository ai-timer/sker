**English** | [简体中文](zh-CN/upgrading.md)

# Upgrading Sker

This guide covers upgrading the `sker` CLI, upgrading the optional **Sker Ledger** container, and refreshing existing repositories after a release upgrade.

---

## 1. Upgrading the `sker` CLI

### npm (Node.js / TypeScript)
```bash
npm install --save-dev @ai-timer/sker@0.3.0
npx --no-install sker --version
```
The main package and all five platform packages must be on the same version; npm resolves them together through `optionalDependencies`.

### PyPI (Python & polyglot)
```bash
pip install --upgrade sker-cli==0.3.0
uvx --from sker-cli sker --version
```

### cargo-binstall (Rust)
```bash
cargo binstall --git https://github.com/ai-timer/sker sker
```

### mise (pinned per repository)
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

### Shell Installer (macOS / Linux)
```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.sh | sh
sker --version
```

### PowerShell Installer (Windows)
```powershell
irm https://github.com/ai-timer/sker/releases/download/v0.3.0/sker-installer.ps1 | iex
sker --version
```

### GitHub Actions
Update the action tag in your workflow if pinned, or use the `v0.3.0` release:
```yaml
- uses: ai-timer/sker/action@v0.3.0
```

> **Upgrading from v0.2.x**: a headerless or version-mismatched `.sker/bundle.rkyv` is rebuilt automatically on the next `check` / `consult` / `search` / `hook` / `mcp` — no `corrupt bundle archive` error and no manual cleanup. Under `--no-auto-compile` the command instead fails with exit code `2` and tells you to run `sker compile`.

---

## 2. Upgrading Sker Ledger (Optional)

Sker Ledger applies embedded SQL migrations automatically on startup against PostgreSQL 16+.

### Docker Compose
```bash
cd sker-ledger
# Ensure .env / SKER_LEDGER_VERSION points to v0.3.0 (or unset to use the compose default)
docker compose pull
docker compose up -d

# Verify health and schema readiness
curl -i http://localhost:8080/healthz
```

> **Note**: Never run `ghcr.io/ai-timer/sker-ledger` as a standalone container without `DATABASE_URL` and `LEDGER_BEARER_TOKEN`.

---

## 3. Existing Repository Upgrade Checklist

After upgrading the `sker` CLI, run the following in each repository:

1. **Rebuild `.sker/bundle.rkyv`** (optional — Auto-Compile does it for you):
   ```bash
   sker compile
   ```
   *(Because `.sker/bundle.*` is gitignored, a fresh clone or an upgrade rebuilds the bundle automatically on the next core command. Run `sker compile` explicitly when you also want the `AGENTS.md` / `SKILL.md` projections refreshed — Auto-Compile never writes them.)*
2. **Verify freshness and projection drift** (read-only, safe in CI):
   ```bash
   sker compile --check
   ```
3. **Declare the minimum version** so outdated binaries fail fast:
   ```yaml
   # .sker.yaml
   min_version: "0.3.0"
   ```
   *(or commit a `.sker-version` file; when both exist, the stricter version wins with a warning.)*
4. **Sync federated playbooks and refresh `.sker.lock`** (if using `extends` in `.sker.yaml`):
   ```bash
   sker sync
   sker compile --update-lock
   ```
5. **Verify environment and rules**:
   ```bash
   sker doctor
   sker check
   ```
6. **Refresh agent projections and the portable wrapper** (optional):
   ```bash
   sker agent list
   sker init --wrapper     # regenerates .sker/bin/skerw and .sker/bin/skerw.cmd
   ```
7. **Re-run from a subdirectory** if you use a Monorepo — discovery, active root, and inherited rules need no `--repo` argument:
   ```bash
   cd apps/web && sker check
   ```
