**English** | [简体中文](zh-CN/ledger-and-telemetry.md)

# Sker Ledger Telemetry & Rule Health Governance

As rulebooks grow, stale or noisy rules can create alert fatigue. **Sker Ledger** is an optional, standalone telemetry and governance service (Axum + SQLx + PostgreSQL 16+) that tracks **Signal-to-Noise Ratio (SNR)** and rule lifecycle decay.

> **Optional Component**: Sker Ledger is **strictly optional**. Using `sker` CLI and the GitHub Action CI gate requires zero Ledger or PostgreSQL deployment—local checks, credential verification, and CI blocking work independently, and telemetry reporting is fail-open.

---

## 1. Privacy Guarantees

1. **Zero Source Code Leakage**: Telemetry payloads never include business source code, file contents, or author identities—only anonymous event IDs, RFC 3339 timestamps, bundle SHA-256 hashes, and rule hit counts.
2. **Fail-Open**: Unreachable Ledger endpoints never block local development or CI.

---

## 2. Deploying Sker Ledger

### Option 1: Docker Compose with Public GHCR Image (Recommended, No Repo Clone Needed)

`ghcr.io/ai-timer/sker-ledger` is published as a public prebuilt `linux/amd64` image on every `v*` release tag:

```bash
mkdir -p sker-ledger && cd sker-ledger
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.2.1/apps/sker-ledger/docker-compose.yml
curl -fsSLO https://raw.githubusercontent.com/ai-timer/sker/v0.2.1/apps/sker-ledger/.env.example

# 1. Configure environment variables
cp .env.example .env
# Edit .env and set a strong LEDGER_BEARER_TOKEN
: "${LEDGER_BEARER_TOKEN:?inject LEDGER_BEARER_TOKEN from a secret manager}"

# 2. Start PostgreSQL 16 and Ledger (defaults to v0.2.1; override via SKER_LEDGER_VERSION)
docker compose up -d

# 3. Verify readiness
curl -i http://localhost:8080/healthz
# HTTP/1.1 200 OK
# {"status":"ready","database":"connected"}
```

> **Important (Docker Desktop / Single-Container Run)**: Sker Ledger **requires PostgreSQL 16+**. Do not start `ghcr.io/ai-timer/sker-ledger` in Docker Desktop without `DATABASE_URL`. To run a single container against an external or host PostgreSQL 16+ instance, pass both `DATABASE_URL` (use `host.docker.internal` for host DB) and `LEDGER_BEARER_TOKEN`:
> ```bash
> docker run -d -p 8080:8080 \
>   -e DATABASE_URL=postgres://sker:sker@host.docker.internal:5432/sker_ledger \
>   -e LEDGER_BEARER_TOKEN=your-secret-token \
>   ghcr.io/ai-timer/sker-ledger:v0.2.1
> ```
>
> **Private Enterprise Registries**: Only if mirroring to an internal private registry, authenticate first with `docker login <registry>`.

#### Dashboard Access
Open **http://localhost:8080/dashboard** and unlock using `LEDGER_BEARER_TOKEN` (stored in browser `sessionStorage`).

---

### Option 2: External PostgreSQL 16+ Binary Run
```bash
export DATABASE_URL="postgres://user:password@pg-host:5432/sker_ledger"
: "${LEDGER_BEARER_TOKEN:?inject LEDGER_BEARER_TOKEN from a secret manager}"
export LISTEN_ADDR="0.0.0.0:8080"
sker-ledger
```
SQL migrations and materialized views are applied automatically on startup.

---

## 3. End-to-End Telemetry Configuration

### 3.1 CLI Environment Variables
```bash
export SKER_LEDGER_URL="https://ledger.internal.your-company.com"
export LEDGER_BEARER_TOKEN="$SKER_LEDGER_TOKEN"
```
Never store tokens in `.sker.yaml`, lockfiles, or logs.

### 3.2 GitHub Actions CI
```yaml
      - name: Run Sker Governance Gate
        uses: ai-timer/sker/action@v0.2.1
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          ledger-url: "https://ledger.internal.your-company.com/api/v1/events"
          ledger-token: ${{ secrets.SKER_LEDGER_TOKEN }}
```

---

## 4. Overview Metrics

| Metric | Meaning |
| :--- | :--- |
| `consult_citation_rate` | Share of `consult` queries matching relevant rules |
| `warning_precision` | Actionable hits / (acted + not-triggered/exempt) |
| `local_coverage` | Local `check` share vs CI gate catches |
| `merge_escape_rate` | Proportion of CI `BLOCK` escapes |
| `rework_cost_ratio` | Changed lines caught at CI / total changed lines |
| `declaration_mismatch_rate` | Credential mismatch or `escalate` events |
| `rule_age_distribution` | Rule distribution across `0-30d`, `31-90d`, `91-180d`, `180d+` |

---

## 5. Signal-to-Noise Ratio (SNR) & Lifecycle Governance

`GET /api/v1/rules/health` reports per-rule health:
- **`noisy`**: Weekly noise rate > 70% (`> 0.70`) — tighten AST matchers or `scope.paths`.
- **`suspected_dead`**: Zero triggers for > 180 days — candidate for archival.
- **`lifecycle_expiring` / `lifecycle_expired`**: Rules past `reviewBy` (`YYYY-MM-DD`) or `hotfix_expires_at`.

---

## 6. Human Sampling & Consistency Metrics

Ledger ingests human review samples via `POST /api/v1/human-samples` and computes `false_compliance_rate` and `cohens_kappa` at `GET /api/v1/metrics/human-sampling` (returning `no_data` / `null` when sample count is 0).

`sker governance sync` consumes rule health metrics to open or update idempotent candidate PRs without ever auto-merging.
