use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AppState, health, metrics, metrics_store};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/events", post(ingest_events))
        .route("/api/v1/human-samples", post(ingest_human_samples))
        .route(
            "/api/v1/metrics/human-sampling",
            get(metrics_human_sampling),
        )
        .route("/api/v1/metrics/overview", get(metrics_overview))
        .route("/api/v1/rules/health", get(rules_health))
}

pub async fn dashboard() -> Html<&'static str> {
    Html(include_str!("dashboard.html"))
}

fn authorized(headers: &HeaderMap, state: &AppState) -> bool {
    let Some(ref expected) = state.bearer_token else {
        return false;
    };
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| h.strip_prefix("Bearer ").map(str::trim) == Some(expected.trim()))
}

fn error(status: StatusCode, code: &str, message: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"code": code, "message": message})))
}

async fn healthz(State(state): State<AppState>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
        .is_err()
    {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "database is unavailable",
        ));
    }
    Ok(Json(json!({"status": "ready", "database": "connected"})))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventBatch {
    schema_version: String,
    events: Vec<Value>,
}

#[derive(Debug, Serialize)]
struct Receipt {
    status: &'static str,
    accepted_event_ids: Vec<String>,
    duplicate_event_ids: Vec<String>,
}

async fn ingest_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(batch): Json<EventBatch>,
) -> Result<(StatusCode, Json<Receipt>), (StatusCode, Json<Value>)> {
    if !authorized(&headers, &state) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        ));
    }
    if batch.schema_version != "sker.ledger-events/v1"
        || batch.events.is_empty()
        || batch.events.len() > 500
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_batch",
            "schema_version must be sker.ledger-events/v1 and events must contain 1..=500 items",
        ));
    }
    let mut accepted = Vec::new();
    let mut duplicates = Vec::new();
    let mut tx = state.pool.begin().await.map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "database is unavailable",
        )
    })?;
    for event in batch.events {
        validate_event(&event)?;
        let id = event["event_id"].as_str().unwrap().to_owned();
        let result = sqlx::query(
            "INSERT INTO governance_events(event_id, occurred_at, event_type, rule_id, bundle_sha256, track, state, payload) \
             VALUES ($1::uuid, $2::timestamptz, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT(event_id) DO NOTHING"
        )
        .bind(&id)
        .bind(event["occurred_at"].as_str().unwrap())
        .bind(event["event_type"].as_str().unwrap())
        .bind(event.get("rule_id").and_then(Value::as_str))
        .bind(event["bundle_sha256"].as_str().unwrap())
        .bind(event.get("track").and_then(Value::as_str))
        .bind(event.get("state").and_then(Value::as_str))
        .bind(&event)
        .execute(&mut *tx)
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "event insert failed",
            )
        })?;
        if result.rows_affected() == 1 {
            accepted.push(id)
        } else {
            duplicates.push(id)
        }

        if let Some(lifecycles) = event.get("lifecycles").and_then(Value::as_array) {
            for lc in lifecycles {
                if let Some(rule_id) = lc.get("rule_id").and_then(Value::as_str) {
                    let cooldown = lc
                        .get("cooldown_hours")
                        .and_then(Value::as_i64)
                        .map(|v| v as i32);
                    let hotfix_exp = lc.get("hotfix_expires_at").and_then(Value::as_str);
                    let review_by = lc.get("review_by").and_then(Value::as_str);
                    let _ = sqlx::query(
                        "INSERT INTO rule_lifecycles(rule_id, cooldown_hours, hotfix_expires_at, review_by) \
                         VALUES ($1, $2, $3::timestamptz, $4::timestamptz) \
                         ON CONFLICT(rule_id) DO UPDATE SET \
                           cooldown_hours = EXCLUDED.cooldown_hours, \
                           hotfix_expires_at = EXCLUDED.hotfix_expires_at, \
                           review_by = COALESCE(EXCLUDED.review_by, rule_lifecycles.review_by), \
                           updated_at = now()"
                    )
                    .bind(rule_id)
                    .bind(cooldown)
                    .bind(hotfix_exp)
                    .bind(review_by)
                    .execute(&mut *tx)
                    .await;
                }
            }
        }
    }
    tx.commit().await.map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "commit failed",
        )
    })?;
    Ok((
        StatusCode::ACCEPTED,
        Json(Receipt {
            status: "accepted",
            accepted_event_ids: accepted,
            duplicate_event_ids: duplicates,
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanSampleBatch {
    schema_version: String,
    samples: Vec<Value>,
}

#[derive(Debug, Serialize)]
struct HumanSampleReceiptResponse {
    status: &'static str,
    accepted_sample_ids: Vec<String>,
    duplicate_sample_ids: Vec<String>,
    superseded_sample_ids: Vec<String>,
}

pub fn validate_human_sample(sample: &Value) -> Result<(), (StatusCode, Json<Value>)> {
    let fail = || {
        error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_sample",
            "sample does not conform to human sample schema",
        )
    };
    let o = sample.as_object().ok_or_else(fail)?;

    // sample_id: uuid
    let sample_id = o
        .get("sample_id")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if uuid_valid(sample_id).is_none() {
        return Err(fail());
    }

    // reviewer: 1..=256
    let reviewer = o.get("reviewer").and_then(Value::as_str).ok_or_else(fail)?;
    if reviewer.trim().is_empty() || reviewer.len() > 256 {
        return Err(fail());
    }

    // credential_blake3: 64 hex lowercase
    let cred = o
        .get("credential_blake3")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if cred.len() != 64
        || !cred
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(fail());
    }

    // rule_id: 1..=128
    let rule_id = o.get("rule_id").and_then(Value::as_str).ok_or_else(fail)?;
    if rule_id.trim().is_empty() || rule_id.len() > 128 {
        return Err(fail());
    }

    // claimed_state: comply | not_triggered_in_logic
    let claimed_state = o
        .get("claimed_state")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if !["comply", "not_triggered_in_logic"].contains(&claimed_state) {
        return Err(fail());
    }

    // verdict: agree | false_comply
    let verdict = o.get("verdict").and_then(Value::as_str).ok_or_else(fail)?;
    if !["agree", "false_comply"].contains(&verdict) {
        return Err(fail());
    }

    // evidence_ref: required when verdict == false_comply, minLength 1, maxLength 2000
    if verdict == "false_comply" {
        let ev = o
            .get("evidence_ref")
            .and_then(Value::as_str)
            .ok_or_else(fail)?;
        if ev.trim().is_empty() || ev.len() > 2000 {
            return Err(fail());
        }
    }

    // reviewed_at: rfc3339
    let reviewed_at = o
        .get("reviewed_at")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if sqlx::types::chrono::DateTime::parse_from_rfc3339(reviewed_at).is_err() {
        return Err(fail());
    }

    Ok(())
}

async fn ingest_human_samples(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(batch): Json<HumanSampleBatch>,
) -> Result<(StatusCode, Json<HumanSampleReceiptResponse>), (StatusCode, Json<Value>)> {
    if !authorized(&headers, &state) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        ));
    }
    if batch.schema_version != "sker.human-samples/v1"
        || batch.samples.is_empty()
        || batch.samples.len() > 200
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_batch",
            "schema_version must be sker.human-samples/v1 and samples must contain 1..=200 items",
        ));
    }

    let mut accepted = Vec::new();
    let mut duplicates = Vec::new();
    let mut superseded = Vec::new();

    let mut tx = state.pool.begin().await.map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "database is unavailable",
        )
    })?;

    for sample in batch.samples {
        validate_human_sample(&sample)?;

        let sample_id = sample["sample_id"].as_str().unwrap().to_owned();
        let reviewer = sample["reviewer"].as_str().unwrap();
        let credential_blake3 = sample["credential_blake3"].as_str().unwrap();
        let rule_id = sample["rule_id"].as_str().unwrap();
        let claimed_state = sample["claimed_state"].as_str().unwrap();
        let verdict = sample["verdict"].as_str().unwrap();
        let evidence_ref = sample.get("evidence_ref").and_then(Value::as_str);
        let reviewed_at = sample["reviewed_at"].as_str().unwrap();

        // Check if sample_id already exists (idempotency check)
        let existing_id: Option<String> = sqlx::query_scalar(
            "SELECT sample_id::text FROM human_samples WHERE sample_id = $1::uuid",
        )
        .bind(&sample_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "database error checking sample_id",
            )
        })?;

        if existing_id.is_some() {
            duplicates.push(sample_id);
            continue;
        }

        // Check if there are previous samples for the same triple (credential_blake3, rule_id, reviewer)
        let prior_samples: Vec<String> = sqlx::query_scalar(
            "SELECT sample_id::text FROM human_samples \
             WHERE credential_blake3 = $1 AND rule_id = $2 AND reviewer = $3",
        )
        .bind(credential_blake3)
        .bind(rule_id)
        .bind(reviewer)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "database error querying prior samples",
            )
        })?;

        if !prior_samples.is_empty() {
            for prev_id in prior_samples {
                if !superseded.contains(&prev_id) {
                    superseded.push(prev_id);
                }
            }
        }

        sqlx::query(
            "INSERT INTO human_samples (sample_id, reviewer, credential_blake3, rule_id, claimed_state, verdict, evidence_ref, reviewed_at) \
             VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8::timestamptz)"
        )
        .bind(&sample_id)
        .bind(reviewer)
        .bind(credential_blake3)
        .bind(rule_id)
        .bind(claimed_state)
        .bind(verdict)
        .bind(evidence_ref)
        .bind(reviewed_at)
        .execute(&mut *tx)
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "failed to insert human sample",
            )
        })?;

        accepted.push(sample_id);
    }

    tx.commit().await.map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "commit failed",
        )
    })?;

    Ok((
        StatusCode::ACCEPTED,
        Json(HumanSampleReceiptResponse {
            status: "accepted",
            accepted_sample_ids: accepted,
            duplicate_sample_ids: duplicates,
            superseded_sample_ids: superseded,
        }),
    ))
}

