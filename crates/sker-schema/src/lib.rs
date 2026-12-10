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
mod fingerprint;
mod governance;
mod guidance;
mod hash;
mod identity;
mod ledger;
mod microcheck;
mod path;
mod preset;
mod retrieval;
mod rule;
mod sources;
mod time;
mod traits;
mod version;
mod workspace;

#[cfg(test)]
mod tests;

pub use adjudication::{
    AdjudicationAction, AdjudicationContext, AdjudicationPermission, AdjudicationValidity,
    EscalateAdjudication,
};
pub use agent::{
    AGENT_PRESETS, AgentConfig, AgentPreset, CustomAgentConfig, EcosystemProfile, HookManager,
    WrapperConfig, WrapperMissingPolicy, WrapperPolicy, find_agent_preset,
};
pub use analysis::{
    AnalysisRequest, AnalysisSummary, BaselineItem, CheckFinding, CheckReport, CheckStatus,
    DiffEntry, DiffStatus, FindingDisposition, ReplayReport, ReplayRuleStats,
    compute_diff_tree_hash,
};
pub use bundle::{
    ArchivedRuleBundle, AutoCompileOutcome, AutoCompilePolicy, BUNDLE_HEADER_LEN, BUNDLE_MAGIC,
    BundleBinaryHeader, BundleCompiler, BundleHeader, BundleHeaderStatus, BundleMetadata,
    CURRENT_BUNDLE_FORMAT_VERSION, CURRENT_BUNDLE_SCHEMA_VERSION, CompileRequest, RuleBundle,
    RuleSource, RuleSourceKind, SourceLock, archive_bundle, compute_bundle_sha256,
    decode_bundle_with_header, encode_bundle_with_header, load_verified_bundle,
    validate_bundle_archive,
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
pub use fingerprint::{FingerprintState, SourceFingerprint};
pub use governance::{GovernanceAction, GovernanceCandidatePR, GovernanceSyncReport};
pub use guidance::{MAX_L1_GUIDANCE_TOKENS, count_guidance_tokens};
pub use hash::{HashChain, HashChainEntry, HashDigest, HashError};
pub use identity::{IdentityError, RuleId, Uuid};
pub use ledger::{
    AgeBucket, AgeDistributionBucket, ClaimedState, EventCounters, EventLabels, EventLanguage,
    EventOutcome, GovernanceEvent, GovernanceEventType, HealthAction, HealthNotice, HealthSnapshot,
    HealthStatus, HumanSample, HumanSampleMetrics, HumanSampleReceipt, HumanSampleVerdict,
    MetricFreshness, MetricKey, MetricUnit, MetricValue, MetricWindow, RepositoryClass,
    RuleLifecycle, RuleLifecycleSnapshot,
};
pub use microcheck::{DegradedReason, MicroCheckRequest, MicroCheckResult, MicroCheckVerdict};
pub use path::{RepoPath, RepoPathError, file_url_to_path, normalize_repo_path, path_to_file_url};
pub use preset::{ConflictPolicy, ImportReport, PresetRuleSummary, PresetSummary};
pub use retrieval::{
    DEFAULT_MODEL_ID, DEFAULT_MODEL_SHA256, DEFAULT_MODEL_WEIGHTS_URL, DEFAULT_TOKENIZER_SHA256,
    DEFAULT_TOKENIZER_URL, ModelManifest, ModelStatus, RecallTrack, RetrievalMode,
    VectorModelArtifact,
};
pub use rule::{
    ConsultMetadata, EngineKind, EntryFixture, EntryScope, Exemption, FixturePolarity,
    FixtureTrigger, Language, Lifecycle, LifecycleKind, OverrideEdge, OverrideGraph,
    OverrideRelation, ParserEngine, RuleEntry, RuleSeverity, RuleSignal, RuleTrack,
    ScopeSpecificity, pattern_specificity, repo_pattern_matches,
};
pub use sources::{
    CachedArchiveMeta, ConfigError, PLAYBOOK_CONFIG_FILE, REPOSITORY_CONFIG_FILE, RemoteLock,
    RemotePlaybookRef, SkerConfig, SkerExtends, SyncReport,
};
pub use time::{CalendarDate, TimeParseError, Timestamp};
pub use traits::{
    AdjudicationVerifier, AutoCompiler, CaptureEngine, DiffAnalyzer, GovernanceProposer,
    HumanSampleSink, IntentRetriever, MicroChecker, PresetCatalog, RemotePlaybookSync,
    VectorModelStore, WorkspaceDiscoverer,
};
pub use version::{
    SemVer, VersionConstraint, VersionConstraintSource, check_cli_version,
    resolve_version_constraint,
};
pub use workspace::{MonorepoScope, ScopedConfigLayer, WorkspaceHierarchy};
