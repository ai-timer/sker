use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sker_schema::{
    CalendarDate, ClaimedState, EventCounters, EventLabels, GovernanceEvent, GovernanceEventType,
    HashDigest, HealthStatus, HumanSample, HumanSampleVerdict, RuleId, RuleLifecycleSnapshot,
    RuleTrack, SemanticVerdictState, Timestamp, Uuid,
};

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

pub type ValidatedEvent = GovernanceEvent;
pub type ValidatedHumanSample = HumanSample;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventInput {
    event_id: Uuid,
    occurred_at: Timestamp,
    event_type: GovernanceEventType,
    #[serde(default)]
    rule_id: Option<RuleId>,
    bundle_sha256: HashDigest,
    #[serde(default)]
    track: Option<RuleTrack>,
    #[serde(default)]
    state: Option<SemanticVerdictState>,
    #[serde(default)]
    counters: Option<EventCounters>,
    #[serde(default)]
    labels: Option<EventLabels>,
    #[serde(default)]
    lifecycles: Option<Vec<RuleLifecycleSnapshot>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HumanSampleInput {
    sample_id: Uuid,
    reviewer: String,
    credential_blake3: HashDigest,
    rule_id: RuleId,
    claimed_state: ClaimedState,
    verdict: HumanSampleVerdict,
    #[serde(default)]
    evidence_ref: Option<String>,
    reviewed_at: Timestamp,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventBatch {
    schema_version: String,
    events: Vec<EventInput>,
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
        let validated = validate_event_input(event)?;
        let payload = serde_json::to_value(&validated).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serialization_failed",
                "validated event could not be serialized",
            )
        })?;
        let id = validated.event_id.as_str().to_owned();
        let result = sqlx::query(
            "INSERT INTO governance_events(event_id, occurred_at, event_type, rule_id, bundle_sha256, track, state, payload) \
             VALUES ($1::uuid, $2::timestamptz, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT(event_id) DO NOTHING"
        )
        .bind(&id)
        .bind(validated.occurred_at.to_string())
        .bind(validated.event_type.as_str())
        .bind(validated.rule_id.as_ref().map(RuleId::as_str))
        .bind(validated.bundle_sha256.as_str())
        .bind(validated.track.map(RuleTrack::as_str))
        .bind(validated.state.map(SemanticVerdictState::as_str))
        .bind(payload)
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

        for lifecycle in validated.lifecycles.as_deref().unwrap_or_default() {
            let rule_id = lifecycle.rule_id.as_str();
            let cooldown = lifecycle
                .cooldown_hours
                .and_then(|value| i32::try_from(value).ok());
            let hotfix_expires_at = lifecycle.hotfix_expires_at.map(Timestamp::to_chrono);
            let review_by = lifecycle.review_by.map(CalendarDate::to_utc_midnight);
            sqlx::query(
                "INSERT INTO rule_lifecycles(rule_id, activated_at, cooldown_hours, hotfix_expires_at, review_by) \
                 VALUES ($1, now(), $2, $3, $4) \
                 ON CONFLICT(rule_id) DO UPDATE SET \
                   cooldown_hours = EXCLUDED.cooldown_hours, \
                   hotfix_expires_at = EXCLUDED.hotfix_expires_at, \
                   review_by = COALESCE(EXCLUDED.review_by, rule_lifecycles.review_by), \
                   updated_at = now()"
            )
            .bind(rule_id)
            .bind(cooldown)
            .bind(hotfix_expires_at)
            .bind(review_by)
            .execute(&mut *tx)
            .await
            .map_err(|err| {
                eprintln!("ledger lifecycle upsert failed for rule_id={rule_id}: {err}");
                error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "unavailable",
                    "lifecycle upsert failed",
                )
            })?;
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
    samples: Vec<HumanSampleInput>,
}

#[derive(Debug, Serialize)]
struct HumanSampleReceiptResponse {
    status: &'static str,
    accepted_sample_ids: Vec<String>,
    duplicate_sample_ids: Vec<String>,
    superseded_sample_ids: Vec<String>,
}

pub fn validate_human_sample(
    sample: &Value,
) -> Result<ValidatedHumanSample, (StatusCode, Json<Value>)> {
    let input = serde_json::from_value(sample.clone()).map_err(|_| invalid_human_sample())?;
    validate_human_sample_input(input)
}

fn validate_human_sample_input(
    input: HumanSampleInput,
) -> Result<ValidatedHumanSample, (StatusCode, Json<Value>)> {
    let fail = invalid_human_sample;
    if input.reviewer.trim().is_empty() || input.reviewer.len() > 256 {
        return Err(fail());
    }
    if input.verdict == HumanSampleVerdict::FalseComply
        && input
            .evidence_ref
            .as_ref()
            .is_none_or(|evidence| evidence.trim().is_empty() || evidence.len() > 2000)
    {
        return Err(fail());
    }
    if input
        .evidence_ref
        .as_ref()
        .is_some_and(|evidence| evidence.len() > 2000)
    {
        return Err(fail());
    }
    Ok(ValidatedHumanSample {
        sample_id: input.sample_id,
        reviewer: input.reviewer,
        credential_blake3: input.credential_blake3,
        rule_id: input.rule_id,
        claimed_state: input.claimed_state,
        verdict: input.verdict,
        evidence_ref: input.evidence_ref,
        reviewed_at: input.reviewed_at,
    })
}

