use axum::Router;
use serde_json::json;
use sker_mcp::{AuthConfig, create_http_router};
use sker_schema::{
    BundleMetadata, RuleBundle, RuleEntry, RuleSourceKind, SourceLock, compute_bundle_sha256,
};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn sample_bundle() -> Arc<RuleBundle> {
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
    let hash =
        compute_bundle_sha256(std::slice::from_ref(&lock), std::slice::from_ref(&rule)).unwrap();
    Arc::new(RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: hash.clone(),
        bundle_sha256: hash,
        sources: vec![lock],
        rules: vec![rule],
        metadata: BundleMetadata {
            created_at: "2026-11-25T00:00:00Z".parse().unwrap(),
            compiler_version: "test".into(),
        },
    })
}

async fn spawn_test_server(app: Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn send_request(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    host: &str,
    auth_header: Option<&str>,
    body: &str,
) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(token) = auth_header {
        req.push_str(&format!("Authorization: {token}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut buf = vec![0u8; 8192];
    let n = stream.read(&mut buf).await.unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]).to_string();
    let status_line = resp.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    (status, resp)
}

#[tokio::test]
async fn test_http_endpoint_serves_readonly_tools_and_rejects_write_tools() {
    let bundle = sample_bundle();
    let auth = AuthConfig {
        allowed_hosts: vec!["127.0.0.1".into(), "localhost".into()],
        bearer_token: None,
    };
    let app = create_http_router(bundle, auth);
    let addr = spawn_test_server(app).await;

    // 1. Initialize
    let init_body = json!({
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

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &init_body).await;
    assert_eq!(status, 200);

    // 2. Readonly tool: sker_consult
    let consult_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "sker_consult",
            "arguments": {
                "intent": "fmt printf",
                "paths": ["services/api/main.go"]
            }
        }
    })
    .to_string();

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &consult_body).await;
    assert_eq!(status, 200);

    // 3. Write tool: sker_attest over HTTP returns 405 Method Not Allowed
    let attest_body = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "sker_attest",
            "arguments": {}
        }
    })
    .to_string();

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &attest_body).await;
    assert_eq!(status, 405);

    // 4. Write tool: sker_propose over HTTP returns 405 Method Not Allowed
    let propose_body = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "sker_propose",
            "arguments": {}
        }
    })
    .to_string();

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &propose_body).await;
    assert_eq!(status, 405);

    // 5. Write tool: sker_capture over HTTP returns 405 Method Not Allowed
    let capture_body = json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "sker_capture",
            "arguments": {}
        }
    })
    .to_string();

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &capture_body).await;
    assert_eq!(status, 405);

    // 6. JSON-RPC Batch containing a write tool returns 405 Method Not Allowed
    let batch_body = json!([
        {
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "sker_consult",
                "arguments": {
                    "intent": "fmt printf",
                    "paths": ["services/api/main.go"]
                }
            }
        },
        {
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "sker_attest",
                "arguments": {}
            }
        }
    ])
    .to_string();

    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, &batch_body).await;
    assert_eq!(status, 405);
}

#[tokio::test]
async fn test_http_auth_and_host_validation() {
    let bundle = sample_bundle();
    let auth = AuthConfig {
        allowed_hosts: vec!["127.0.0.1".into()],
        bearer_token: Some("secret-token-xyz".into()),
    };
    let app = create_http_router(bundle, auth);
    let addr = spawn_test_server(app).await;

    // Unauthorized host -> 403 Forbidden
    let (status, _) = send_request(
        addr,
        "POST",
        "/mcp",
        "evil.com",
        Some("Bearer secret-token-xyz"),
        "{}",
    )
    .await;
    assert_eq!(status, 403);

    // Missing token -> 401 Unauthorized
    let (status, _) = send_request(addr, "POST", "/mcp", "127.0.0.1", None, "{}").await;
    assert_eq!(status, 401);

    // Invalid token -> 401 Unauthorized
    let (status, _) = send_request(
        addr,
        "POST",
        "/mcp",
        "127.0.0.1",
        Some("Bearer wrong-token"),
        "{}",
    )
    .await;
    assert_eq!(status, 401);

    // Correct token and host -> 200 OK
    let init_body = json!({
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

    let (status, _) = send_request(
        addr,
        "POST",
        "/mcp",
        "127.0.0.1",
        Some("Bearer secret-token-xyz"),
        &init_body,
    )
    .await;
    assert_eq!(status, 200);
}
