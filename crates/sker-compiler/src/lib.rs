//! Offline compiler for locked Sker rule sources.
pub mod auto_compile;
mod bundle;
pub mod cache;
mod fixtures;
mod merge;
pub mod monorepo;
pub mod presets;
mod projections;
mod publish;
pub mod remote;
pub mod sources;

pub use auto_compile::{
    BundleFreshness, FingerprintSidecar, WorkspaceAutoCompiler, compute_source_fingerprint,
    evaluate_bundle_freshness, fingerprint_path, read_fingerprint, write_bundle_artifacts,
};
pub use bundle::{
    Compiler, compile, compile_repository_rules, compile_with_layers, compile_with_source_roots,
};
pub use cache::{BundleCacheState, default_cache_dir, prune_cache_dirs, read_cached_bundle};
pub use fixtures::validate_fixtures;
pub use monorepo::{
    MonorepoDiscoverer, ScopeSources, collect_scope_sources, resolve_scope_version_constraint,
};
pub use presets::{
    EmbeddedPresetCatalog, PresetPackDetails, PresetRuleDetails, import_from_source,
};
pub use projections::{
    Projection, detect_projection_drift, project_guidance, read_configured_agents,
    write_projections,
};
pub use publish::{publish_bundle, write_bundle_archive};
pub use remote::{
    HydrationContext, RemoteSyncer, ensure_locked_remote_cached, resolve_archive_url, unpack_tar_gz,
};
pub use sker_schema::{
    AutoCompiler, BundleCompiler, PresetCatalog, RemotePlaybookSync, WorkspaceDiscoverer,
};
pub use sources::{
    LockFile, LockSource, load_federated_sources, load_playbook, load_sources, sha256_hex,
};
