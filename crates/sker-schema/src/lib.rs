//! Shared, versioned domain types and cross-crate contracts for Sker.
//!
//! Every workspace boundary uses types re-exported from this crate. The
//! archived bundle format is validated with rkyv's safe `access` API before
//! consumers read the archive.

mod adjudication;
mod agent;
mod analysis;
mod bundle;
mod capture;
mod credential;
mod errors;
mod governance;
mod hash;
mod ledger;
mod microcheck;
mod preset;
mod retrieval;
mod rule;
mod sources;
mod traits;

#[cfg(test)]
mod tests;

pub use adjudication::{
    AdjudicationAction, AdjudicationContext, AdjudicationPermission, AdjudicationValidity,
    EscalateAdjudication,
};
pub use agent::{AGENT_PRESETS, AgentConfig, AgentPreset, CustomAgentConfig, find_agent_preset};
pub use analysis::{
    AnalysisRequest, AnalysisSummary, BaselineItem, CheckFinding, CheckReport, CheckStatus,
    DiffEntry, DiffStatus, FindingDisposition, ReplayReport, ReplayRuleStats,
    compute_diff_tree_hash,
};
pub use bundle::{
    ArchivedRuleBundle, BundleCompiler, BundleMetadata, CompileRequest, RuleBundle, RuleSource,
    RuleSourceKind, SourceLock, archive_bundle, compute_bundle_sha256, validate_bundle_archive,
};
pub use capture::{
    CaptureExpected, CaptureInput, CaptureProposal, CaptureReport, CaptureStatus, FixtureResult,
};
pub use credential::{
    AgentCredential, ConsultQuery, ConsultResponse, ConsultResultStatus, ConsultTraceEntry,
    CredentialIssuer, Proposal, ProposalState, RuleMatch, SearchQuery, SearchResponse,
    SearchStatus, SemanticVerdict, SemanticVerdictState, canonical_json_bytes, credential_blake3,
    validate_query_paths,
};
pub use errors::{
    AdjudicationError, AnalysisError, CaptureError, CompileError, GovernanceError,
    HumanSampleError, PresetError, RetrievalError, SchemaError, SyncError,
};
pub use governance::{GovernanceAction, GovernanceCandidatePR, GovernanceSyncReport};
pub use hash::{HashChain, HashChainEntry, HashDigest, HashError};
pub use ledger::{
    AgeBucket, AgeDistributionBucket, ClaimedState, EventCounters, EventLabels, EventLanguage,
    EventOutcome, GovernanceEvent, GovernanceEventType, HealthAction, HealthNotice, HealthSnapshot,
    HealthStatus, HumanSample, HumanSampleMetrics, HumanSampleReceipt, HumanSampleVerdict,
    MetricFreshness, MetricKey, MetricUnit, MetricValue, MetricWindow, RepositoryClass,
    RuleLifecycle, RuleLifecycleSnapshot,
};
pub use microcheck::{DegradedReason, MicroCheckRequest, MicroCheckResult, MicroCheckVerdict};
pub use preset::{ConflictPolicy, ImportReport, PresetSummary};
pub use retrieval::{
    DEFAULT_MODEL_ID, DEFAULT_MODEL_SHA256, ModelManifest, ModelStatus, RecallTrack, RetrievalMode,
    VectorModelArtifact,
};
pub use rule::{
    ConsultMetadata, EngineKind, EntryFixture, EntryScope, Exemption, FixturePolarity,
    FixtureTrigger, Language, Lifecycle, LifecycleKind, OverrideEdge, OverrideGraph,
    OverrideRelation, ParserEngine, RuleEntry, RuleSeverity, RuleSignal, RuleTrack,
    ScopeSpecificity, pattern_specificity,
};
pub use sources::{CachedArchiveMeta, RemoteLock, RemotePlaybookRef, SyncReport};
pub use traits::{
    AdjudicationVerifier, CaptureEngine, DiffAnalyzer, GovernanceProposer, HumanSampleSink,
    IntentRetriever, MicroChecker, PresetCatalog, RemotePlaybookSync, VectorModelStore,
};
