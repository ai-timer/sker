use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Language, ProposalState, RuleEntry, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureExpected {
    Forbid,
    Require,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureInput {
    pub language: Language,
    pub intent: String,
    pub snippet: String,
    pub expected: CaptureExpected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synonyms: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FixtureResult {
    pub fixture_id: String,
    pub triggered: bool,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureStatus {
    Accepted,
    PendingCreated,
    PreviewOnly,
    NotDeterministic,
    RegressionFailed,
    UnsupportedLanguage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureReport {
    pub status: CaptureStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<RuleEntry>,
    #[serde(default)]
    pub fixture_results: Vec<FixtureResult>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureProposal {
    pub proposal_id: String,
    pub state: ProposalState,
    pub entry: RuleEntry,
    pub created_at: Timestamp,
}
