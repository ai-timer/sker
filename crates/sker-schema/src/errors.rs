use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompileError {
    #[error(
        "source {source_id} is unavailable (path not found; if referencing an external or central playbook, ensure the directory exists or run `git submodule update --init --recursive` / 路径未找到或未克隆，若引用外部规则源请检查路径或执行 git submodule update)"
    )]
    SourceUnavailable { source_id: String },
    #[error("source lock mismatch for {source_id}")]
    LockMismatch { source_id: String },
    #[error("invalid Entry {rule_id:?}: {detail}")]
    InvalidEntry {
        rule_id: Option<String>,
        detail: String,
    },
    #[error("override cycle: {rule_ids:?}")]
    OverrideCycle { rule_ids: Vec<String> },
    #[error("central BLOCK rule {rule_id} cannot be weakened by {override_id}")]
    CentralBlockDowngrade {
        rule_id: String,
        override_id: String,
    },
    #[error("conflicting rules: {rule_ids:?}")]
    RuleConflict { rule_ids: Vec<String> },
    #[error("fixture {fixture_id} failed for rule {rule_id}")]
    FixtureFailure { rule_id: String, fixture_id: String },
    #[error("bundle serialization failed: {detail}")]
    BundleSerialization { detail: String },
    #[error(
        "legacy or headerless bundle.rkyv detected; run `sker compile` to rebuild with v0.3 header"
    )]
    LegacyBundleHeader,
    #[error(
        "incompatible bundle header version (found format={found_format}, schema={found_schema}; expected format={expected_format}, schema={expected_schema}); run `sker compile` to rebuild"
    )]
    IncompatibleBundleVersion {
        found_format: u16,
        found_schema: u16,
        expected_format: u16,
        expected_schema: u16,
    },
    #[error("auto-compile is disabled (--no-auto-compile): {reason}; run `sker compile`")]
    AutoCompileDisabled { reason: String },
    #[error(
        "sker CLI version {current} is older than required {required} (declared in {declared_in}); please upgrade sker"
    )]
    VersionMismatch {
        required: String,
        current: String,
        declared_in: String,
    },
    #[error("offline remote playbook hydration failed for {source_id}: {detail}")]
    OfflineHydration { source_id: String, detail: String },
    #[error("read-only workspace at {path}: {detail}")]
    ReadOnlyWorkspace { path: String, detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AnalysisError {
    #[error("repository unavailable: {detail}")]
    RepositoryUnavailable { detail: String },
    #[error("diff unavailable: {detail}")]
    DiffUnavailable { detail: String },
    #[error("unsupported language in {path}")]
    UnsupportedLanguage { path: String },
    #[error("parse failure in {path}: {detail}")]
    ParseFailure { path: String, detail: String },
    #[error("invalid baseline: {detail}")]
    InvalidBaseline { detail: String },
    #[error("rule {rule_id} evaluation failed: {detail}")]
    RuleEvaluation { rule_id: String, detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RetrievalError {
    #[error("invalid query: {detail}")]
    InvalidQuery { detail: String },
    #[error("bundle mismatch: expected {expected}, got {actual}")]
    BundleMismatch { expected: String, actual: String },
    #[error("retrieval index unavailable: {detail}")]
    IndexUnavailable { detail: String },
    #[error("retrieval index corrupt: {detail}")]
    IndexCorrupt { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SchemaError {
    #[error("invalid path {path}: {reason}")]
    InvalidPath { path: String, reason: String },
    #[error("invalid digest: {0}")]
    InvalidDigest(String),
    #[error("invalid Entry: {0}")]
    InvalidEntry(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyncError {
    #[error("source is offline or unreachable")]
    Offline,
    #[error("authentication failed for source {source_id}")]
    AuthFailed { source_id: String },
    #[error("archive integrity mismatch: expected {expected}, got {actual}")]
    ArchiveIntegrity { expected: String, actual: String },
    #[error("lock mismatch: expected {expected}, got {actual}")]
    LockMismatch { expected: String, actual: String },
    #[error("cache I/O error: {detail}")]
    CacheIo { detail: String },
    #[error("unsupported source form: {detail}")]
    UnsupportedSourceForm { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CaptureError {
    #[error("unsupported language: {language}")]
    UnsupportedLanguage { language: String },
    #[error("insufficient input: {detail}")]
    InsufficientInput { detail: String },
    #[error("not deterministic: {reason}")]
    NotDeterministic { reason: String },
    #[error("regression failed for rule {rule_id}, fixture {fixture_id}")]
    RegressionFailed { rule_id: String, fixture_id: String },
    #[error("schema invalid: {detail}")]
    SchemaInvalid { detail: String },
    #[error("capture I/O error: {detail}")]
    Io { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PresetError {
    #[error("unknown preset pack: {pack_id}")]
    UnknownPack { pack_id: String },
    #[error("conflict for rule {rule_id}")]
    Conflict { rule_id: String },
    #[error("fixture regression failed for rule {rule_id}")]
    FixtureRegression { rule_id: String },
    #[error("import I/O error: {detail}")]
    ImportIo { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GovernanceError {
    #[error("ledger unavailable: {detail}")]
    LedgerUnavailable { detail: String },
    #[error("platform API error: {detail}")]
    PlatformApi { detail: String },
    #[error("PR creation error: {detail}")]
    PrCreation { detail: String },
    #[error("insufficient data for rule {rule_id}")]
    InsufficientData { rule_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AdjudicationError {
    #[error("self approval rejected for login {login}")]
    SelfApproval { login: String },
    #[error("insufficient permission for login {login}")]
    InsufficientPermission { login: String },
    #[error("stale head: expected {expected}, actual {actual}")]
    StaleHead { expected: String, actual: String },
    #[error("malformed command: {detail}")]
    MalformedCommand { detail: String },
    #[error("unknown rule {rule_id}")]
    UnknownRule { rule_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HumanSampleError {
    #[error("missing reviewer")]
    MissingReviewer,
    #[error("unknown claim with credential {credential_blake3} and rule {rule_id}")]
    UnknownClaim {
        credential_blake3: String,
        rule_id: String,
    },
    #[error("invalid verdict: {detail}")]
    InvalidVerdict { detail: String },
    #[error("duplicate superseded for sample {sample_id}")]
    DuplicateSuperseded { sample_id: String },
}
