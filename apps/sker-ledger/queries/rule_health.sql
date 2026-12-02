WITH w1 AS (
  SELECT rule_id,
         count(*)::bigint AS samples_w1,
         count(*) FILTER (WHERE state IN ('not_triggered_in_logic','exempt'))::float8 AS noise_w1
  FROM governance_events
  WHERE occurred_at >= now() - ($1 * interval '1 day')
    AND rule_id IS NOT NULL
  GROUP BY rule_id
),
w2 AS (
  SELECT rule_id,
         count(*)::bigint AS samples_w2,
         count(*) FILTER (WHERE state IN ('not_triggered_in_logic','exempt'))::float8 AS noise_w2
  FROM governance_events
  WHERE occurred_at >= now() - (2 * $1 * interval '1 day')
    AND occurred_at < now() - ($1 * interval '1 day')
    AND rule_id IS NOT NULL
  GROUP BY rule_id
),
hits AS (
  SELECT rule_id,
         max(occurred_at) AS last_hit
  FROM governance_events
  WHERE rule_id IS NOT NULL
  GROUP BY rule_id
),
all_rules AS (
  SELECT rule_id, activated_at, cooldown_hours, hotfix_expires_at, review_by FROM rule_lifecycles
  UNION
  SELECT DISTINCT rule_id, NULL::timestamptz, NULL::integer, NULL::timestamptz, NULL::timestamptz FROM governance_events WHERE rule_id IS NOT NULL
),
rule_stats AS (
  SELECT
    a.rule_id,
    a.activated_at,
    a.cooldown_hours,
    a.hotfix_expires_at,
    a.review_by,
    h.last_hit,
    COALESCE(w1.samples_w1, 0)::bigint AS w1_samples,
    CASE WHEN COALESCE(w1.samples_w1, 0) = 0 THEN NULL ELSE w1.noise_w1 / w1.samples_w1 END AS w1_noise_rate,
    COALESCE(w2.samples_w2, 0)::bigint AS w2_samples,
    CASE WHEN COALESCE(w2.samples_w2, 0) = 0 THEN NULL ELSE w2.noise_w2 / w2.samples_w2 END AS w2_noise_rate,
    CASE
      WHEN h.last_hit IS NOT NULL THEN (EXTRACT(EPOCH FROM (now() - h.last_hit)) / 86400)::integer
      ELSE NULL
    END AS days_since_last_hit,
    CASE
      WHEN COALESCE(w1.samples_w1, 0) > 0 AND (w1.noise_w1 / w1.samples_w1) > 0.70
       AND COALESCE(w2.samples_w2, 0) > 0 AND (w2.noise_w2 / w2.samples_w2) > 0.70 THEN 2
      WHEN COALESCE(w1.samples_w1, 0) > 0 AND (w1.noise_w1 / w1.samples_w1) > 0.70 THEN 1
      ELSE 0
    END AS consecutive_noisy_windows
  FROM all_rules a
  LEFT JOIN hits h USING (rule_id)
  LEFT JOIN w1 USING (rule_id)
  LEFT JOIN w2 USING (rule_id)
),
notices AS (
  -- 1. suspected_dead: No rule hit for 180 days (or never hit), but ONLY for rules active >= 180 days
  SELECT
    s.rule_id,
    'suspected_dead'::text AS status,
    s.w1_samples AS sample_count,
    s.w1_noise_rate AS noise_rate,
    s.last_hit AS last_hit_at,
    NULL::timestamptz AS expires_at,
    now() AS first_detected_at,
    'No rule hit for 180 days; review this rule.'::text AS message,
    'review'::text AS action,
    s.consecutive_noisy_windows,
    s.review_by,
    s.days_since_last_hit,
    s.activated_at
  FROM rule_stats s
  WHERE (s.activated_at IS NULL OR s.activated_at <= now() - interval '180 days')
    AND (s.last_hit IS NULL OR s.last_hit < now() - interval '180 days')

  UNION ALL

  -- 2. noisy: Weekly SNR exceeds 70%
  SELECT
    s.rule_id,
    'noisy'::text AS status,
    s.w1_samples AS sample_count,
    s.w1_noise_rate AS noise_rate,
    s.last_hit AS last_hit_at,
    NULL::timestamptz AS expires_at,
    now() AS first_detected_at,
    'Weekly signal-to-noise rate exceeds 70%; review trigger quality.'::text AS message,
    'review'::text AS action,
    s.consecutive_noisy_windows,
    s.review_by,
    s.days_since_last_hit,
    s.activated_at
  FROM rule_stats s
  WHERE s.w1_samples > 0 AND s.w1_noise_rate > 0.70

  UNION ALL

  -- 3. lifecycle_expired / lifecycle_expiring
  -- review_by is a UTC calendar date stored at midnight; like CalendarDate::is_overdue_at
  -- it is overdue only from 00:00 UTC the next day, hence the + interval '1 day'.
  SELECT
    s.rule_id,
    CASE
      WHEN COALESCE(s.hotfix_expires_at, s.review_by + interval '1 day', s.activated_at + make_interval(hours => s.cooldown_hours)) <= now()
      THEN 'lifecycle_expired'::text
      ELSE 'lifecycle_expiring'::text
    END AS status,
    0::bigint AS sample_count,
    NULL::float8 AS noise_rate,
    NULL::timestamptz AS last_hit_at,
    COALESCE(s.hotfix_expires_at, s.review_by + interval '1 day', s.activated_at + make_interval(hours => s.cooldown_hours)) AS expires_at,
    now() AS first_detected_at,
    CASE
      WHEN COALESCE(s.hotfix_expires_at, s.review_by + interval '1 day', s.activated_at + make_interval(hours => s.cooldown_hours)) <= now()
      THEN 'Lifecycle deadline has passed.'::text
      ELSE 'Rule lifecycle deadline is approaching.'::text
    END AS message,
    CASE
      WHEN COALESCE(s.hotfix_expires_at, s.review_by + interval '1 day', s.activated_at + make_interval(hours => s.cooldown_hours)) <= now()
      THEN 'renew'::text
      ELSE 'review'::text
    END AS action,
    s.consecutive_noisy_windows,
    s.review_by,
    s.days_since_last_hit,
    s.activated_at
  FROM rule_stats s
  WHERE (s.hotfix_expires_at IS NOT NULL AND s.hotfix_expires_at <= now() + interval '7 days')
     OR (s.cooldown_hours IS NOT NULL AND s.activated_at + make_interval(hours => s.cooldown_hours) <= now() + interval '7 days')
     OR (s.review_by IS NOT NULL AND s.review_by + interval '1 day' <= now() + interval '7 days')
)
SELECT
  rule_id,
  status,
  sample_count,
  noise_rate,
  last_hit_at,
  expires_at,
  first_detected_at,
  message,
  action,
  consecutive_noisy_windows,
  review_by,
  days_since_last_hit,
  activated_at
FROM notices;
