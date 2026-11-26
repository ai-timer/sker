CREATE TABLE IF NOT EXISTS human_samples (
  sample_id UUID PRIMARY KEY,
  reviewer VARCHAR(256) NOT NULL,
  credential_blake3 CHAR(64) NOT NULL CHECK (credential_blake3 ~ '^[0-9a-f]{64}$'),
  rule_id VARCHAR(128) NOT NULL,
  claimed_state VARCHAR(64) NOT NULL CHECK (claimed_state IN ('comply', 'not_triggered_in_logic')),
  verdict VARCHAR(64) NOT NULL CHECK (verdict IN ('agree', 'false_comply')),
  evidence_ref TEXT,
  reviewed_at TIMESTAMPTZ NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  CHECK (verdict != 'false_comply' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0))
);

CREATE INDEX IF NOT EXISTS human_samples_triple_idx ON human_samples(credential_blake3, rule_id, reviewer, reviewed_at DESC);
CREATE INDEX IF NOT EXISTS human_samples_reviewed_at_idx ON human_samples(reviewed_at);
CREATE INDEX IF NOT EXISTS human_samples_rule_id_idx ON human_samples(rule_id);
