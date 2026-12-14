//! Normative contract conformance and serialization tests for Sker v0.2.
use std::path::{Path, PathBuf};

use sker_schema::*;

#[allow(dead_code, unused_imports)]
mod frozen_contract_v02 {
    use super::*;
    use sker_schema::{
        // v0.2 shared types (see data-model.md)
        AdjudicationContext,
        AdjudicationError,
        // v0.1 (unchanged)
        AnalysisError,
        AnalysisRequest,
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
        fn verify_cached(&self, source: &RemotePlaybookRef)
        -> Result<CachedArchiveMeta, SyncError>;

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
            repo_root: &std::path::Path,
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
}

struct MockSync;
impl RemotePlaybookSync for MockSync {
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError> {
        Ok(SyncReport {
            source_id: source.source_id.clone(),
            archive_sha256: "0".repeat(64),
            content_sha256: "1".repeat(64),
            updated_lock: true,
            cached_path: PathBuf::from("/tmp/cache"),
        })
    }
    fn verify_cached(&self, source: &RemotePlaybookRef) -> Result<CachedArchiveMeta, SyncError> {
        Ok(CachedArchiveMeta {
            source_id: source.source_id.clone(),
            url: source.url.clone(),
            ref_name: source.ref_name.clone(),
            archive_sha256: "0".repeat(64),
            content_sha256: "1".repeat(64),
            fetched_at: "2026-11-24T00:00:00Z".parse().unwrap(),
        })
    }
    fn prune_cache(&self) -> Result<Vec<String>, SyncError> {
        Ok(vec!["stale_digest".into()])
    }
}

impl frozen_contract_v02::RemotePlaybookSync for MockSync {
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError> {
        <Self as RemotePlaybookSync>::sync(self, source)
    }
    fn verify_cached(&self, source: &RemotePlaybookRef) -> Result<CachedArchiveMeta, SyncError> {
        <Self as RemotePlaybookSync>::verify_cached(self, source)
    }
    fn prune_cache(&self) -> Result<Vec<String>, SyncError> {
        <Self as RemotePlaybookSync>::prune_cache(self)
    }
}

struct MockCapture;
impl CaptureEngine for MockCapture {
    fn capture(
        &self,
        _bundle: &RuleBundle,
        _input: &CaptureInput,
        _repo_root: &std::path::Path,
    ) -> Result<CaptureReport, CaptureError> {
        Ok(CaptureReport {
            status: CaptureStatus::PendingCreated,
            entry: None,
            fixture_results: vec![],
            reason: "ok".into(),
        })
    }
    fn capture_preview(
        &self,
        _bundle: &RuleBundle,
        _input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError> {
        Ok(CaptureReport {
            status: CaptureStatus::PreviewOnly,
            entry: None,
            fixture_results: vec![],
            reason: "preview".into(),
        })
    }
}

impl frozen_contract_v02::CaptureEngine for MockCapture {
    fn capture(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
        repo_root: &std::path::Path,
    ) -> Result<CaptureReport, CaptureError> {
        <Self as CaptureEngine>::capture(self, bundle, input, repo_root)
    }
    fn capture_preview(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError> {
        <Self as CaptureEngine>::capture_preview(self, bundle, input)
    }
}

struct MockPreset;
impl PresetCatalog for MockPreset {
    fn list(&self) -> Vec<PresetSummary> {
        vec![PresetSummary {
            pack_id: "preset-sql".into(),
            language: Language::Sql,
            version: "0.2.0".into(),
            rule_count: 5,
            description: "SQL preset".into(),
            entries: vec!["SQL-001".into()],
            rules: vec![],
        }]
    }
    fn import(
        &self,
        pack_id: &str,
        _repo_root: &Path,
        _on_conflict: ConflictPolicy,
    ) -> Result<ImportReport, PresetError> {
        Ok(ImportReport {
            pack_id: pack_id.into(),
            imported_rule_ids: vec!["SQL-001".into()],
            skipped_rule_ids: vec![],
            renamed_rule_ids: vec![],
            dry_run: false,
        })
    }
}

impl frozen_contract_v02::PresetCatalog for MockPreset {
    fn list(&self) -> Vec<PresetSummary> {
        <Self as PresetCatalog>::list(self)
    }
    fn import(
        &self,
        pack_id: &str,
        repo_root: &Path,
        on_conflict: frozen_contract_v02::ConflictPolicy,
    ) -> Result<ImportReport, PresetError> {
        let converted = match on_conflict {
            frozen_contract_v02::ConflictPolicy::Skip => ConflictPolicy::Skip,
            frozen_contract_v02::ConflictPolicy::Rename => ConflictPolicy::Rename,
        };
        <Self as PresetCatalog>::import(self, pack_id, repo_root, converted)
    }
}

struct MockVectorStore;
impl VectorModelStore for MockVectorStore {
    fn download(&self, _manifest: &ModelManifest) -> Result<(), SyncError> {
        Ok(())
    }
    fn status(&self) -> ModelStatus {
        ModelStatus::Ready
    }
}

impl frozen_contract_v02::VectorModelStore for MockVectorStore {
    fn download(&self, manifest: &ModelManifest) -> Result<(), SyncError> {
        <Self as VectorModelStore>::download(self, manifest)
    }
    fn status(&self) -> frozen_contract_v02::ModelStatus {
        match <Self as VectorModelStore>::status(self) {
            ModelStatus::NotDownloaded => frozen_contract_v02::ModelStatus::NotDownloaded,
            ModelStatus::Ready => frozen_contract_v02::ModelStatus::Ready,
            ModelStatus::Corrupt => frozen_contract_v02::ModelStatus::Corrupt,
        }
    }
}

struct MockMicroChecker;
impl MicroChecker for MockMicroChecker {
    fn check_file(&self, _bundle: &RuleBundle, _request: &MicroCheckRequest) -> MicroCheckResult {
        MicroCheckResult {
            hook_event_name: "PostToolUse".into(),
            verdict: MicroCheckVerdict::Pass,
            rule_ids: vec![],
            alternatives: vec![],
            degraded_reason: None,
            p95_latency_ms: Some(15),
            additional_context: None,
            auto_compiled: false,
        }
    }
}

impl frozen_contract_v02::MicroChecker for MockMicroChecker {
    fn check_file(&self, bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult {
        <Self as MicroChecker>::check_file(self, bundle, request)
    }
}

struct MockGovernance;
impl GovernanceProposer for MockGovernance {
    fn sync(
        &self,
        _health: &HealthSnapshot,
        _repo_root: &Path,
    ) -> Result<GovernanceSyncReport, GovernanceError> {
        Ok(GovernanceSyncReport {
            proposed_prs: vec![],
            skipped_rules: vec![],
            ledger_reachable: true,
        })
    }
}

impl frozen_contract_v02::GovernanceProposer for MockGovernance {
    fn sync(
        &self,
        health: &HealthSnapshot,
        repo_root: &Path,
    ) -> Result<GovernanceSyncReport, GovernanceError> {
        <Self as GovernanceProposer>::sync(self, health, repo_root)
    }
}

struct MockAdjudication;
impl AdjudicationVerifier for MockAdjudication {
    fn verify(
        &self,
        adjudications: &[EscalateAdjudication],
        _context: &AdjudicationContext,
    ) -> Result<Vec<EscalateAdjudication>, AdjudicationError> {
        Ok(adjudications.to_vec())
    }
}

impl frozen_contract_v02::AdjudicationVerifier for MockAdjudication {
    fn verify(
        &self,
        adjudications: &[EscalateAdjudication],
        context: &AdjudicationContext,
    ) -> Result<Vec<EscalateAdjudication>, AdjudicationError> {
        <Self as AdjudicationVerifier>::verify(self, adjudications, context)
    }
}

struct MockHumanSink;
impl HumanSampleSink for MockHumanSink {
    fn ingest(&self, samples: &[HumanSample]) -> Result<HumanSampleReceipt, HumanSampleError> {
        Ok(HumanSampleReceipt {
            accepted_sample_ids: samples.iter().map(|s| s.sample_id.clone()).collect(),
            duplicate_sample_ids: vec![],
            superseded_sample_ids: vec![],
        })
    }
}

impl frozen_contract_v02::HumanSampleSink for MockHumanSink {
    fn ingest(
        &self,
        samples: &[HumanSample],
    ) -> Result<frozen_contract_v02::HumanSampleReceipt, HumanSampleError> {
        let receipt = <Self as HumanSampleSink>::ingest(self, samples)?;
        Ok(frozen_contract_v02::HumanSampleReceipt {
            accepted_sample_ids: receipt
                .accepted_sample_ids
                .iter()
                .map(Uuid::as_str)
                .map(str::to_owned)
                .collect(),
            duplicate_sample_ids: receipt
                .duplicate_sample_ids
                .iter()
                .map(Uuid::as_str)
                .map(str::to_owned)
                .collect(),
            superseded_sample_ids: receipt
                .superseded_sample_ids
                .iter()
                .map(Uuid::as_str)
                .map(str::to_owned)
                .collect(),
        })
    }
}

#[test]
fn test_remote_playbook_ref_serialization() {
    let r = RemotePlaybookRef {
        source_id: "sec-playbook".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url: "https://github.com/my-org/rules/archive/v1.0.0.tar.gz".into(),
        ref_name: Some("v1.0.0".into()),
        token_env: Some("GITHUB_TOKEN".into()),
        version: Some("v1.0.0".into()),
        subpath: None,
    };
    let json = serde_json::to_string(&r).unwrap();
    let de: RemotePlaybookRef = serde_json::from_str(&json).unwrap();
    assert_eq!(r, de);
}

#[test]
fn test_new_languages_and_engine() {
    let langs = vec![
        Language::Sql,
        Language::Dockerfile,
        Language::Hcl,
        Language::Java,
    ];
    for l in langs {
        let s = serde_json::to_string(&l).unwrap();
        let de: Language = serde_json::from_str(&s).unwrap();
        assert_eq!(l, de);
    }

    let engines = vec![
        ParserEngine::AstGrep,
        ParserEngine::Regex,
        ParserEngine::Sqlparser,
        ParserEngine::DockerfileParser,
    ];
    for e in engines {
        let s = serde_json::to_string(&e).unwrap();
        let de: ParserEngine = serde_json::from_str(&s).unwrap();
        assert_eq!(e, de);
    }
}

#[test]
fn test_capture_and_microcheck_serialization() {
    let input = CaptureInput {
        language: Language::Sql,
        intent: "Prevent SQL injection".into(),
        snippet: "SELECT * FROM users".into(),
        expected: CaptureExpected::Forbid,
        domain: Some("security".into()),
        title: Some("SQL Injection".into()),
        synonyms: Some(vec!["sqli".into()]),
    };
    let json = serde_json::to_string(&input).unwrap();
    let de: CaptureInput = serde_json::from_str(&json).unwrap();
    assert_eq!(input, de);

    let res = MicroCheckResult {
        hook_event_name: "PostToolUse".into(),
        verdict: MicroCheckVerdict::Intercept,
        rule_ids: vec!["SEC-001".into()],
        alternatives: vec!["Use parameterized queries".into()],
        degraded_reason: None,
        p95_latency_ms: Some(25),
        additional_context: Some("Warning: unparameterized query".into()),
        auto_compiled: false,
    };
    let json = serde_json::to_string(&res).unwrap();
    let de: MicroCheckResult = serde_json::from_str(&json).unwrap();
    assert_eq!(res, de);
}

#[test]
fn test_adjudication_and_human_sample() {
    let adj = EscalateAdjudication {
        rule_id: "SEC-001".into(),
        approver_login: "tech-lead".into(),
        approver_id: 12345,
        approver_permission: AdjudicationPermission::Maintain,
        head_sha: "a".repeat(40),
        pr_number: 42,
        comment_id: 999,
        approved_at: "2026-11-24T00:00:00Z".parse().unwrap(),
        action: Some(AdjudicationAction::Approve),
        validity: Some(AdjudicationValidity::Valid),
    };
    let json = serde_json::to_string(&adj).unwrap();
    let de: EscalateAdjudication = serde_json::from_str(&json).unwrap();
    assert_eq!(adj, de);

    let sample = HumanSample {
        sample_id: Uuid::new("550e8400-e29b-41d4-a716-446655440000").unwrap(),
        reviewer: "auditor".into(),
        credential_blake3: HashDigest::new("b".repeat(64)).unwrap(),
        rule_id: RuleId::new("SEC-001").unwrap(),
        claimed_state: ClaimedState::Comply,
        verdict: HumanSampleVerdict::FalseComply,
        evidence_ref: Some("PR comment".into()),
        reviewed_at: "2026-11-24T00:00:00Z".parse().unwrap(),
    };
    let json = serde_json::to_string(&sample).unwrap();
    let de: HumanSample = serde_json::from_str(&json).unwrap();
    assert_eq!(sample, de);
}

#[test]
fn test_health_snapshot_extension() {
    let notice = HealthNotice {
        rule_id: RuleId::new("SEC-001").unwrap(),
        status: HealthStatus::Noisy,
        sample_count: 50,
        noise_rate: Some(0.8),
        last_hit_at: Some("2026-11-24T00:00:00Z".parse().unwrap()),
        expires_at: None,
        first_detected_at: "2026-11-01T00:00:00Z".parse().unwrap(),
        message: "Rule has high noise rate".into(),
        action: HealthAction::Review,
        consecutive_noisy_windows: Some(3),
        review_by: Some("2026-12-01".parse().unwrap()),
        days_since_last_hit: Some(10),
        activated_at: Some("2026-05-01T00:00:00Z".parse().unwrap()),
    };
    let json = serde_json::to_string(&notice).unwrap();
    let de: HealthSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(notice, de);
}