fn invalid_human_sample() -> (StatusCode, Json<Value>) {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_sample",
        "sample does not conform to human sample schema",
    )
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
        let validated = validate_human_sample_input(sample)?;

        let sample_id = validated.sample_id.as_str().to_owned();
        let reviewer = validated.reviewer;
        let credential_blake3 = validated.credential_blake3.as_str();
        let rule_id = validated.rule_id.as_str();
        let claimed_state = validated.claimed_state.as_str();
        let verdict = validated.verdict.as_str();
        let evidence_ref = validated.evidence_ref.as_deref();
        let reviewed_at = validated.reviewed_at.to_string();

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
        .bind(&reviewer)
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

pub fn validate_event(e: &Value) -> Result<ValidatedEvent, (StatusCode, Json<Value>)> {
    let input = serde_json::from_value(e.clone()).map_err(|_| invalid_event())?;
    validate_event_input(input)
}

fn validate_event_input(input: EventInput) -> Result<ValidatedEvent, (StatusCode, Json<Value>)> {
    let event = GovernanceEvent {
        event_id: input.event_id,
        occurred_at: input.occurred_at,
        event_type: input.event_type,
        rule_id: input.rule_id,
        bundle_sha256: input.bundle_sha256,
        track: input.track,
        state: input.state,
        counters: input.counters,
        labels: input.labels,
        lifecycles: input.lifecycles,
    };
    let payload = serde_json::to_value(&event).map_err(|_| invalid_event())?;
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
    if privacy(&payload) {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "privacy_violation",
            "event contains a prohibited source, secret, prompt, or personal identifier",
        ));
    }
    Ok(event)
}

fn invalid_event() -> (StatusCode, Json<Value>) {
    error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_event",
        "event does not conform to schema",
    )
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
    rule_id: Option<RuleId>,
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
    metrics_store::human_sampling_metrics(&state.pool, window, q.rule_id.as_ref())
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
    status: Option<Vec<HealthStatus>>,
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
    fn event_payload_preserves_only_the_typed_contract() {
        let event = json!({
            "event_id": "550e8400-e29b-41d4-a716-446655440000",
            "occurred_at": "2026-11-18T00:00:00Z",
            "event_type": "check",
            "rule_id": "rule.one",
            "bundle_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "track": "deterministic",
            "state": "comply",
            "counters": {"consult_count": 2, "match_count": 1, "duration_ms": 3.5},
            "labels": {"outcome": "pass", "language": "rust"},
            "lifecycles": [{"rule_id": "rule.one", "cooldown_hours": 24}]
        });
        let validated = validate_event(&event).unwrap();
        let payload = serde_json::to_value(validated).unwrap();
        assert_eq!(payload, event);
        assert!(payload.get("unexpected").is_none());
    }

    #[test]
    fn rejects_unknown_event_fields_at_top_and_nested_levels() {
        let base = json!({"event_id":"550e8400-e29b-41d4-a716-446655440000","occurred_at":"2026-11-18T00:00:00Z","event_type":"check","bundle_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"});
        let mut top_level = base.clone();
        top_level["unexpected"] = json!(true);
        assert!(validate_event(&top_level).is_err());

        let mut counters = base.clone();
        counters["counters"] = json!({"match_count": 1, "unexpected": true});
        assert!(validate_event(&counters).is_err());

        let mut labels = base.clone();
        labels["labels"] = json!({"outcome": "pass", "unexpected": true});
        assert!(validate_event(&labels).is_err());

        let mut lifecycles = base;
        lifecycles["lifecycles"] = json!([{"rule_id": "rule.one", "unexpected": true}]);
        assert!(validate_event(&lifecycles).is_err());
    }

    #[test]
    fn rejects_invalid_strong_domain_values() {
        let mut event = json!({"event_id":"550e8400-e29b-41d4-a716-446655440000","occurred_at":"2026-11-18T00:00:00Z","event_type":"check","bundle_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"});
        event["event_id"] = json!("not-a-uuid");
        assert!(validate_event(&event).is_err());
        event["event_id"] = json!("550e8400-e29b-41d4-a716-446655440000");
        event["bundle_sha256"] = json!("A".repeat(64));
        assert!(validate_event(&event).is_err());
        event["bundle_sha256"] = json!("a".repeat(64));
        event["event_type"] = json!("unknown");
        assert!(validate_event(&event).is_err());
        event["event_type"] = json!("human_sample");
        event["rule_id"] = json!("../rule");
        assert!(validate_event(&event).is_err());

        let mut sample = json!({
            "sample_id": "550e8400-e29b-41d4-a716-446655440001",
            "reviewer": "reviewer",
            "credential_blake3": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "rule_id": "sec-sql-inject",
            "claimed_state": "comply",
            "verdict": "agree",
            "reviewed_at": "2026-11-20T10:00:00Z"
        });
        sample["sample_id"] = json!("not-a-uuid");
        assert!(validate_human_sample(&sample).is_err());
        sample["sample_id"] = json!("550e8400-e29b-41d4-a716-446655440001");
        sample["credential_blake3"] = json!("not-a-digest");
        assert!(validate_human_sample(&sample).is_err());
        sample["credential_blake3"] = json!("a".repeat(64));
        sample["rule_id"] = json!("../rule");
        assert!(validate_human_sample(&sample).is_err());
        sample["rule_id"] = json!("sec-sql-inject");
        sample["unexpected"] = json!(true);
        assert!(validate_human_sample(&sample).is_err());
        sample.as_object_mut().unwrap().remove("unexpected");
        sample["verdict"] = json!("unknown");
        assert!(validate_human_sample(&sample).is_err());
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
