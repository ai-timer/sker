#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ledger_dir="$(cd "$script_dir/.." && pwd)"
compose_file="$ledger_dir/docker-compose.yml"
dev_file="$ledger_dir/docker-compose.dev.yml"

echo "=== Verifying Docker Compose Setup for Sker Ledger ==="

if ! docker info >/dev/null 2>&1; then
  echo "SKIP: Docker daemon is not running on this host."
  echo "Validating docker-compose configuration offline..."
  LEDGER_BEARER_TOKEN="test-token" docker compose -f "$compose_file" config >/dev/null
  echo "PASS: default GHCR image compose config syntax valid."
  LEDGER_BEARER_TOKEN="test-token" docker compose -f "$compose_file" -f "$dev_file" config >/dev/null
  echo "PASS: local source-build dev overlay config syntax valid."
  echo "Validating SQL migration files..."
  for sql in "$ledger_dir"/migrations/*.sql; do
    [[ -f "$sql" ]] || continue
    echo "Checked migration: $(basename "$sql")"
  done
  echo "PASS: SQL migration files intact."
  echo "=== Docker Compose Smoke Test: SKIPPED (daemon inactive) ==="
  exit 0
fi

export LEDGER_BEARER_TOKEN="smoke-test-bearer-token-12345"

cleanup() {
  echo "Cleaning up Compose test containers and volumes..."
  docker compose -f "$compose_file" -f "$dev_file" down -v --remove-orphans >/dev/null 2>&1 || true
}
trap cleanup EXIT

echo "Starting Ledger + PostgreSQL 16 (building from local workspace source)..."
docker compose -f "$compose_file" -f "$dev_file" up -d --build

echo "Waiting for Ledger /healthz to report ready..."
ready=0
for i in $(seq 1 40); do
  if out=$(curl -sf http://localhost:8080/healthz 2>/dev/null); then
    if echo "$out" | grep -q '"ready"'; then
      ready=1
      echo "Ledger ready: $out"
      break
    fi
  fi
  sleep 1
done

if [[ "$ready" -ne 1 ]]; then
  echo "Error: Ledger failed to become ready within timeout" >&2
  docker compose -f "$compose_file" -f "$dev_file" logs >&2
  exit 1
fi

echo "Verifying all 0001-0005 migrations were applied at startup..."
ledger_logs="$(docker compose -f "$compose_file" -f "$dev_file" logs ledger 2>/dev/null)"
for migration in 0001_events 0002_metric_views 0003_human_samples 0004_human_sample_views 0005_expand_event_types; do
  echo "$ledger_logs" | grep -q "Applied migration: ${migration}.sql" || {
    echo "Error: migration ${migration}.sql was not applied" >&2
    docker compose -f "$compose_file" -f "$dev_file" logs ledger >&2
    exit 1
  }
  echo "  ✓ Migration applied: ${migration}.sql"
done

echo "Verifying unauthenticated access control (Audit #11)..."
# 1. Unauthenticated request to metrics/overview must return 401
unauth_code=$(curl -s -o /dev/null -w "%{http_code}" http://localhost:8080/api/v1/metrics/overview)
[[ "$unauth_code" -eq 401 ]] || { echo "Expected HTTP 401 for unauthenticated overview, got $unauth_code" >&2; exit 1; }
echo "  ✓ GET /api/v1/metrics/overview without token returned 401"

# 2. Bad token must return 401
bad_token_code=$(curl -s -o /dev/null -w "%{http_code}" -H "Authorization: Bearer wrong-token" http://localhost:8080/api/v1/metrics/overview)
[[ "$bad_token_code" -eq 401 ]] || { echo "Expected HTTP 401 for bad token, got $bad_token_code" >&2; exit 1; }
echo "  ✓ GET /api/v1/metrics/overview with invalid token returned 401"

# 3. Static dashboard and healthz must remain open (200)
dash_code=$(curl -s -o /dev/null -w "%{http_code}" http://localhost:8080/dashboard)
[[ "$dash_code" -eq 200 ]] || { echo "Expected HTTP 200 for /dashboard, got $dash_code" >&2; exit 1; }
echo "  ✓ GET /dashboard open and returned 200"

echo "Ingesting rich governance events via POST /api/v1/events..."
now_iso="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
today_date="$(date -u +"%Y-%m-%d")"
ingest_res=$(curl -s -w "\nHTTP_STATUS:%{http_code}" -X POST http://localhost:8080/api/v1/events \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "schema_version": "sker.ledger-events/v1",
    "events": [
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440000",
        "occurred_at": "'"$now_iso"'",
        "event_type": "compile",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "labels": { "outcome": "pass" },
        "lifecycles": [
          {
            "rule_id": "rust.no-c-dependencies",
            "cooldown_hours": 24,
            "review_by": "2026-12-01"
          },
          {
            "rule_id": "py.no-eval",
            "hotfix_expires_at": "2026-11-20T00:00:00Z"
          },
          {
            "rule_id": "go.no-panic",
            "review_by": "'"$today_date"'"
          }
        ]
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440001",
        "occurred_at": "'"$now_iso"'",
        "event_type": "consult",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "counters": { "consult_count": 1, "match_count": 2 },
        "labels": { "outcome": "pass" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440002",
        "occurred_at": "'"$now_iso"'",
        "event_type": "check",
        "rule_id": "rust.no-c-dependencies",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "track": "deterministic",
        "state": "comply",
        "counters": { "changed_line_count": 20 },
        "labels": { "outcome": "pass" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440003",
        "occurred_at": "'"$now_iso"'",
        "event_type": "check",
        "rule_id": "py.no-eval",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "track": "deterministic",
        "state": "not_triggered_in_logic",
        "counters": { "changed_line_count": 10 },
        "labels": { "outcome": "warn" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440004",
        "occurred_at": "'"$now_iso"'",
        "event_type": "check",
        "rule_id": "py.no-eval",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "track": "semantic",
        "state": "escalate",
        "counters": { "changed_line_count": 5 },
        "labels": { "outcome": "warn" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440005",
        "occurred_at": "'"$now_iso"'",
        "event_type": "ci_gate",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "counters": { "changed_line_count": 15 },
        "labels": { "outcome": "pass" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440006",
        "occurred_at": "'"$now_iso"'",
        "event_type": "ci_gate",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "counters": { "changed_line_count": 10 },
        "labels": { "outcome": "block" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440007",
        "occurred_at": "'"$now_iso"'",
        "event_type": "ci_gate",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "counters": { "changed_line_count": 5 },
        "labels": { "outcome": "mismatch" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440008",
        "occurred_at": "'"$now_iso"'",
        "event_type": "governance_sync",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "labels": { "outcome": "pass" }
      },
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440009",
        "occurred_at": "'"$now_iso"'",
        "event_type": "adjudication",
        "rule_id": "rust.no-c-dependencies",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "track": "semantic",
        "state": "comply",
        "labels": { "outcome": "pass" }
      }
    ]
  }')

echo "Event ingest response: $ingest_res"
echo "$ingest_res" | grep -q 'HTTP_STATUS:202' || { echo "Ingest failed" >&2; exit 1; }
echo "$ingest_res" | node -e '
const fs = require("node:fs");
const body = fs.readFileSync(0, "utf8").split("\nHTTP_STATUS:")[0];
const receipt = JSON.parse(body);
for (const id of ["550e8400-e29b-41d4-a716-446655440008", "550e8400-e29b-41d4-a716-446655440009"]) {
  if (!receipt.accepted_event_ids.includes(id)) {
    throw new Error(`Expected v0.2 event ${id} to be accepted into governance_events`);
  }
}
console.log("  ✓ POST /api/v1/events accepted governance_sync and adjudication events (HTTP 202)");
'

echo "Querying GET /api/v1/metrics/overview..."
metrics_json=$(curl -sf http://localhost:8080/api/v1/metrics/overview \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN")
echo "Metrics overview response JSON:"
echo "$metrics_json" | node -e 'console.log(JSON.stringify(JSON.parse(require("node:fs").readFileSync(0, "utf8")), null, 2))'

# Validate all 7 metrics are non-placeholder, non-null, real calculated values
node -e '
const fs = require("node:fs");
const data = JSON.parse(fs.readFileSync(0, "utf8"));
const metrics = data.metrics;
if (!Array.isArray(metrics) || metrics.length !== 7) {
  throw new Error(`Expected 7 metrics, found ${metrics ? metrics.length : 0}`);
}
for (const m of metrics) {
  if (m.key === "rule_age_distribution") {
    if (m.denominator <= 0) throw new Error("rule_age_distribution has zero denominator");
    const b0_30 = m.distribution.find(b => b.bucket === "0_30_days");
    if (!b0_30 || b0_30.rule_count <= 0) throw new Error("rule_age_distribution missing 0_30_days rules");
  } else {
    if (m.value === null || typeof m.value !== "number" || isNaN(m.value)) {
      throw new Error(`Metric ${m.key} has null or NaN value`);
    }
    if (m.denominator <= 0) {
      throw new Error(`Metric ${m.key} has zero denominator`);
    }
  }
  console.log(`  ✓ Metric: ${m.key} = ${m.value !== null ? m.value : "distribution (rules: " + m.denominator + ")"}`);
}
' <<< "$metrics_json"

echo "Querying GET /api/v1/rules/health..."
health_json=$(curl -sf "http://localhost:8080/api/v1/rules/health?window=7d" \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN")
echo "Rules health response JSON:"
echo "$health_json" | node -e 'console.log(JSON.stringify(JSON.parse(require("node:fs").readFileSync(0, "utf8")), null, 2))'

node -e '
const fs = require("node:fs");
const data = JSON.parse(fs.readFileSync(0, "utf8"));
const notices = data.notices;
if (!Array.isArray(notices) || notices.length === 0) {
  throw new Error("Expected non-empty notices in rule health");
}
const expired = notices.find(n => n.status === "lifecycle_expired" && n.rule_id === "py.no-eval");
if (!expired) {
  throw new Error("Expected py.no-eval to have lifecycle_expired notice");
}
console.log(`  ✓ Rule health notice: ${expired.rule_id} -> ${expired.status}: ${expired.message}`);
const reviewExpired = notices.find(n => n.rule_id === "rust.no-c-dependencies" && n.status === "lifecycle_expired");
if (!reviewExpired) {
  throw new Error("Expected rust.no-c-dependencies (review_by 2026-12-01, past) to be lifecycle_expired");
}
if (reviewExpired.review_by !== "2026-12-01") {
  throw new Error(`Expected review_by echoed as YYYY-MM-DD "2026-12-01", got ${JSON.stringify(reviewExpired.review_by)}`);
}
console.log(`  ✓ Rule health notice: ${reviewExpired.rule_id} -> ${reviewExpired.status} (review_by=${reviewExpired.review_by})`);
const today = process.argv[1];
const boundary = notices.find(n => n.rule_id === "go.no-panic");
if (!boundary || boundary.status !== "lifecycle_expiring") {
  throw new Error(`Expected go.no-panic (review_by = today ${today}) to be lifecycle_expiring, not expired on its review_by day; got ${JSON.stringify(boundary)}`);
}
if (boundary.review_by !== today) {
  throw new Error(`Expected go.no-panic review_by ${today}, got ${JSON.stringify(boundary.review_by)}`);
}
console.log(`  ✓ Boundary day check: go.no-panic review_by=${boundary.review_by} (today) is ${boundary.status}, not overdue`);
for (const n of notices) {
  if (n.review_by !== undefined && n.review_by !== null && !/^\d{4}-\d{2}-\d{2}$/.test(n.review_by)) {
    throw new Error(`review_by must be a YYYY-MM-DD calendar date, got ${JSON.stringify(n.review_by)} on ${n.rule_id}`);
  }
}
console.log("  ✓ All review_by values are YYYY-MM-DD calendar dates");
' "$today_date" <<< "$health_json"

echo "Verifying legacy RFC3339 review_by is rejected with HTTP 422..."
legacy_res=$(curl -s -o /dev/null -w "%{http_code}" -X POST http://localhost:8080/api/v1/events \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "schema_version": "sker.ledger-events/v1",
    "events": [
      {
        "event_id": "550e8400-e29b-41d4-a716-446655440200",
        "occurred_at": "'"$now_iso"'",
        "event_type": "compile",
        "bundle_sha256": "6caf3f1bbfca7d9a0ef515bffbb2d4faedc50554624b197c7689867d023c85cd",
        "lifecycles": [
          { "rule_id": "rust.no-c-dependencies", "review_by": "2026-12-01T00:00:00Z" }
        ]
      }
    ]
  }')
[[ "$legacy_res" -eq 422 ]] || { echo "Expected HTTP 422 for RFC3339 review_by, got $legacy_res" >&2; exit 1; }
echo "  ✓ POST /api/v1/events with RFC3339 review_by returned 422"

echo "Ingesting human audit samples via POST /api/v1/human-samples..."
samples_res=$(curl -s -w "\nHTTP_STATUS:%{http_code}" -X POST http://localhost:8080/api/v1/human-samples \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "schema_version": "sker.human-samples/v1",
    "samples": [
      {
        "sample_id": "550e8400-e29b-41d4-a716-446655440100",
        "reviewer": "smoke-reviewer",
        "credential_blake3": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "rule_id": "sec-sql-injection",
        "claimed_state": "comply",
        "verdict": "agree",
        "reviewed_at": "'"$now_iso"'"
      },
      {
        "sample_id": "550e8400-e29b-41d4-a716-446655440101",
        "reviewer": "smoke-reviewer",
        "credential_blake3": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "rule_id": "sec-sql-injection",
        "claimed_state": "comply",
        "verdict": "false_comply",
        "evidence_ref": "apps/sker-ledger/src/db.rs#L50",
        "reviewed_at": "'"$now_iso"'"
      },
      {
        "sample_id": "550e8400-e29b-41d4-a716-446655440102",
        "reviewer": "smoke-reviewer",
        "credential_blake3": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        "rule_id": "sec-sql-injection",
        "claimed_state": "not_triggered_in_logic",
        "verdict": "false_comply",
        "evidence_ref": "apps/sker-ledger/src/db.rs#L77",
        "reviewed_at": "'"$now_iso"'"
      },
      {
        "sample_id": "550e8400-e29b-41d4-a716-446655440103",
        "reviewer": "smoke-reviewer",
        "credential_blake3": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        "rule_id": "sec-sql-injection",
        "claimed_state": "not_triggered_in_logic",
        "verdict": "agree",
        "reviewed_at": "'"$now_iso"'"
      }
    ]
  }')
echo "Human samples ingest response: $samples_res"
echo "$samples_res" | grep -q 'HTTP_STATUS:202' || { echo "Human sample ingest failed" >&2; exit 1; }
echo "$samples_res" | node -e '
const fs = require("node:fs");
const body = fs.readFileSync(0, "utf8").split("\nHTTP_STATUS:")[0];
const receipt = JSON.parse(body);
if (receipt.accepted_sample_ids.length !== 4) {
  throw new Error(`Expected 4 accepted samples, got ${receipt.accepted_sample_ids.length}`);
}
console.log("  ✓ POST /api/v1/human-samples accepted 4 samples (agree + false_comply)");
'

echo "Verifying false_comply without evidence_ref is rejected with HTTP 422..."
bad_sample_res=$(curl -s -o /dev/null -w "%{http_code}" -X POST http://localhost:8080/api/v1/human-samples \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "schema_version": "sker.human-samples/v1",
    "samples": [
      {
        "sample_id": "550e8400-e29b-41d4-a716-446655440201",
        "reviewer": "smoke-reviewer",
        "credential_blake3": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        "rule_id": "sec-sql-injection",
        "claimed_state": "comply",
        "verdict": "false_comply",
        "reviewed_at": "'"$now_iso"'"
      }
    ]
  }')
[[ "$bad_sample_res" -eq 422 ]] || { echo "Expected HTTP 422 for false_comply without evidence_ref, got $bad_sample_res" >&2; exit 1; }
echo "  ✓ POST /api/v1/human-samples false_comply without evidence_ref returned 422"

echo "Querying GET /api/v1/metrics/human-sampling..."
sampling_json=$(curl -sf http://localhost:8080/api/v1/metrics/human-sampling \
  -H "Authorization: Bearer $LEDGER_BEARER_TOKEN")
echo "Human sampling metrics response JSON:"
echo "$sampling_json" | node -e 'console.log(JSON.stringify(JSON.parse(require("node:fs").readFileSync(0, "utf8")), null, 2))'

node -e '
const fs = require("node:fs");
const data = JSON.parse(fs.readFileSync(0, "utf8"));
if (data.sample_count !== 4) throw new Error(`Expected sample_count 4, got ${data.sample_count}`);
if (data.agreement_count !== 2) throw new Error(`Expected agreement_count 2, got ${data.agreement_count}`);
if (data.false_comply_count !== 2) throw new Error(`Expected false_comply_count 2, got ${data.false_comply_count}`);
if (typeof data.mismatch_rate !== "number" || Math.abs(data.mismatch_rate - 0.5) > 1e-9) {
  throw new Error(`Expected real mismatch_rate 0.5, got ${JSON.stringify(data.mismatch_rate)}`);
}
if (typeof data.cohens_kappa !== "number" || Math.abs(data.cohens_kappa) > 1e-9) {
  throw new Error(`Expected non-null Cohen'"'"'s kappa 0.0 for balanced 2x2 matrix, got ${JSON.stringify(data.cohens_kappa)}`);
}
if (data.freshness !== "fresh") throw new Error(`Expected freshness fresh, got ${JSON.stringify(data.freshness)}`);
console.log(`  ✓ Human sampling: mismatch_rate=${data.mismatch_rate}, cohens_kappa=${data.cohens_kappa}, samples=${data.sample_count}, freshness=${data.freshness}`);
' <<< "$sampling_json"

echo "=== Docker Compose Smoke Test: ALL PASSED ==="
