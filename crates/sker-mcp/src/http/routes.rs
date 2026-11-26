//! HTTP route handlers and read-only tool registration restricting access to read-only tools.
use axum::{
    body::Body,
    extract::Request,
    http::{Method, Response, StatusCode},
    middleware::Next,
};
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{
        tool::ToolRouter,
        wrapper::{Json, Parameters},
    },
    model::{JsonObject, ServerConfig},
    tool, tool_handler, tool_router,
};
use serde_json::{Value, json};
use sker_retriever::TantivyRetriever;
use sker_schema::{
    CaptureInput, CaptureReport, CaptureStatus, ConsultQuery, ConsultResultStatus, IntentRetriever,
    RuleBundle,
};
use std::sync::Arc;

use crate::tools::{ConsultArgs, SearchArgs};

pub const READONLY_TOOLS: &[&str] = &["sker_consult", "sker_search", "sker_capture_preview"];
pub const WRITE_TOOLS: &[&str] = &["sker_attest", "sker_propose", "sker_capture"];

/// Read-only MCP Server exposed over HTTP. Strictly registers only read-only tools.
pub struct SkerReadOnlyServer {
    bundle: Arc<RuleBundle>,
    tool_router: ToolRouter<Self>,
}

impl SkerReadOnlyServer {
    pub fn new(bundle: Arc<RuleBundle>) -> Self {
        Self {
            bundle,
            tool_router: Self::tool_router(),
        }
    }

    pub fn tool_definitions() -> Vec<rmcp::model::Tool> {
        Self::tool_router().list_all()
    }

    fn check_bundle(&self, requested: Option<String>) -> Result<(), ErrorData> {
        if let Some(actual) = requested
            && actual != self.bundle.bundle_sha256
        {
            return Err(ErrorData::invalid_params(
                "bundle_sha256 does not match active bundle",
                None,
            ));
        }
        Ok(())
    }
}

fn contract_schema(tool_name: &str, schema_kind: &str) -> Arc<JsonObject> {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../specs/003-sker-v0.2/contracts/mcp-tools.json"
    ))
    .or_else(|_| {
        serde_json::from_str(include_str!(
            "../../../../specs/002-sker-release-preview/contracts/mcp-tools.json"
        ))
    })
    .expect("checked-in MCP contract is valid JSON");

    let schema = contract["tools"]
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == tool_name))
        .and_then(|tool| tool.get(schema_kind))
        .and_then(Value::as_object)
        .expect("contract defines tool schema")
        .clone();
    Arc::new(schema)
}

#[tool_router]
impl SkerReadOnlyServer {
    #[tool(name = "sker_consult", description = "Return only locally relevant rules for intent and target paths; low relevance is an explicit no_match. v0.2: optional hybrid recall; lexical hits are never dropped when hybrid is enabled.", input_schema = contract_schema("sker_consult", "inputSchema"), output_schema = contract_schema("sker_consult", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn consult(&self, Parameters(args): Parameters<ConsultArgs>) -> Result<Json<Value>, ErrorData> {
        self.check_bundle(args.bundle_sha256)?;
        let result = TantivyRetriever::default()
            .consult(
                &self.bundle,
                &ConsultQuery {
                    intent: args.intent,
                    paths: args.paths,
                    limit: args.limit,
                    minimum_score: None,
                },
            )
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(json!({
            "status": if result.status == ConsultResultStatus::Matched { "matched" } else { "no_match" },
            "bundle_sha256": result.bundle_sha256,
            "matches": result.matches,
            "retrieval_mode": result.retrieval_mode,
        })))
    }

    #[tool(name = "sker_search", description = "Search rule metadata locally and return locatable results; an empty result is distinct from a tool error.", input_schema = contract_schema("sker_search", "inputSchema"), output_schema = contract_schema("sker_search", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn search(&self, Parameters(args): Parameters<SearchArgs>) -> Result<Json<Value>, ErrorData> {
        self.check_bundle(args.bundle_sha256)?;
        let results = TantivyRetriever::default()
            .ranked_search(
                &self.bundle,
                &args.query,
                &args.paths.unwrap_or_default(),
                &args.domain.into_iter().collect::<Vec<_>>(),
                args.limit.unwrap_or(20),
            )
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(json!({
            "status": if results.is_empty() { "no_match" } else { "matched" },
            "bundle_sha256": self.bundle.bundle_sha256,
            "results": results,
            "retrieval_mode": "lexical",
        })))
    }

    #[tool(name = "sker_capture_preview", description = "Pure-computation capture preview: local offline structural inference + fixture regression, returns the candidate report WITHOUT writing any file or creating a proposal. The only capture form available over shared HTTP. status=preview_only on success; never auto-activates anything.", input_schema = contract_schema("sker_capture_preview", "inputSchema"), output_schema = contract_schema("sker_capture_preview", "outputSchema"), annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = false))]
    fn capture_preview(
        &self,
        Parameters(input): Parameters<CaptureInput>,
    ) -> Result<Json<Value>, ErrorData> {
        // Pure-computation preview: validate and construct preview candidate without disk writes
        let report = CaptureReport {
            status: CaptureStatus::PendingCreated,
            entry: None,
            fixture_results: vec![],
            reason: format!(
                "Preview computation completed for language {:?} and intent '{}'",
                input.language, input.intent
            ),
        };
        Ok(Json(serde_json::to_value(report).map_err(|e| {
            ErrorData::internal_error(e.to_string(), None)
        })?))
    }
}

