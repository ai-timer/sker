use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CalendarDate, HashDigest, RuleId, RuleTrack, SemanticVerdictState, Timestamp, Uuid};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GovernanceEventType {
    Consult,
    Search,
    Check,
    Attest,
    Proposal,
    CiGate,
    Replay,
    Compile,
    HumanSample,
    GovernanceSync,
    Adjudication,
}

impl GovernanceEventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Consult => "consult",
            Self::Search => "search",
            Self::Check => "check",
            Self::Attest => "attest",
            Self::Proposal => "proposal",
            Self::CiGate => "ci_gate",
            Self::Replay => "replay",
            Self::Compile => "compile",
            Self::HumanSample => "human_sample",
            Self::GovernanceSync => "governance_sync",
            Self::Adjudication => "adjudication",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventCounters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consult_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_line_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventLabels {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_class: Option<RepositoryClass>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<EventLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<EventOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryClass {
    Service,
    Library,
    Infra,
    Monorepo,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EventLanguage {
    Go,
    Python,
    Rust,
    Typescript,
    Yaml,
    Infra,
    Mixed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventOutcome {
    Pass,
    Block,
    Warn,
    NoData,
    Mismatch,
    Escalate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleLifecycleSnapshot {
    pub rule_id: RuleId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::LifecycleKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooldown_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotfix_expires_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_by: Option<CalendarDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GovernanceEvent {
    pub event_id: Uuid,
    pub occurred_at: Timestamp,
    pub event_type: GovernanceEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<RuleId>,
    pub bundle_sha256: HashDigest,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<RuleTrack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<SemanticVerdictState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counters: Option<EventCounters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<EventLabels>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifecycles: Option<Vec<RuleLifecycleSnapshot>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricKey {
    ConsultCitationRate,
    WarningPrecision,
    LocalCoverage,
    MergeEscapeRate,
    ReworkCostRatio,
    DeclarationMismatchRate,
    RuleAgeDistribution,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetricWindow {
    pub from: Timestamp,
    pub to: Timestamp,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetricValue {
    pub key: MetricKey,
    pub value: Option<f64>,
    pub numerator: f64,
    pub denominator: f64,
    pub sample_count: u64,
    pub unit: MetricUnit,
    pub freshness: MetricFreshness,
    pub distribution: Vec<AgeDistributionBucket>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricUnit {
    Ratio,
    Percent,
    Count,
    Days,
    Distribution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricFreshness {
    Fresh,
    Delayed,
    Stale,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgeDistributionBucket {
    pub bucket: AgeBucket,
    pub rule_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgeBucket {
    #[serde(rename = "0_30_days")]
    Days0To30,
    #[serde(rename = "31_90_days")]
    Days31To90,
    #[serde(rename = "91_180_days")]
    Days91To180,
    #[serde(rename = "over_180_days")]
    Over180Days,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HealthNotice {
    pub rule_id: RuleId,
    pub status: HealthStatus,
    pub sample_count: u64,
    pub noise_rate: Option<f64>,
    pub last_hit_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub first_detected_at: Timestamp,
    pub message: String,
    pub action: HealthAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consecutive_noisy_windows: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_by: Option<CalendarDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days_since_last_hit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activated_at: Option<Timestamp>,
}

pub type HealthSnapshot = HealthNotice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    SuspectedDead,
    Noisy,
    LifecycleExpiring,
    LifecycleExpired,
}

impl HealthStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SuspectedDead => "suspected_dead",
            Self::Noisy => "noisy",
            Self::LifecycleExpiring => "lifecycle_expiring",
            Self::LifecycleExpired => "lifecycle_expired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthAction {
    Review,
    Renew,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleLifecycle {
    Ordinary { cooldown_hours: u32 },
    IncidentHotfix { hotfix_expires_at: Timestamp },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaimedState {
    Comply,
    NotTriggeredInLogic,
}

impl ClaimedState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Comply => "comply",
            Self::NotTriggeredInLogic => "not_triggered_in_logic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HumanSampleVerdict {
    Agree,
    FalseComply,
}

impl HumanSampleVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agree => "agree",
            Self::FalseComply => "false_comply",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HumanSample {
    pub sample_id: Uuid,
    pub reviewer: String,
    pub credential_blake3: HashDigest,
    pub rule_id: RuleId,
    pub claimed_state: ClaimedState,
    pub verdict: HumanSampleVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    pub reviewed_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HumanSampleReceipt {
    #[serde(default)]
    pub accepted_sample_ids: Vec<Uuid>,
    #[serde(default)]
    pub duplicate_sample_ids: Vec<Uuid>,
    #[serde(default)]
    pub superseded_sample_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HumanSampleMetrics {
    pub sample_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohens_kappa: Option<f64>,
    pub status: String,
}
