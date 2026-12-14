//! Normative public crate-boundary contract for Sker v0.2 (extends Preview v0.1).
//!
//! All request, result, and error types referenced here are canonical
//! declarations in `crates/sker-schema` and MUST be re-exported from the
//! `sker_schema` crate root. Implementations live in their owning crates; no
//! cross-crate API may define parallel ad-hoc payload types.
//!
//! v0.1 traits (BundleCompiler, DiffAnalyzer, IntentRetriever) are unchanged.
//! v0.2 additions below are backward compatible: existing signatures are not
//! modified; new capabilities are new traits or new methods on new traits.

use sker_schema::{
    // v0.2 shared types (see data-model.md)
    AdjudicationContext,
    AdjudicationError,
    // v0.1 (unchanged)
    AnalysisError,
    AnalysisRequest,
    // v0.3 shared types
    AutoCompileOutcome,
    AutoCompilePolicy,
    CachedArchiveMeta,
    CaptureError,
    CaptureInput,
    CaptureReport,
    CheckReport,
    CompileError,
    CompileRequest,
    ConsultQuery,
    ConsultResponse,
    EscalateAdjudication,
    GovernanceError,
    GovernanceSyncReport,
    HealthSnapshot,
    HumanSample,
    HumanSampleError,
    ImportReport,
    MicroCheckRequest,
    MicroCheckResult,
    ModelManifest,
    MonorepoScope,
    PresetError,
    PresetSummary,
    RemotePlaybookRef,
    RetrievalError,
    RuleBundle,
    SearchQuery,
    SearchResponse,
    SyncError,
    SyncReport,
};

// ---------------------------------------------------------------------------
// v0.1 boundaries (frozen, unchanged)
// ---------------------------------------------------------------------------

pub trait BundleCompiler: Send + Sync {
    fn compile(&self, request: &CompileRequest) -> Result<RuleBundle, CompileError>;
}

pub trait DiffAnalyzer: Send + Sync {
    fn analyze(
        &self,
        bundle: &RuleBundle,
        request: &AnalysisRequest,
    ) -> Result<CheckReport, AnalysisError>;
}

pub trait IntentRetriever: Send + Sync {
    fn consult(
        &self,
        bundle: &RuleBundle,
        query: &ConsultQuery,
    ) -> Result<ConsultResponse, RetrievalError>;

    fn search(
        &self,
        bundle: &RuleBundle,
        query: &SearchQuery,
    ) -> Result<SearchResponse, RetrievalError>;
}

// ---------------------------------------------------------------------------
// US1 — remote federation sync (owner: sker-compiler)
// ---------------------------------------------------------------------------

/// Fetches protected remote playbook archives, verifies them against the lock,
/// and manages the content-addressed cache. Credentials are resolved ONLY from
/// the environment variable named by `RemotePlaybookRef::token_env`; credential
/// values MUST NOT appear in any serialized artifact or log.
pub trait RemotePlaybookSync: Send + Sync {
    /// Explicit lock update: fetch, verify SHA-256 (archive bytes + unpacked
    /// content), write cache, update `.sker.lock`. Never called implicitly by
    /// compile/check/consult. Offline with a valid locked cache is NOT an error
    /// for core workflows; this method reports `SyncError::Offline` only when
    /// an explicit sync cannot reach the source.
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError>;

    /// Verify a cached archive against its lock entry without network access.
    /// Mismatch MUST fail closed (no silent lock rewrite).
    fn verify_cached(&self, source: &RemotePlaybookRef) -> Result<CachedArchiveMeta, SyncError>;

    /// Remove only cache directories not referenced by any `.sker.lock`.
    fn prune_cache(&self) -> Result<Vec<String>, SyncError>;
}

// ---------------------------------------------------------------------------
// US2 — zero-friction capture (owner: sker-analyzer; MCP/CLI are adapters)
// ---------------------------------------------------------------------------

