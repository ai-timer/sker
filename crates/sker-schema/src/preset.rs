use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Language, RuleSeverity};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PresetRuleSummary {
    pub rule_id: String,
    pub title: String,
    pub severity: RuleSeverity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PresetSummary {
    pub pack_id: String,
    pub language: Language,
    pub version: String,
    pub rule_count: usize,
    pub description: String,
    #[serde(default)]
    pub entries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PresetRuleSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    Skip,
    Rename,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportReport {
    pub pack_id: String,
    #[serde(default)]
    pub imported_rule_ids: Vec<String>,
    #[serde(default)]
    pub skipped_rule_ids: Vec<String>,
    #[serde(default)]
    pub renamed_rule_ids: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}
