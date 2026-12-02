use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdjudicationAction {
    Approve,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AdjudicationPermission {
    Write,
    Maintain,
    Codeowner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdjudicationValidity {
    Valid,
    StaleHead,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EscalateAdjudication {
    pub rule_id: String,
    pub approver_login: String,
    pub approver_id: u64,
    pub approver_permission: AdjudicationPermission,
    pub head_sha: String,
    pub pr_number: u64,
    pub comment_id: u64,
    pub approved_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<AdjudicationAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validity: Option<AdjudicationValidity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AdjudicationContext {
    pub pr_number: u64,
    pub head_sha: String,
    pub author_login: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}