fn uuid_valid(s: &str) -> Option<()> {
    if s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    {
        Some(())
    } else {
        None
    }
}

pub fn validate_event(e: &Value) -> Result<(), (StatusCode, Json<Value>)> {
    let fail = || {
        error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_event",
            "event does not conform to schema",
        )
    };
    let o = e.as_object().ok_or_else(fail)?;
    let id = o.get("event_id").and_then(Value::as_str).ok_or_else(fail)?;
    if uuid_valid(id).is_none() {
        return Err(fail());
    }
    let at = o
        .get("occurred_at")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if sqlx::types::chrono::DateTime::parse_from_rfc3339(at).is_err() {
        return Err(fail());
    }
    if ![
        "consult",
        "search",
        "check",
        "attest",
        "proposal",
        "ci_gate",
        "replay",
        "compile",
        "human_sample",
        "governance_sync",
        "adjudication",
    ]
    .contains(
        &o.get("event_type")
            .and_then(Value::as_str)
            .ok_or_else(fail)?,
    ) {
        return Err(fail());
    }
    let hash = o
        .get("bundle_sha256")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(fail());
    }
    if let Some(r) = o.get("rule_id")
        && !r.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128)
    {
        return Err(fail());
    }
    if let Some(s) = o.get("state")
        && !["comply", "not_triggered_in_logic", "exempt", "escalate"]
            .contains(&s.as_str().unwrap_or(""))
    {
        return Err(fail());
    }
    // Free text and identity-bearing keys are rejected at every nested level.
    fn privacy(v: &Value) -> bool {
        match v {
            Value::Object(m) => m.iter().any(|(k, v)| {
                [
                    "source",
                    "source_code",
                    "prompt",
                    "secret",
                    "email",
                    "user_id",
                    "identity",
                ]
                .contains(&k.as_str())
                    || privacy(v)
            }),
            Value::Array(a) => a.iter().any(privacy),
            Value::String(s) => s.contains("-----BEGIN ") || s.contains("@"),
            _ => false,
        }
    }
    if privacy(e) {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "privacy_violation",
            "event contains a prohibited source, secret, prompt, or personal identifier",
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct WindowQuery {
    window: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct HumanSamplingQuery {
    window: Option<String>,
    from: Option<String>,
    to: Option<String>,
    rule_id: Option<String>,
}

async fn metrics_human_sampling(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HumanSamplingQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !authorized(&headers, &state) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        ));
    }
    let window = metrics::parse_window(q.window.as_deref(), q.from.as_deref(), q.to.as_deref())
        .map_err(|m| error(StatusCode::BAD_REQUEST, "invalid_window", m))?;
    metrics_store::human_sampling_metrics(&state.pool, window, q.rule_id.as_deref())
        .await
        .map(Json)
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "human sampling metrics unavailable",
            )
        })
}

