use rmcp::model::JsonObject;
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{
        tool::ToolRouter,
        wrapper::{Json, Parameters},
    },
    model::ServerConfig,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sker_retriever::TantivyRetriever;
use sker_schema::{
    CaptureEngine, CaptureInput, ConsultQuery, ConsultResultStatus, ConsultTraceEntry,
    CredentialIssuer, HashDigest, IntentRetriever, RepoPath, RuleBundle, RuleEntry,
    SemanticVerdict, Timestamp,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

use crate::freshness::BundleFreshnessGuard;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConsultArgs {
    #[schemars(length(min = 1, max = 4000))]
    pub intent: String,
    #[schemars(length(min = 1))]
    pub paths: Vec<RepoPath>,
    #[schemars(range(min = 1, max = 50))]
    pub limit: Option<usize>,
    pub bundle_sha256: Option<HashDigest>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    #[schemars(length(min = 1, max = 4000))]
    pub query: String,
    pub paths: Option<Vec<RepoPath>>,
    #[schemars(length(min = 1, max = 128))]
    pub domain: Option<String>,
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<usize>,
    pub bundle_sha256: Option<HashDigest>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttestArgs {
    pub bundle_sha256: HashDigest,
    pub diff_tree_hash: HashDigest,
    pub consult_trace: Vec<ConsultTraceEntry>,
    pub semantic_verdicts: Vec<SemanticVerdict>,
    pub issuer: CredentialIssuer,
    pub created_at: Timestamp,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposeArgs {
    pub entry: RuleEntry,
    pub rationale: String,
    pub based_on_bundle_sha256: Option<HashDigest>,
}

/// Immutable bundle plus a request-local retriever; no session state or vector model is retained.
pub struct SkerServer {
    bundle: RwLock<Arc<RuleBundle>>,
    proposals: PathBuf,
    proposal_lock: Mutex<()>,
    capture_engine: Option<Arc<dyn CaptureEngine>>,
    freshness: Option<Arc<BundleFreshnessGuard>>,
    tool_router: ToolRouter<Self>,
}

impl SkerServer {
    pub fn new(bundle: RuleBundle, proposals: impl Into<PathBuf>) -> Self {
        Self {
            bundle: RwLock::new(Arc::new(bundle)),
            proposals: proposals.into(),
            proposal_lock: Mutex::new(()),
            capture_engine: None,
            freshness: None,
            tool_router: Self::tool_router(),
        }
    }

    pub fn with_capture_engine(mut self, engine: Arc<dyn CaptureEngine>) -> Self {
        self.capture_engine = Some(engine);
        self
    }

    /// Injects the Auto-Compile / `min_version` guard owned by the CLI.
    pub fn with_freshness(mut self, guard: Arc<BundleFreshnessGuard>) -> Self {
        self.freshness = Some(guard);
        self
    }

    pub fn bundle_sha256(&self) -> String {
        self.current_bundle().bundle_sha256.clone()
    }

    fn current_bundle(&self) -> Arc<RuleBundle> {
        self.bundle
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Brings the bundle up to date when a guard is injected, reloads it after a
    /// rebuild, and validates the caller-supplied bundle digest.
    fn active_bundle(&self, requested: Option<HashDigest>) -> Result<Arc<RuleBundle>, ErrorData> {
        if let Some(guard) = &self.freshness {
            let outcome = guard
                .ensure_fresh()
                .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
            if outcome.auto_compiled {
                let rebuilt = guard
                    .load_bundle()
                    .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
                let mut slot = self
                    .bundle
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *slot = Arc::new(rebuilt);
            }
        }
        let bundle = self.current_bundle();
        if let Some(actual) = requested
            && actual.as_str() != bundle.bundle_sha256
        {
            return Err(ErrorData::invalid_params(
                "bundle_sha256 does not match active bundle",
                None,
            ));
        }
        Ok(bundle)
    }

    fn output(value: Value) -> Json<Value> {
        Json(value)
    }
}

pub(crate) fn contract_schema(tool_name: &str, schema_kind: &str) -> Arc<JsonObject> {
    let contract: Value =
        serde_json::from_str(include_str!("../../sker-schema/contracts/mcp-tools.json"))
            .unwrap_or(Value::Null);

    let schema = contract["tools"]
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == tool_name))
        .and_then(|tool| tool.get(schema_kind))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Arc::new(schema)
}

impl SkerServer {
    /// Return the registered MCP definitions for host-side contract inspection.
    pub fn tool_definitions() -> Vec<rmcp::model::Tool> {
        Self::tool_router().list_all()
    }
}

#[tool_router]
impl SkerServer {
    #[tool(name = "sker_consult", description = "Return only locally relevant rules for intent and target paths; low relevance is an explicit no_match. v0.2: optional hybrid recall; lexical hits are never dropped when hybrid is enabled.", input_schema = crate::tools::contract_schema("sker_consult", "inputSchema"), output_schema = crate::tools::contract_schema("sker_consult", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn consult(&self, Parameters(args): Parameters<ConsultArgs>) -> Result<Json<Value>, ErrorData> {
        let bundle = self.active_bundle(args.bundle_sha256)?;
        let result = TantivyRetriever::default()
            .consult(
                &bundle,
                &ConsultQuery {
                    intent: args.intent,
                    paths: args.paths,
                    limit: args.limit,
                    minimum_score: None,
                },
            )
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Self::output(json!({
            "status": if result.status == ConsultResultStatus::Matched { "matched" } else { "no_match" },
            "bundle_sha256": result.bundle_sha256,
            "matches": result.matches,
            "retrieval_mode": result.retrieval_mode,
        })))
    }

    #[tool(name = "sker_search", description = "Search rule metadata locally and return locatable results; an empty result is distinct from a tool error.", input_schema = crate::tools::contract_schema("sker_search", "inputSchema"), output_schema = crate::tools::contract_schema("sker_search", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn search(&self, Parameters(args): Parameters<SearchArgs>) -> Result<Json<Value>, ErrorData> {
        let bundle = self.active_bundle(args.bundle_sha256)?;
        let results = TantivyRetriever::default()
            .ranked_search(
                &bundle,
                &args.query,
                &args.paths.unwrap_or_default(),
                &args.domain.into_iter().collect::<Vec<_>>(),
                args.limit.unwrap_or(20),
            )
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Self::output(json!({
            "status": if results.is_empty() { "no_match" } else { "matched" },
            "bundle_sha256": bundle.bundle_sha256,
            "results": results,
            "retrieval_mode": "lexical",
        })))
    }

    #[tool(name = "sker_capture_preview", description = "Pure-computation capture preview: local offline structural inference + fixture regression, returns the candidate report WITHOUT writing any file or creating a proposal. The only capture form available over shared HTTP. status=preview_only on success; never auto-activates anything.", input_schema = crate::tools::contract_schema("sker_capture_preview", "inputSchema"), output_schema = crate::tools::contract_schema("sker_capture_preview", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn capture_preview(
        &self,
        Parameters(input): Parameters<CaptureInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let Some(engine) = &self.capture_engine else {
            return Err(ErrorData::internal_error(
                "capture engine is not configured",
                None,
            ));
        };
        let bundle = self.active_bundle(None)?;
        let report = engine
            .capture_preview(&bundle, &input)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Self::output(serde_json::to_value(report).map_err(|e| {
            ErrorData::internal_error(e.to_string(), None)
        })?))
    }

    #[tool(name = "sker_capture", description = "Local-only capture: same inference and regression as capture_preview, then writes the pending candidate (proposal JSON + fixture files) under .sker/proposals/. Never exposed over HTTP. The candidate has zero effect on consult/check/CI until human review and merge.", input_schema = crate::tools::contract_schema("sker_capture", "inputSchema"), output_schema = crate::tools::contract_schema("sker_capture", "outputSchema"), annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false))]
    fn capture(
        &self,
        Parameters(input): Parameters<CaptureInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let Some(engine) = &self.capture_engine else {
            return Err(ErrorData::internal_error(
                "capture engine is not configured",
                None,
            ));
        };
        let _guard = self
            .proposal_lock
            .lock()
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let bundle = self.active_bundle(None)?;
        let repo_root = self
            .proposals
            .parent()
            .filter(|p| p.file_name() == Some(std::ffi::OsStr::new(".sker")))
            .and_then(|p| p.parent())
            .unwrap_or(self.proposals.as_path());
        let report = engine
            .capture(&bundle, &input, repo_root)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Self::output(serde_json::to_value(report).map_err(|e| {
            ErrorData::internal_error(e.to_string(), None)
        })?))
    }

    #[tool(name = "sker_attest", description = "Locally finalize a credential before commit/PR submission. CI never issues or repairs this credential. Local-only: requires the local workspace diff; not exposed over HTTP.", input_schema = crate::tools::contract_schema("sker_attest", "inputSchema"), output_schema = crate::tools::contract_schema("sker_attest", "outputSchema"), annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn attest(&self, Parameters(args): Parameters<AttestArgs>) -> Result<Json<Value>, ErrorData> {
        self.active_bundle(Some(args.bundle_sha256.clone()))?;
        let credential = crate::attest::issue(
            args.bundle_sha256,
            args.diff_tree_hash,
            args.consult_trace,
            args.semantic_verdicts,
            args.issuer,
            args.created_at,
        )
        .map_err(|e| ErrorData::internal_error(e, None))?;
        let mut credential = serde_json::to_value(credential)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if let Some(verdicts) = credential
            .get_mut("semantic_verdicts")
            .and_then(Value::as_array_mut)
        {
            for verdict in verdicts {
                if let Some(fields) = verdict.as_object_mut()
                    && fields.get("rationale_digest").is_some_and(Value::is_null)
                {
                    fields.remove("rationale_digest");
                }
            }
        }
        Ok(Self::output(
            json!({"status":"created", "credential":credential}),
        ))
    }

    #[tool(name = "sker_propose", description = "Create a pending rule proposal for human review; it does not update the active bundle. Local-only disk write; not exposed over HTTP.", input_schema = crate::tools::contract_schema("sker_propose", "inputSchema"), output_schema = crate::tools::contract_schema("sker_propose", "outputSchema"), annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false))]
    fn propose(&self, Parameters(args): Parameters<ProposeArgs>) -> Result<Json<Value>, ErrorData> {
        args.entry
            .validate()
            .map_err(|e| ErrorData::invalid_params(e.to_string(), None))?;
        if args.rationale.trim().is_empty() || args.rationale.len() > 8000 {
            return Err(ErrorData::invalid_params(
                "rationale must contain 1..=8000 bytes",
                None,
            ));
        }
        let bundle = self.active_bundle(None)?;
        if args
            .based_on_bundle_sha256
            .as_ref()
            .is_some_and(|value| value.as_str() != bundle.bundle_sha256)
        {
            return Err(ErrorData::invalid_params(
                "based_on_bundle_sha256 does not match active bundle",
                None,
            ));
        }
        let proposal_id = blake3::hash(
            format!(
                "{}:{}:{}",
                args.entry.rule_id, args.rationale, bundle.bundle_sha256
            )
            .as_bytes(),
        )
        .to_hex()
        .to_string();
        let based_on_bundle_sha256 = HashDigest::new(bundle.bundle_sha256.clone())
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        let proposal = sker_schema::Proposal {
            proposal_id: proposal_id.clone(),
            state: sker_schema::ProposalState::Pending,
            entry: args.entry,
            rationale: args.rationale,
            based_on_bundle_sha256: Some(based_on_bundle_sha256),
            created_at: Timestamp::now(),
        };
        let _guard = self
            .proposal_lock
            .lock()
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        std::fs::create_dir_all(&self.proposals)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let path = self.proposals.join(format!("{proposal_id}.json"));
        let bytes = serde_json::to_vec_pretty(&proposal)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        std::fs::write(path, bytes).map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Self::output(
            json!({"status":"accepted", "proposal_id":proposal_id, "state":"pending"}),
        ))
    }
}

