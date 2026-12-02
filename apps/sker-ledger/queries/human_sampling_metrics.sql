WITH effective AS (
  SELECT DISTINCT ON (credential_blake3, rule_id, reviewer)
    sample_id, reviewer, credential_blake3, rule_id, claimed_state, verdict, evidence_ref, reviewed_at
  FROM human_samples
  WHERE reviewed_at >= $1 AND reviewed_at <= $2
    AND ($3::varchar IS NULL OR rule_id = $3)
  ORDER BY credential_blake3, rule_id, reviewer, reviewed_at DESC, created_at DESC
)
SELECT jsonb_build_object(
  'comply_agree', count(*) FILTER (WHERE claimed_state = 'comply' AND verdict = 'agree')::bigint,
  'comply_false_comply', count(*) FILTER (WHERE claimed_state = 'comply' AND verdict = 'false_comply')::bigint,
  'not_trig_false_comply', count(*) FILTER (WHERE claimed_state = 'not_triggered_in_logic' AND verdict = 'false_comply')::bigint,
  'not_trig_agree', count(*) FILTER (WHERE claimed_state = 'not_triggered_in_logic' AND verdict = 'agree')::bigint,
  'total_samples', count(*)::bigint,
  'last_reviewed_at', max(reviewed_at)
) FROM effective;
