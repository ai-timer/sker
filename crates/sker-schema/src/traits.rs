use std::path::Path;

use crate::{
    AdjudicationContext, AdjudicationError, AnalysisError, AnalysisRequest, AutoCompileOutcome,
    AutoCompilePolicy, CachedArchiveMeta, CaptureError, CaptureInput, CaptureReport, CheckReport,
    CompileError, ConflictPolicy, ConsultQuery, ConsultResponse, EscalateAdjudication,
    GovernanceError, GovernanceSyncReport, HealthSnapshot, HumanSample, HumanSampleError,
    HumanSampleReceipt, ImportReport, MicroCheckRequest, MicroCheckResult, ModelManifest,
    ModelStatus, MonorepoScope, PresetError, PresetSummary, RemotePlaybookRef, RetrievalError,
    RuleBundle, SearchQuery, SearchResponse, SyncError, SyncReport,
};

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

pub trait RemotePlaybookSync: Send + Sync {
    fn sync(&self, source: &RemotePlaybookRef) -> Result<SyncReport, SyncError>;
    fn verify_cached(&self, source: &RemotePlaybookRef) -> Result<CachedArchiveMeta, SyncError>;
    fn prune_cache(&self) -> Result<Vec<String>, SyncError>;
}

pub trait CaptureEngine: Send + Sync {
    fn capture(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
        repo_root: &Path,
    ) -> Result<CaptureReport, CaptureError>;

    fn capture_preview(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError>;
}

pub trait PresetCatalog: Send + Sync {
    fn list(&self) -> Vec<PresetSummary>;
    fn import(
        &self,
        pack_id: &str,
        repo_root: &Path,
        on_conflict: ConflictPolicy,
    ) -> Result<ImportReport, PresetError>;
}

pub trait VectorModelStore: Send + Sync {
    fn download(&self, manifest: &ModelManifest) -> Result<(), SyncError>;
    fn status(&self) -> ModelStatus;
}

pub trait MicroChecker: Send + Sync {
    fn check_file(&self, bundle: &RuleBundle, request: &MicroCheckRequest) -> MicroCheckResult;
}

pub trait GovernanceProposer: Send + Sync {
    fn sync(
        &self,
        health: &HealthSnapshot,
        repo_root: &Path,
    ) -> Result<GovernanceSyncReport, GovernanceError>;
}

pub trait AdjudicationVerifier: Send + Sync {
    fn verify(
        &self,
        adjudications: &[EscalateAdjudication],
        context: &AdjudicationContext,
    ) -> Result<Vec<EscalateAdjudication>, AdjudicationError>;
}

pub trait HumanSampleSink: Send + Sync {
    fn ingest(&self, samples: &[HumanSample]) -> Result<HumanSampleReceipt, HumanSampleError>;
}

pub trait WorkspaceDiscoverer: Send + Sync {
    fn discover_scope(
        &self,
        cwd: &Path,
        explicit_repo: Option<&Path>,
    ) -> Result<MonorepoScope, CompileError>;

    fn check_min_version(
        &self,
        scope: &MonorepoScope,
        current_cli_version: &str,
    ) -> Result<(), CompileError>;
}

pub trait AutoCompiler: Send + Sync {
    fn ensure_fresh_bundle(
        &self,
        scope: &MonorepoScope,
        policy: &AutoCompilePolicy,
    ) -> Result<AutoCompileOutcome, CompileError>;

    fn check_projection_drift(&self, scope: &MonorepoScope) -> Result<Vec<String>, CompileError>;
}
