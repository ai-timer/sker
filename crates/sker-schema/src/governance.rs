use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GovernanceAction {
    Review,
    Renew,
    Archive,
    Downgrade,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GovernanceCandidatePR {
    pub rule_id: String,
    pub action: GovernanceAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    pub evidence_digest: String,
    pub evidence_summary: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GovernanceSyncReport {
    #[serde(default)]
    pub proposed_prs: Vec<GovernanceCandidatePR>,
    #[serde(default)]
    pub skipped_rules: Vec<String>,
    pub ledger_reachable: bool,
}
