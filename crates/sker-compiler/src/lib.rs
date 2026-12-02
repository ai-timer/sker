//! Offline compiler for locked Sker rule sources.
mod bundle;
pub mod cache;
mod fixtures;
mod merge;
pub mod presets;
mod projections;
mod publish;
pub mod remote;
pub mod sources;

pub use bundle::{Compiler, compile, compile_repository_rules, compile_with_source_roots};
pub use cache::{default_cache_dir, prune_cache_dirs};
pub use fixtures::validate_fixtures;
pub use presets::{
    EmbeddedPresetCatalog, PresetPackDetails, PresetRuleDetails, import_from_source,
};
pub use projections::{Projection, project_guidance, write_projections};
pub use publish::{publish_bundle, write_bundle_archive};
pub use remote::{RemoteSyncer, resolve_archive_url, unpack_tar_gz};
pub use sker_schema::{BundleCompiler, PresetCatalog, RemotePlaybookSync};
pub use sources::{
    LockFile, LockSource, load_federated_sources, load_playbook, load_sources, sha256_hex,
};