#[tool_handler]
impl ServerHandler for SkerServer {
    fn get_info(&self) -> ServerConfig {
        let _registered_tools = &self.tool_router;
        ServerConfig::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleMetadata, RuleSourceKind, SourceLock, compute_bundle_sha256};

    fn sample_bundle() -> RuleBundle {
        let rule: RuleEntry = serde_yaml_ng::from_str(include_str!(
            "../../../examples/sample-playbook/rules/go-no-logging.yaml"
        ))
        .unwrap();
        let lock = SourceLock {
            kind: RuleSourceKind::RepositoryLocal,
            source_id: "test".into(),
            version: "1".into(),
            content_hash: "a".repeat(64),
        };
        let hash = compute_bundle_sha256(std::slice::from_ref(&lock), std::slice::from_ref(&rule))
            .unwrap();
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: hash.clone(),
            bundle_sha256: hash,
            sources: vec![lock],
            rules: vec![rule],
            metadata: BundleMetadata {
                created_at: "2026-11-18T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        }
    }

    #[test]
    fn propose_only_persists_pending_candidate_without_changing_bundle() {
        let bundle = sample_bundle();
        let original_hash = bundle.bundle_sha256.clone();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("sker-mcp-proposals-{}-{nonce}", std::process::id()));
        let server = SkerServer::new(bundle, &directory);
        let entry = server.current_bundle().rules[0].clone();
        let output = server
            .propose(Parameters(ProposeArgs {
                entry,
                rationale: "Human review required".into(),
                based_on_bundle_sha256: Some(HashDigest::new(original_hash.clone()).unwrap()),
            }))
            .unwrap()
            .0;
        assert_eq!(output["status"], "accepted");
        assert_eq!(output["state"], "pending");
        let proposal_path =
            directory.join(format!("{}.json", output["proposal_id"].as_str().unwrap()));
        let proposal: Value =
            serde_json::from_slice(&std::fs::read(proposal_path).unwrap()).unwrap();
        assert_eq!(proposal["state"], "pending");
        assert_eq!(server.bundle_sha256(), original_hash);
        let _ = std::fs::remove_dir_all(directory);
    }
}
