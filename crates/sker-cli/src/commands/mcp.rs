use super::support;
use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::Response,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use sker_mcp::{AuthConfig, SkerReadOnlyServer, write_tool_guard_middleware};
use sker_schema::RuleBundle;
use std::{net::IpAddr, path::Path, sync::Arc};

pub async fn run(
    repo: Option<&Path>,
    http: Option<&str>,
    token: Option<&str>,
    allowed_hosts: &[String],
    no_auto_compile: bool,
) -> Result<()> {
    let Some(bind_addr) = http else {
        if token.is_some() || !allowed_hosts.is_empty() {
            bail!("--token and --allowed-hosts require --http");
        }
        let scope = support::discover_scope(repo)?;
        support::check_min_version(&scope)?;
        let guard = support::freshness_guard(&scope, no_auto_compile);
        guard
            .ensure_fresh()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let rule_bundle = Arc::new(support::bundle_in_scope(&scope, None)?);
        let proposals_dir = scope.active_root.join(".sker/proposals");
        let server = sker_mcp::SkerServer::new(rule_bundle.as_ref().clone(), proposals_dir)
            .with_freshness(Arc::clone(&guard));
        return sker_mcp::serve_stdio(server).await;
    };

    let env_token = std::env::var("SKER_MCP_HTTP_TOKEN").ok();
    let token = token.or(env_token.as_deref());
    let mut hosts = Vec::new();
    if !is_loopback_host(bind_addr) {
        let host = bind_host(bind_addr)?;
        if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_unspecified()) {
            if allowed_hosts.is_empty() {
                bail!(
                    "binding to an unspecified address requires at least one --allowed-hosts value"
                );
            }
        } else {
            hosts.push(host);
        }
    }
    for host in ["127.0.0.1", "::1", "localhost"] {
        if !hosts.iter().any(|existing| existing == host) {
            hosts.push(host.to_string());
        }
    }
    hosts.extend(allowed_hosts.iter().cloned());
    let auth = AuthConfig::new(Some(hosts), token.map(str::to_owned));
    validate_bind_policy(bind_addr, &auth)?;

    // The network endpoint keeps the bundle it was started with: it never
    // rebuilds or writes to disk while serving requests.
    let (scope, _outcome) = support::prepare(repo, no_auto_compile)?;
    let rule_bundle = Arc::new(support::bundle_in_scope(&scope, None)?);
    let router = router(rule_bundle, auth);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;
    eprintln!("sker-mcp ready on http://{local_addr}/mcp");
    tokio::select! {
        result = axum::serve(listener, router) => result?,
        result = tokio::signal::ctrl_c() => result?,
    }
    Ok(())
}

fn router(bundle: Arc<RuleBundle>, auth: AuthConfig) -> Router {
    let mut config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    config.allowed_hosts = auth.allowed_hosts.clone();
    let service_bundle = bundle.clone();
    let service = StreamableHttpService::new(
        move || {
            Ok(SkerReadOnlyServer::new(service_bundle.clone())
                .with_capture_engine(Arc::new(sker_analyzer::RuleCapturer)))
        },
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new()
        .nest_service("/mcp", service.clone())
        .fallback_service(service)
        .layer(axum::middleware::from_fn(write_tool_guard_middleware))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(auth),
            auth_middleware,
        ))
}

fn validate_bind_policy(bind_addr: &str, auth: &AuthConfig) -> Result<()> {
    let has_token = auth
        .bearer_token
        .as_deref()
        .is_some_and(|token| !token.trim().is_empty());
    if has_token {
        return Ok(());
    }
    if !is_loopback_host(bind_addr) {
        bail!(
            "refusing to bind HTTP MCP server to non-loopback address '{bind_addr}' without bearer_token"
        );
    }
    if auth
        .allowed_hosts
        .iter()
        .any(|host| !is_loopback_host(host))
    {
        bail!("refusing to expose HTTP MCP server on non-loopback hosts without bearer_token");
    }
    Ok(())
}

async fn auth_middleware(
    State(config): State<Arc<AuthConfig>>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let headers = req.headers();
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return Err(StatusCode::FORBIDDEN);
    };
    let hostname = host_name(host);
    if !config
        .allowed_hosts
        .iter()
        .any(|allowed| host_name(allowed).eq_ignore_ascii_case(hostname))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if let Some(expected) = &config.bearer_token {
        let authorized = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| token == expected);
        if !authorized {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    Ok(next.run(req).await)
}

fn is_loopback_host(host: &str) -> bool {
    let hostname = host_name(host);
    hostname.eq_ignore_ascii_case("127.0.0.1")
        || hostname.eq_ignore_ascii_case("::1")
        || hostname.eq_ignore_ascii_case("localhost")
}

fn host_name(host: &str) -> &str {
    if let Some(stripped) = host.strip_prefix('[') {
        return stripped.split(']').next().unwrap_or(stripped);
    }
    if host.matches(':').count() == 1 {
        return host.split_once(':').map_or(host, |(host, _)| host);
    }
    host
}

fn bind_host(bind_addr: &str) -> Result<String> {
    if let Ok(addr) = bind_addr.parse::<std::net::SocketAddr>() {
        return Ok(addr.ip().to_string());
    }
    let host = bind_addr
        .rsplit_once(':')
        .map(|(host, _)| host.trim_matches(['[', ']']))
        .context("HTTP bind address must be host:port")?;
    if host.is_empty() {
        bail!("HTTP bind address must include a host");
    }
    Ok(host.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_bind_requires_a_token() {
        let auth = AuthConfig::new(None, None);
        assert!(validate_bind_policy("0.0.0.0:8080", &auth).is_err());
        let auth = AuthConfig::new(None, Some("secret".into()));
        assert!(validate_bind_policy("0.0.0.0:8080", &auth).is_ok());
    }

    #[test]
    fn loopback_bind_accepts_ipv4_and_ipv6_without_a_token() {
        let auth = AuthConfig::new(None, None);
        assert!(validate_bind_policy("127.0.0.1:0", &auth).is_ok());
        assert!(validate_bind_policy("[::1]:0", &auth).is_ok());
        assert_eq!(host_name("[::1]:8080"), "::1");
        assert_eq!(host_name("127.0.0.1:8080"), "127.0.0.1");
    }
}