async fn metrics_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !authorized(&headers, &state) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        ));
    }
    let window = metrics::parse_window(q.window.as_deref(), q.from.as_deref(), q.to.as_deref())
        .map_err(|m| error(StatusCode::BAD_REQUEST, "invalid_window", m))?;
    metrics_store::overview(&state.pool, window)
        .await
        .map(Json)
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "metrics unavailable",
            )
        })
}

#[derive(Debug, Deserialize)]
pub struct HealthQuery {
    window: Option<String>,
    status: Option<Vec<String>>,
}

async fn rules_health(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !authorized(&headers, &state) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        ));
    }
    let window = health::parse_window(q.window.as_deref()).ok_or_else(|| {
        error(
            StatusCode::BAD_REQUEST,
            "invalid_window",
            "window must be 7d, 30d, or 90d",
        )
    })?;
    if let Some(ref statuses) = q.status
        && statuses.iter().any(|s| {
            ![
                "suspected_dead",
                "noisy",
                "lifecycle_expiring",
                "lifecycle_expired",
            ]
            .contains(&s.as_str())
        })
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "invalid_status",
            "unknown health status",
        ));
    }
    metrics_store::rule_health(&state.pool, window, q.status)
        .await
        .map(Json)
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "rule health unavailable",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_event_contract_and_rejects_privacy_fields() {
        let good = json!({"event_id":"550e8400-e29b-41d4-a716-446655440000","occurred_at":"2026-11-18T00:00:00Z","event_type":"check","bundle_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"});
        assert!(validate_event(&good).is_ok());
        let bad = json!({"event_id":"550e8400-e29b-41d4-a716-446655440000","occurred_at":"2026-11-18T00:00:00Z","event_type":"check","bundle_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","prompt":"hello"});
        assert!(validate_event(&bad).is_err());
    }

    #[test]
    fn validates_human_sample_schema() {
        let sample_agree = json!({
            "sample_id": "550e8400-e29b-41d4-a716-446655440001",
            "reviewer": "alice@github",
            "credential_blake3": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "rule_id": "sec-sql-inject",
            "claimed_state": "comply",
            "verdict": "agree",
            "reviewed_at": "2026-11-20T10:00:00Z"
        });
        assert!(validate_human_sample(&sample_agree).is_ok());

        // Missing reviewer
        let mut missing_reviewer = sample_agree.clone();
        missing_reviewer["reviewer"] = json!("");
        assert!(validate_human_sample(&missing_reviewer).is_err());

        // False comply requires evidence_ref
        let mut false_comply_no_evidence = sample_agree.clone();
        false_comply_no_evidence["verdict"] = json!("false_comply");
        assert!(validate_human_sample(&false_comply_no_evidence).is_err());

        let mut false_comply_with_evidence = false_comply_no_evidence.clone();
        false_comply_with_evidence["evidence_ref"] = json!("src/db.rs#L42");
        assert!(validate_human_sample(&false_comply_with_evidence).is_ok());
    }

    #[tokio::test]
    async fn health_route_router_builds_without_database() {
        let app = router();
        let _ = app;
    }
}
