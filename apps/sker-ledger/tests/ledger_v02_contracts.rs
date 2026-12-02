use serde_json::json;

#[test]
fn event_contract_rejects_unknown_fields_and_non_allowlisted_values() {
    let mut event = json!({"event_id":"550e8400-e29b-41d4-a716-446655440000","occurred_at":"2026-11-18T00:00:00Z","event_type":"check","bundle_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"});
    assert!(sker_ledger::routes::validate_event(&event).is_ok());
    event["identity"] = json!("person@example.com");
    assert!(sker_ledger::routes::validate_event(&event).is_err());
}

#[test]
fn human_sample_contract_validates_required_fields_and_evidence() {
    let mut sample = json!({
        "sample_id": "550e8400-e29b-41d4-a716-446655440000",
        "reviewer": "maintainer-bob",
        "credential_blake3": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "rule_id": "sec-sql-injection",
        "claimed_state": "comply",
        "verdict": "agree",
        "reviewed_at": "2026-11-20T12:00:00Z"
    });
    assert!(sker_ledger::routes::validate_human_sample(&sample).is_ok());

    // Empty reviewer is rejected
    sample["reviewer"] = json!("");
    assert!(sker_ledger::routes::validate_human_sample(&sample).is_err());
    sample["reviewer"] = json!("maintainer-bob");

    // false_comply without evidence_ref is rejected
    sample["verdict"] = json!("false_comply");
    assert!(sker_ledger::routes::validate_human_sample(&sample).is_err());

    // false_comply with evidence_ref is accepted
    sample["evidence_ref"] = json!("apps/sker-ledger/src/db.rs#L50");
    assert!(sker_ledger::routes::validate_human_sample(&sample).is_ok());
}

#[test]
fn snr_uses_not_triggered_plus_override_and_strictly_exceeds_seventy_percent() {
    assert_eq!(sker_ledger::health::noise_rate(5, 2, 10), Some(0.7));
    assert!(!sker_ledger::health::noise_status(
        sker_ledger::health::noise_rate(5, 2, 10)
    ));
    assert!(sker_ledger::health::noise_status(
        sker_ledger::health::noise_rate(6, 2, 10)
    ));
}

#[test]
fn cohens_kappa_boundary_cases() {
    use sker_ledger::metrics::human_sampling::SampleConfusionCounts;

    // 1. Zero samples: strictly None (renders as null/no_data)
    let zero = SampleConfusionCounts::default();
    assert_eq!(zero.mismatch_rate(), None);
    assert_eq!(zero.cohens_kappa(), None);

    // 2. Perfect agreement: kappa = 1.0, mismatch_rate = 0.0
    let perfect = SampleConfusionCounts {
        comply_agree: 50,
        comply_false_comply: 0,
        not_trig_false_comply: 0,
        not_trig_agree: 50,
    };
    assert_eq!(perfect.mismatch_rate(), Some(0.0));
    assert!((perfect.cohens_kappa().unwrap() - 1.0).abs() < 1e-6);

    // 3. Complete disagreement: kappa = -1.0, mismatch_rate = 1.0
    let opposite = SampleConfusionCounts {
        comply_agree: 0,
        comply_false_comply: 50,
        not_trig_false_comply: 50,
        not_trig_agree: 0,
    };
    assert_eq!(opposite.mismatch_rate(), Some(1.0));
    assert!((opposite.cohens_kappa().unwrap() - (-1.0)).abs() < 1e-6);
}

#[tokio::test]
async fn postgres_migrations_and_queries_when_test_database_is_configured() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        return;
    };
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .unwrap();
    for migration in [
        include_str!("../migrations/0001_events.sql"),
        include_str!("../migrations/0002_metric_views.sql"),
        include_str!("../migrations/0003_human_samples.sql"),
        include_str!("../migrations/0004_human_sample_views.sql"),
        include_str!("../migrations/0005_expand_event_types.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&pool).await.unwrap();
    }
    sqlx::query("REFRESH MATERIALIZED VIEW ledger_daily_metrics")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("REFRESH MATERIALIZED VIEW CONCURRENTLY ledger_daily_metrics")
        .execute(&pool)
        .await
        .unwrap();
    let now = sqlx::types::chrono::Utc::now();
    let _: serde_json::Value = sqlx::query_scalar(include_str!("../queries/overview.sql"))
        .bind(now - std::time::Duration::from_secs(7 * 86400))
        .bind(now)
        .fetch_one(&pool)
        .await
        .unwrap();
    let _ = sqlx::query(include_str!("../queries/rule_health.sql"))
        .bind(7_i64)
        .fetch_all(&pool)
        .await
        .unwrap();
    let _ = sqlx::query_scalar::<_, serde_json::Value>(include_str!(
        "../queries/human_sampling_metrics.sql"
    ))
    .bind(now - std::time::Duration::from_secs(30 * 86400))
    .bind(now)
    .bind(None::<String>)
    .fetch_one(&pool)
    .await
    .unwrap();
}
