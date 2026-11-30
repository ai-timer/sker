//! Host validation and optional Bearer Token authentication middleware for HTTP MCP service.
use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub allowed_hosts: Vec<String>,
    pub bearer_token: Option<String>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            allowed_hosts: vec!["127.0.0.1".into(), "::1".into(), "localhost".into()],
            bearer_token: std::env::var("SKER_MCP_HTTP_TOKEN").ok(),
        }
    }
}

impl AuthConfig {
    pub fn new(allowed_hosts: Option<Vec<String>>, bearer_token: Option<String>) -> Self {
        Self {
            allowed_hosts: allowed_hosts
                .unwrap_or_else(|| vec!["127.0.0.1".into(), "::1".into(), "localhost".into()]),
            bearer_token: bearer_token.or_else(|| std::env::var("SKER_MCP_HTTP_TOKEN").ok()),
        }
    }

    pub fn is_loopback_host(host: &str) -> bool {
        let hostname = if let Some(stripped) = host.strip_prefix('[') {
            stripped.split(']').next().unwrap_or(stripped)
        } else {
            host.split(':').next().unwrap_or(host)
        };
        hostname.eq_ignore_ascii_case("127.0.0.1")
            || hostname.eq_ignore_ascii_case("::1")
            || hostname.eq_ignore_ascii_case("localhost")
    }

    pub fn is_loopback_only(&self) -> bool {
        !self.allowed_hosts.is_empty()
            && self.allowed_hosts.iter().all(|h| Self::is_loopback_host(h))
    }

    pub fn validate_bind_policy(&self, bind_addr: Option<&str>) -> Result<(), String> {
        let has_token = self
            .bearer_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
        if has_token {
            return Ok(());
        }
        if let Some(addr) = bind_addr
            && !Self::is_loopback_host(addr)
        {
            return Err(format!(
                "refusing to bind HTTP MCP server to non-loopback address '{addr}' without bearer_token"
            ));
        }
        if !self.is_loopback_only() {
            return Err(
                "refusing to expose HTTP MCP server on non-loopback hosts without bearer_token"
                    .into(),
            );
        }
        Ok(())
    }

    pub fn validate_host(&self, headers: &HeaderMap) -> bool {
        let Some(host_val) = headers.get(axum::http::header::HOST) else {
            return false;
        };
        let Ok(host_str) = host_val.to_str() else {
            return false;
        };
        // Strip port if present
        let hostname = if let Some(stripped) = host_str.strip_prefix('[') {
            // IPv6 [::1]:8080
            stripped.split(']').next().unwrap_or(stripped)
        } else {
            host_str.split(':').next().unwrap_or(host_str)
        };

        self.allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(hostname))
    }

    pub fn validate_token(&self, headers: &HeaderMap) -> bool {
        let Some(expected) = &self.bearer_token else {
            return true;
        };
        let Some(auth_val) = headers.get(axum::http::header::AUTHORIZATION) else {
            return false;
        };
        let Ok(auth_str) = auth_val.to_str() else {
            return false;
        };
        if let Some(token) = auth_str.strip_prefix("Bearer ") {
            token == expected
        } else {
            false
        }
    }
}

pub async fn auth_middleware(
    State(config): State<Arc<AuthConfig>>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if config.validate_bind_policy(None).is_err() {
        return Err(StatusCode::FORBIDDEN);
    }

    if !config.validate_host(req.headers()) {
        return Err(StatusCode::FORBIDDEN);
    }

    if !config.validate_token(req.headers()) {
        return Err(StatusCode::UNAUTHORIZED);
    }

    Ok(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn test_host_validation() {
        let config = AuthConfig::default();

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            HeaderValue::from_static("127.0.0.1:8080"),
        );
        assert!(config.validate_host(&headers));

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            HeaderValue::from_static("localhost"),
        );
        assert!(config.validate_host(&headers));

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            HeaderValue::from_static("attacker.com"),
        );
        assert!(!config.validate_host(&headers));

        let headers = HeaderMap::new();
        assert!(!config.validate_host(&headers));
    }

    #[test]
    fn test_bearer_token_validation() {
        let mut config = AuthConfig {
            bearer_token: Some("secret-token-123".into()),
            ..AuthConfig::default()
        };

        let mut headers = HeaderMap::new();
        assert!(!config.validate_token(&headers));

        headers.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_static("Bearer wrong"),
        );
        assert!(!config.validate_token(&headers));

        headers.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_static("Bearer secret-token-123"),
        );
        assert!(config.validate_token(&headers));

        // When token is None, any request passes token validation
        config.bearer_token = None;
        let empty_headers = HeaderMap::new();
        assert!(config.validate_token(&empty_headers));
    }

    #[test]
    fn test_bind_policy_fail_closed() {
        let loopback_no_token = AuthConfig {
            allowed_hosts: vec!["127.0.0.1".into(), "localhost".into()],
            bearer_token: None,
        };
        assert!(loopback_no_token.validate_bind_policy(None).is_ok());
        assert!(
            loopback_no_token
                .validate_bind_policy(Some("127.0.0.1:8080"))
                .is_ok()
        );
        assert!(
            loopback_no_token
                .validate_bind_policy(Some("0.0.0.0:8080"))
                .is_err()
        );

        let non_loopback_no_token = AuthConfig {
            allowed_hosts: vec!["0.0.0.0".into()],
            bearer_token: None,
        };
        assert!(non_loopback_no_token.validate_bind_policy(None).is_err());

        let non_loopback_with_token = AuthConfig {
            allowed_hosts: vec!["0.0.0.0".into()],
            bearer_token: Some("strong-token".into()),
        };
        assert!(
            non_loopback_with_token
                .validate_bind_policy(Some("0.0.0.0:8080"))
                .is_ok()
        );
    }
}
