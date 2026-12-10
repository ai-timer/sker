use crate::merge::{merge, merge_layered};
use sker_schema::{
    BundleMetadata, CompileError, CompileRequest, RuleBundle, Timestamp, compute_bundle_sha256,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Stateless compiler implementing the schema crate's canonical boundary trait.
#[derive(Debug, Default, Clone, Copy)]
pub struct Compiler;
impl sker_schema::BundleCompiler for Compiler {
    fn compile(&self, request: &CompileRequest) -> Result<RuleBundle, CompileError> {
        compile(request)
    }
}
pub fn compile(request: &CompileRequest) -> Result<RuleBundle, CompileError> {
    compile_with_source_roots(request, &BTreeMap::new())
}

pub fn compile_with_source_roots(
    request: &CompileRequest,
    source_roots: &BTreeMap<String, PathBuf>,
) -> Result<RuleBundle, CompileError> {
    let (sources, rules) = merge(&request.sources, true, source_roots)?;
    build_bundle(sources, rules, &request.compiler_version)
}

/// Compiles a bundle whose sources may span several Monorepo layers.
///
/// `ancestor_source_ids` marks sources contributed by ancestor layers, whose
/// `BLOCK` rules may not be weakened or exempted by descendant layers.
pub fn compile_with_layers(
    request: &CompileRequest,
    ancestor_source_ids: &BTreeSet<String>,
    source_roots: &BTreeMap<String, PathBuf>,
) -> Result<RuleBundle, CompileError> {
    let (sources, rules) =
        merge_layered(&request.sources, ancestor_source_ids, true, source_roots)?;
    build_bundle(sources, rules, &request.compiler_version)
}

fn build_bundle(
    sources: Vec<sker_schema::SourceLock>,
    rules: Vec<sker_schema::RuleEntry>,
    compiler_version: &str,
) -> Result<RuleBundle, CompileError> {
    let hash = compute_bundle_sha256(&sources, &rules)?;
    let bundle = RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: hash.clone(),
        bundle_sha256: hash,
        sources,
        rules,
        metadata: BundleMetadata {
            created_at: Timestamp::from_unix_secs(0).expect("unix epoch is valid"),
            compiler_version: compiler_version.to_string(),
        },
    };
    bundle.validate()?;
    Ok(bundle)
}

pub fn compile_repository_rules(
    rules: Vec<sker_schema::RuleEntry>,
    compiler_version: String,
) -> Result<RuleBundle, CompileError> {
    crate::fixtures::validate_fixtures(&rules)?;
    let content_hash = sker_schema::compute_bundle_sha256(&[], &rules)?;
    let lock = sker_schema::SourceLock {
        kind: sker_schema::RuleSourceKind::RepositoryLocal,
        source_id: "repository".into(),
        version: "working-tree".into(),
        content_hash,
    };
    let request = CompileRequest {
        sources: vec![sker_schema::RuleSource { lock, rules }],
        compiler_version,
    };
    compile(&request)
}
