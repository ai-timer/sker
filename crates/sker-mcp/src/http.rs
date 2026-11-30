//! Stateless Streamable HTTP MCP server mounted on axum 0.8 with NeverSessionManager.
pub mod auth;
pub mod routes;

use axum::Router;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use sker_schema::RuleBundle;
use std::sync::Arc;

pub use auth::{AuthConfig, auth_middleware};
pub use routes::{READONLY_TOOLS, SkerReadOnlyServer, WRITE_TOOLS, write_tool_guard_middleware};

/// Constructs the axum Router configured with stateless StreamableHttpService.
///
/// Features:
/// - `NeverSessionManager` (no session state retained)
/// - `legacy_session_mode: false` (stateless per SEP-2567)
/// - `json_response: true` (prefer JSON responses)
/// - Host header validation (`allowed_hosts`, default loopback only)
/// - Optional Bearer Token authentication (`SKER_MCP_HTTP_TOKEN`)
/// - Read-only tool restriction (write tools return 405 Method Not Allowed)
pub fn create_http_router(bundle: Arc<RuleBundle>, auth_config: AuthConfig) -> Router {
    let mut config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    config.allowed_hosts = auth_config.allowed_hosts.clone();

    let bundle_clone = bundle.clone();
    let service = StreamableHttpService::new(
        move || Ok(SkerReadOnlyServer::new(bundle_clone.clone())),
        Arc::new(NeverSessionManager::default()),
        config,
    );

    let auth_arc = Arc::new(auth_config);

    Router::new()
        .nest_service("/mcp", service.clone())
        .fallback_service(service)
        .layer(axum::middleware::from_fn(write_tool_guard_middleware))
        .layer(axum::middleware::from_fn_with_state(
            auth_arc,
            auth_middleware,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sker_schema::{BundleMetadata, RuleSourceKind, SourceLock};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn dummy_bundle() -> Arc<RuleBundle> {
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
                created_at: "2026-11-25T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        })
    }

    #[tokio::test]
    async fn test_http_service_stateless_mount_and_initialize() {
        let bundle = dummy_bundle();
        let auth_config = AuthConfig {
            allowed_hosts: vec!["127.0.0.1".into(), "localhost".into()],
            bearer_token: None,
        };
        let app = create_http_router(bundle, auth_config);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2026-07-28",
                "capabilities": {},
                "clientInfo": {
                    "name": "test-client",
                    "version": "1.0.0"
                }
            }
        })
        .to_string();

        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(req.as_bytes()).await.unwrap();

        let mut buf = vec![0u8; 4096];
        let n = stream.read(&mut buf).await.unwrap();
        let resp = String::from_utf8_lossy(&buf[..n]);
        assert!(resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200"));
    }
}
