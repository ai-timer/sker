-- Human sampling metrics view: latest effective sample per (credential_blake3, rule_id, reviewer)
CREATE OR REPLACE VIEW human_samples_effective AS
SELECT DISTINCT ON (credential_blake3, rule_id, reviewer)
  sample_id,
  reviewer,
  credential_blake3,
  rule_id,
  claimed_state,
  verdict,
  evidence_ref,
  reviewed_at
FROM human_samples
ORDER BY credential_blake3, rule_id, reviewer, reviewed_at DESC, created_at DESC;