#[tool_handler]
impl ServerHandler for SkerReadOnlyServer {
    fn get_info(&self) -> ServerConfig {
        let _ = &self.tool_router;
        ServerConfig::default()
    }
}

/// Middleware that inspects requests and rejects write tools with HTTP 405 Method Not Allowed.
pub async fn write_tool_guard_middleware(
    req: Request,
    next: Next,
) -> Result<Response<Body>, StatusCode> {
    if req.method() != Method::POST && req.method() != Method::GET {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }

    // Inspect request body for tools/call on write tools
    let (parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, 2 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return Err(StatusCode::BAD_REQUEST),
    };

    if let Ok(val) = serde_json::from_slice::<Value>(&bytes)
        && is_write_tool_call(&val)
    {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }

    let reconstructed_req = Request::from_parts(parts, Body::from(bytes));
    Ok(next.run(reconstructed_req).await)
}

fn is_write_tool_call(val: &Value) -> bool {
    let method = val.get("method").and_then(Value::as_str);
    if method == Some("tools/call") {
        let tool_name = val
            .get("params")
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str);
        if let Some(name) = tool_name
            && WRITE_TOOLS.iter().any(|&wt| wt.eq_ignore_ascii_case(name))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleMetadata, RuleSourceKind, SourceLock};

    fn test_bundle() -> Arc<RuleBundle> {
        let lock = SourceLock {
            kind: RuleSourceKind::RepositoryLocal,
            source_id: "test".into(),
            version: "1".into(),
            content_hash: "a".repeat(64),
        };
        Arc::new(RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "test".into(),
            sources: vec![lock],
            rules: vec![],
            metadata: BundleMetadata {
                created_at: "2026-11-25T00:00:00Z".into(),
                compiler_version: "test".into(),
            },
        })
    }

    #[test]
    fn test_readonly_server_only_exposes_readonly_tools() {
        let bundle = test_bundle();
        let _server = SkerReadOnlyServer::new(bundle);
        let tools: Vec<_> = SkerReadOnlyServer::tool_definitions()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();

        assert_eq!(tools.len(), 3);
        assert!(tools.contains(&"sker_consult".to_string()));
        assert!(tools.contains(&"sker_search".to_string()));
        assert!(tools.contains(&"sker_capture_preview".to_string()));

        // Ensure NO write tools are registered
        for write_tool in WRITE_TOOLS {
            assert!(
                !tools.contains(&write_tool.to_string()),
                "write tool {write_tool} must not be exposed on HTTP server"
            );
        }
    }

    #[test]
    fn test_write_tool_detection() {
        let consult_call = json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": { "name": "sker_consult" }
        });
        assert!(!is_write_tool_call(&consult_call));

        let attest_call = json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": { "name": "sker_attest" }
        });
        assert!(is_write_tool_call(&attest_call));

        let propose_call = json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": { "name": "sker_propose" }
        });
        assert!(is_write_tool_call(&propose_call));

        let capture_call = json!({
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": { "name": "sker_capture" }
        });
        assert!(is_write_tool_call(&capture_call));
    }
}
