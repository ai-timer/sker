//! Injected bundle freshness guard.
//!
//! `sker-mcp` never depends on `sker-compiler`: the CLI injects the `sker-schema`
//! `AutoCompiler` / `WorkspaceDiscoverer` trait objects, so MCP tools and host
//! hooks observe the same self-healing bundle as the CLI commands.

use sker_schema::{
    AutoCompileOutcome, AutoCompilePolicy, AutoCompiler, CompileError, MonorepoScope, RuleBundle,
    WorkspaceDiscoverer,
};
use std::{path::Path, sync::Arc};

/// Keeps the active workspace bundle fresh for MCP tools and host hooks.
#[derive(Clone)]
pub struct BundleFreshnessGuard {
    compiler: Arc<dyn AutoCompiler>,
    discoverer: Arc<dyn WorkspaceDiscoverer>,
    scope: MonorepoScope,
    policy: AutoCompilePolicy,
    cli_version: String,
}

impl std::fmt::Debug for BundleFreshnessGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleFreshnessGuard")
            .field("active_root", &self.scope.active_root)
            .field("policy", &self.policy)
            .field("cli_version", &self.cli_version)
            .finish()
    }
}

impl BundleFreshnessGuard {
    pub fn new(
        compiler: Arc<dyn AutoCompiler>,
        discoverer: Arc<dyn WorkspaceDiscoverer>,
        scope: MonorepoScope,
        policy: AutoCompilePolicy,
        cli_version: impl Into<String>,
    ) -> Self {
        Self {
            compiler,
            discoverer,
            scope,
            policy,
            cli_version: cli_version.into(),
        }
    }

    pub fn scope(&self) -> &MonorepoScope {
        &self.scope
    }

    pub fn active_root(&self) -> &Path {
        &self.scope.active_root
    }

    /// Enforces the `min_version` guard and rebuilds the bundle when it is stale.
    pub fn ensure_fresh(&self) -> Result<AutoCompileOutcome, CompileError> {
        self.discoverer
            .check_min_version(&self.scope, &self.cli_version)?;
        self.compiler.ensure_fresh_bundle(&self.scope, &self.policy)
    }

    pub fn load_bundle(&self) -> Result<RuleBundle, CompileError> {
        sker_schema::load_verified_bundle(&self.scope.active_root)
    }
}