/// Local, offline structural-pattern inference. MUST NOT call any external
/// model service. A produced candidate is always `pending`; regression
/// (positive fixtures trigger, negative fixtures do not) is a hard gate.
pub trait CaptureEngine: Send + Sync {
    fn capture(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError>;

    /// Pure computation preview: identical inference and regression, but no
    /// proposal/fixture files are written. This is the only capture form
    /// exposed over shared HTTP.
    fn capture_preview(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError>;
}

// ---------------------------------------------------------------------------
// US3 — preset packs (owner: sker-cli, embedded read-only catalog)
// ---------------------------------------------------------------------------

pub trait PresetCatalog: Send + Sync {
    /// Offline listing of embedded packs (sql, dockerfile, hcl, java).
    fn list(&self) -> Vec<PresetSummary>;

    /// Import one pack into a repository. Same-id conflicts are reported and
    /// skipped by default; never silently overwritten. Import is atomic or
    /// safely re-entrant. Every imported rule passes fixture regression first.
    fn import(
        &self,
        pack_id: &str,
        repo_root: &std::path::Path,
        on_conflict: ConflictPolicy,
    ) -> Result<ImportReport, PresetError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Skip,
    Rename,
}

// ---------------------------------------------------------------------------
// US4 — optional hybrid retrieval (owner: sker-retriever)
// ---------------------------------------------------------------------------

/// Optional static-embedding layer. Loading verifies the release-pinned
/// SHA-256; a missing/corrupt model degrades to lexical mode, never an error
/// that interrupts retrieval. IntentRetriever implementations consult this
/// status; consult/search responses carry `retrieval_mode` and per-hit
/// `recall_track` (lexical | semantic | both).
pub trait VectorModelStore: Send + Sync {
    /// Explicit user-triggered download + pinned SHA-256 verification.
    fn download(&self, manifest: &ModelManifest) -> Result<(), SyncError>;

    /// Current availability; `Unavailable` means lexical fallback with a
    /// one-time notice, not a failure.
    fn status(&self) -> ModelStatus;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    NotDownloaded,
    Ready,
    Corrupt,
}

// ---------------------------------------------------------------------------
// US5 — PostToolUse single-file micro-check (owner: sker-mcp)
// ---------------------------------------------------------------------------

/// Single-file deterministic check + signal extraction after a host tool
/// write. Infallible by contract: timeout, oversize, binary, or internal error
/// MUST be reported as an explicit degraded status, never as a passed check.
/// Read-only tools and `sker_*` tools are skipped without blocking.
pub trait MicroChecker: Send + Sync {
    fn check_file(&self, bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult;
}

// ---------------------------------------------------------------------------
// US8 — governance candidate PRs (owner: sker-cli, v0.2.1)
// ---------------------------------------------------------------------------

/// Reads Ledger health snapshots and proposes downgrade/review/archive
/// candidate PRs to the playbook repository. Idempotent per (rule_id, action):
/// an existing open PR is updated, never duplicated. Unreachable Ledger is a
/// reported skip, not fabricated evidence. The agent never approves or merges.
pub trait GovernanceProposer: Send + Sync {
    fn sync(
        &self,
        health: &HealthSnapshot,
        repo_root: &std::path::Path,
    ) -> Result<GovernanceSyncReport, GovernanceError>;
}

// ---------------------------------------------------------------------------
// US9 — escalate adjudication verification (owner: sker-analyzer, v0.2.1)
// ---------------------------------------------------------------------------

/// Verifies adjudications parsed from PR comments against platform-verified
/// context: approver is not the PR author, holds Write/Maintain/CodeOwner,
/// and the recorded head_sha equals the current PR head. Any head_sha change
/// (including force-push) invalidates prior adjudications.
pub trait AdjudicationVerifier: Send + Sync {
    fn verify(
        &self,
        adjudications: &[EscalateAdjudication],
        context: &AdjudicationContext,
    ) -> Result<Vec<EscalateAdjudication>, AdjudicationError>;
}

// ---------------------------------------------------------------------------
// US10 — human sampling (owner: apps/sker-ledger; shared types in sker-schema)
// ---------------------------------------------------------------------------

/// Ledger-side ingestion contract. Samples require reviewer identity and a
/// valid credential/rule reference; duplicates are auditable and MUST NOT
/// inflate sample counts. Metrics derived: true human-sampled mismatch rate
/// and Cohen's kappa; zero samples render as no_data, never 0%.
pub trait HumanSampleSink: Send + Sync {
    fn ingest(&self, samples: &[HumanSample]) -> Result<HumanSampleReceipt, HumanSampleError>;
}

// ---------------------------------------------------------------------------
// v0.3 — workspace discovery, min_version guard & self-healing auto-compile
// ---------------------------------------------------------------------------

/// Workspace discovery & minimum-version guard boundary (implemented in `sker-compiler`).
pub trait WorkspaceDiscoverer: Send + Sync {
    fn discover_scope(
        &self,
        cwd: &std::path::Path,
        explicit_repo: Option<&std::path::Path>,
    ) -> Result<MonorepoScope, CompileError>;

    fn check_min_version(
        &self,
        scope: &MonorepoScope,
        current_cli_version: &str,
    ) -> Result<(), CompileError>;
}

/// Transparent on-demand bundle compiler with exclusive `.compile.lock` protection.
pub trait AutoCompiler: Send + Sync {
    fn ensure_fresh_bundle(
        &self,
        scope: &MonorepoScope,
        policy: &AutoCompilePolicy,
    ) -> Result<AutoCompileOutcome, CompileError>;

    fn check_projection_drift(&self, scope: &MonorepoScope) -> Result<Vec<String>, CompileError>;
}

#[derive(Debug, Clone)]
pub struct HumanSampleReceipt {
    pub accepted_sample_ids: Vec<String>,
    pub duplicate_sample_ids: Vec<String>,
    pub superseded_sample_ids: Vec<String>,
}

// ---------------------------------------------------------------------------
// Error enums (canonical declarations in sker-schema::errors, thiserror style)
// ---------------------------------------------------------------------------
//
// SyncError: Offline, AuthFailed{source_id}, ArchiveIntegrity{expected, actual},
//            LockMismatch, CacheIo{detail}, UnsupportedSourceForm{detail}
// CaptureError: UnsupportedLanguage{language}, InsufficientInput{detail},
//               NotDeterministic{reason}, RegressionFailed{rule_id, fixture_id},
//               SchemaInvalid{detail}
// PresetError: UnknownPack{pack_id}, Conflict{rule_id}, FixtureRegression{rule_id},
//              ImportIo{detail}
// GovernanceError: LedgerUnavailable, PlatformApi{detail}, PrCreation{detail},
//                  InsufficientData{rule_id}
// AdjudicationError: SelfApproval{login}, InsufficientPermission{login},
//                    StaleHead{expected, actual}, MalformedCommand{detail},
//                    UnknownRule{rule_id}
// HumanSampleError: MissingReviewer, UnknownClaim{credential_blake3, rule_id},
//                   InvalidVerdict{detail}, DuplicateSuperseded{sample_id}
