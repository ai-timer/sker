//! End-to-end Auto-Compile, hydration and Monorepo scope behaviour against real
//! temporary workspaces.

use flate2::Compression;
use flate2::write::GzEncoder;
use sker_compiler::{
    BundleCacheState, BundleFreshness, HydrationContext, LockFile, LockSource, MonorepoDiscoverer,
    RemoteSyncer, WorkspaceAutoCompiler, collect_scope_sources, compile_with_layers,
    evaluate_bundle_freshness, read_cached_bundle, sha256_hex,
};
use sker_schema::{
    AutoCompileOutcome, AutoCompilePolicy, CompileError, CompileRequest, MonorepoScope, RemoteLock,
    RemotePlaybookRef, RemotePlaybookSync, RuleSourceKind, WorkspaceDiscoverer,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Barrier,
    thread,
};
use tar::Builder;

const REPOSITORY_CONFIG_FILE: &str = ".sker.yaml";
const LOCK_FILE: &str = ".sker.lock";
const RULES_DIR: &str = ".sker/rules";
const BUNDLE_ARCHIVE_FILE: &str = "bundle.rkyv";
const BUNDLE_HASH_FILE: &str = "bundle.sha256";
const BUNDLE_FINGERPRINT_FILE: &str = "bundle.fingerprint";

fn workspace(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sker-workspace-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create workspace");
    fs::canonicalize(&root).expect("canonical workspace")
}

fn rule_yaml(rule_id: &str, severity: &str, overrides: &str) -> String {
    format!(
        "schema_version: sker.entry/v1\n\
         rule_id: {rule_id}\n\
         version: 1.0.0\n\
         title: Workspace integration rule\n\
         domain: test.workspace\n\
         description: Rule used by the workspace integration tests.\n\
         severity: {severity}\n\
         track: semantic\n\
         scope:\n\
         \x20 include_paths:\n\
         \x20   - \"**/*.go\"\n\
         signals:\n\
         \x20 - signal_id: fmt-printf-call\n\
         \x20   languages: [go]\n\
         \x20   description: A fmt.Printf call.\n\
         \x20   pattern: \"fmt.Printf($FMT, $$$ARGS)\"\n\
         exemptions: []\n\
         overrides:{overrides}\n\
         fixtures: []\n\
         lifecycle:\n\
         \x20 kind: ordinary\n\
         \x20 cooldown_hours: 24\n\
         consult:\n\
         \x20 synonyms: []\n\
         \x20 keywords: [workspace]\n\
         tags: []\n"
    )
}

fn write_rule(layer: &Path, name: &str, rule_id: &str, severity: &str, overrides: &str) {
    let rules = layer.join(RULES_DIR);
    fs::create_dir_all(&rules).expect("create rules dir");
    fs::write(rules.join(name), rule_yaml(rule_id, severity, overrides)).expect("write rule");
}

fn seed_repository(label: &str) -> (PathBuf, MonorepoScope) {
    let root = workspace(label);
    fs::create_dir_all(root.join(".git")).expect("git dir");
    fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("config");
    write_rule(&root, "rule.yaml", "test.workspace.rule", "WARN", " []");
    let scope = MonorepoDiscoverer
        .discover_scope(&root, None)
        .expect("scope");
    (root, scope)
}

fn auto_compiler(root: &Path) -> WorkspaceAutoCompiler {
    WorkspaceAutoCompiler::with_syncer(
        "0.3.0-test",
        RemoteSyncer::with_cache_dir(root.join("cache")),
    )
}

fn ensure_fresh(
    compiler: &WorkspaceAutoCompiler,
    scope: &MonorepoScope,
    policy: &AutoCompilePolicy,
) -> Result<AutoCompileOutcome, CompileError> {
    sker_schema::AutoCompiler::ensure_fresh_bundle(compiler, scope, policy)
}

fn snapshot_tracked(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let entries = fs::read_dir(current).expect("read dir");
        for entry in entries {
            let path = entry.expect("dir entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("relative path")
                .to_string_lossy()
                .replace('\\', "/");
            if relative == ".sker" || relative == "cache" || relative.starts_with(".sker/") {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.is_file() {
                out.insert(relative, fs::read(&path).expect("read file"));
            }
        }
    }

    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn bundle_temp_files(bundle_dir: &Path) -> Vec<String> {
    fs::read_dir(bundle_dir)
        .expect("read bundle dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

#[test]
fn concurrent_auto_compile_publishes_one_fresh_bundle() {
    let (root, scope) = seed_repository("concurrent");
    let barrier = Barrier::new(8);
    let outcomes: Vec<AutoCompileOutcome> = thread::scope(|scope_handle| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let barrier = &barrier;
                let scope = &scope;
                let root = root.clone();
                scope_handle.spawn(move || {
                    let compiler = auto_compiler(&root);
                    barrier.wait();
                    ensure_fresh(&compiler, scope, &AutoCompilePolicy::default())
                        .expect("auto compile")
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect()
    });

    assert!(
        outcomes.iter().any(|outcome| outcome.auto_compiled),
        "at least one thread must have published the bundle"
    );
    assert!(
        outcomes
            .iter()
            .all(|outcome| outcome.hydrated_remote_sources == 0)
    );

    let bundle_dir = scope.bundle_dir();
    assert_eq!(
        evaluate_bundle_freshness(&scope).expect("freshness"),
        BundleFreshness::Fresh
    );
    assert!(
        bundle_temp_files(&bundle_dir).is_empty(),
        "no temporary artifact may survive a completed Auto-Compile"
    );
    let bundle = match read_cached_bundle(&bundle_dir).expect("cached bundle") {
        BundleCacheState::Ready(bundle) => bundle,
        other => panic!("expected a ready bundle, got {other:?}"),
    };
    assert_eq!(bundle.rules.len(), 1);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn auto_compile_never_touches_git_tracked_projections() {
    let (root, scope) = seed_repository("projections");
    fs::write(root.join("AGENTS.md"), "hand written agents\n").expect("agents md");
    fs::write(root.join("CLAUDE.md"), "hand written claude\n").expect("claude md");
    let skill = root.join(".agents/skills/sker-test-workspace/SKILL.md");
    fs::create_dir_all(skill.parent().expect("skill parent")).expect("skill dir");
    fs::write(&skill, "hand written skill\n").expect("skill");
    let antigravity = root.join(".agent/rules/sker.md");
    fs::create_dir_all(antigravity.parent().expect("rules parent")).expect("rules dir");
    fs::write(&antigravity, "hand written rules\n").expect("rules");

    let before = snapshot_tracked(&root);
    let outcome = ensure_fresh(&auto_compiler(&root), &scope, &AutoCompilePolicy::default())
        .expect("auto compile");
    assert!(outcome.auto_compiled);
    assert_eq!(snapshot_tracked(&root), before);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn legacy_bundle_header_is_rebuilt_and_strict_mode_refuses() {
    let (root, scope) = seed_repository("legacy");
    let bundle_dir = scope.bundle_dir();
    let compiler = auto_compiler(&root);
    ensure_fresh(&compiler, &scope, &AutoCompilePolicy::default()).expect("initial compile");

    let bundle = match read_cached_bundle(&bundle_dir).expect("cached bundle") {
        BundleCacheState::Ready(bundle) => bundle,
        other => panic!("expected a ready bundle, got {other:?}"),
    };
    let legacy = sker_schema::archive_bundle(&bundle).expect("legacy payload");
    fs::write(bundle_dir.join(BUNDLE_ARCHIVE_FILE), legacy.as_slice()).expect("legacy archive");

    let strict = AutoCompilePolicy {
        enabled: false,
        allow_remote_hydration: false,
        mutate_projections: false,
    };
    let error = ensure_fresh(&compiler, &scope, &strict)
        .expect_err("strict mode must refuse to rebuild a legacy bundle");
    assert!(
        matches!(&error, CompileError::AutoCompileDisabled { reason } if reason.contains("SKER header")),
        "{error}"
    );
    assert!(error.to_string().contains("sker compile"));
    assert_eq!(
        sker_schema::BundleBinaryHeader::parse_prefix(
            &fs::read(bundle_dir.join(BUNDLE_ARCHIVE_FILE)).expect("archive")
        ),
        sker_schema::BundleHeaderStatus::LegacyOrMissing
    );

    let rebuilt = ensure_fresh(&compiler, &scope, &AutoCompilePolicy::default())
        .expect("default mode rebuilds the legacy bundle");
    assert!(rebuilt.auto_compiled);
    assert_eq!(
        evaluate_bundle_freshness(&scope).expect("freshness"),
        BundleFreshness::Fresh
    );

    let _ = fs::remove_dir_all(root);
}

fn build_playbook_archive() -> Vec<u8> {
    let manifest = "schema_version: sker.playbook/v1\n\
                    playbook_id: corp-governance\n\
                    rules:\n\
                    \x20 - rules/remote-rule.yaml\n";
    let rule = rule_yaml("remote.security-check", "BLOCK", " []");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut tar = Builder::new(&mut encoder);
        for (name, content) in [
            ("corp-governance-1.0.0/sker.yaml", manifest),
            (
                "corp-governance-1.0.0/rules/remote-rule.yaml",
                rule.as_str(),
            ),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, content.as_bytes())
                .expect("append archive entry");
        }
        tar.finish().expect("finish archive");
    }
    encoder.finish().expect("finish gzip")
}

fn write_remote_workspace(root: &Path, url: &str, archive_sha256: &str, content_sha256: &str) {
    fs::create_dir_all(root.join(".git")).expect("git dir");
    fs::write(
        root.join(REPOSITORY_CONFIG_FILE),
        format!(
            "extends:\n\
             \x20 - url: \"{url}\"\n\
             \x20   source_id: \"corp-governance\"\n\
             \x20   ref: \"v1.0.0\"\n"
        ),
    )
    .expect("config");
    let lock = LockFile {
        schema_version: "sker.sources/v1".into(),
        sources: vec![LockSource {
            kind: RuleSourceKind::CentralPlaybook,
            source_id: "corp-governance".into(),
            version: "v1.0.0".into(),
            path: "remote://corp-governance".into(),
            content_hash: content_sha256.to_string(),
            remote: Some(RemoteLock {
                url: url.to_string(),
                ref_name: Some("v1.0.0".into()),
                archive_sha256: archive_sha256.to_string(),
                content_sha256: content_sha256.to_string(),
            }),
        }],
    };
    fs::write(
        root.join(LOCK_FILE),
        serde_yaml_ng::to_string(&lock).expect("serialize lock"),
    )
    .expect("lock");
}

#[test]
fn fresh_clone_hydration_serves_from_cache_and_offline_reports_actionably() {
    let archive = build_playbook_archive();
    let archive_sha256 = sha256_hex(&archive);

    let probe_root = workspace("hydration-probe");
    let archive_path = probe_root.join("playbook.tar.gz");
    fs::write(&archive_path, &archive).expect("archive");
    let url = sker_schema::path_to_file_url(&archive_path);
    let reference = RemotePlaybookRef {
        source_id: "corp-governance".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url: url.clone(),
        ref_name: Some("v1.0.0".into()),
        token_env: None,
        version: Some("v1.0.0".into()),
        subpath: None,
    };
    let probe = RemoteSyncer::with_cache_dir(probe_root.join("probe-cache"))
        .sync(&reference)
        .expect("probe sync");
    assert_eq!(probe.archive_sha256, archive_sha256);

    let root = workspace("hydration");
    write_remote_workspace(&root, &url, &probe.archive_sha256, &probe.content_sha256);
    let lock_before = fs::read(root.join(LOCK_FILE)).expect("lock");
    let scope = MonorepoDiscoverer
        .discover_scope(&root, None)
        .expect("scope");

    let compiler = auto_compiler(&root);
    let hydrated = ensure_fresh(&compiler, &scope, &AutoCompilePolicy::default())
        .expect("hydrating auto compile");
    assert!(hydrated.auto_compiled);
    assert_eq!(hydrated.hydrated_remote_sources, 1);
    assert_eq!(fs::read(root.join(LOCK_FILE)).expect("lock"), lock_before);

    let cached = ensure_fresh(&compiler, &scope, &AutoCompilePolicy::default())
        .expect("second auto compile");
    assert!(!cached.auto_compiled);

    let bundle = match read_cached_bundle(&scope.bundle_dir()).expect("cached bundle") {
        BundleCacheState::Ready(bundle) => bundle,
        other => panic!("expected a ready bundle, got {other:?}"),
    };
    assert_eq!(bundle.rules.len(), 1);
    assert_eq!(bundle.rules[0].rule_id, "remote.security-check");

    // A clone whose cache is empty and whose network is unreachable must fail loudly.
    let offline_root = workspace("hydration-offline");
    write_remote_workspace(
        &offline_root,
        "https://127.0.0.1:1/playbook.tar.gz",
        &probe.archive_sha256,
        &probe.content_sha256,
    );
    let offline_scope = MonorepoDiscoverer
        .discover_scope(&offline_root, None)
        .expect("offline scope");
    let offline_compiler = auto_compiler(&offline_root);
    let error = ensure_fresh(
        &offline_compiler,
        &offline_scope,
        &AutoCompilePolicy::default(),
    )
    .expect_err("unreachable remote must fail");
    assert!(
        matches!(&error, CompileError::OfflineHydration { source_id, .. } if source_id == "corp-governance"),
        "{error}"
    );
    assert!(error.to_string().contains("sker sync"));
    assert!(
        !offline_scope
            .bundle_dir()
            .join(BUNDLE_ARCHIVE_FILE)
            .exists()
    );

    let disabled = AutoCompilePolicy {
        enabled: true,
        allow_remote_hydration: false,
        mutate_projections: false,
    };
    let refused = ensure_fresh(&offline_compiler, &offline_scope, &disabled)
        .expect_err("disabled hydration must fail");
    assert!(
        matches!(&refused, CompileError::OfflineHydration { detail, .. } if detail.contains("hydration is disabled")),
        "{refused}"
    );

    let _ = fs::remove_dir_all(probe_root);
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(offline_root);
}

#[test]
fn monorepo_subdirectory_inherits_ancestor_rules_and_cannot_weaken_them() {
    let root = workspace("monorepo");
    fs::create_dir_all(root.join(".git")).expect("git dir");
    fs::write(root.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("root config");
    write_rule(&root, "central.yaml", "shared.no-logging", "BLOCK", " []");

    let child = root.join("apps/web");
    fs::create_dir_all(&child).expect("child dir");
    fs::write(child.join(REPOSITORY_CONFIG_FILE), "extends: []\n").expect("child config");
    write_rule(
        &child,
        "child.yaml",
        "child.narrowed",
        "WARN",
        "\n  - target_rule_id: shared.no-logging\n    relation: supersedes\n    reason: local downgrade attempt",
    );

    let scope = MonorepoDiscoverer
        .discover_scope(&child, None)
        .expect("scope");
    assert_eq!(scope.git_root.as_deref(), Some(root.as_path()));
    assert_eq!(scope.active_root, child);
    assert_eq!(scope.config_chain.len(), 2);
    assert_eq!(scope.source_roots, vec![root.clone(), child.clone()]);

    let syncer = RemoteSyncer::with_cache_dir(root.join("cache"));
    let collected = collect_scope_sources(&scope, &HydrationContext::new(&syncer, false))
        .expect("scope sources");
    assert_eq!(collected.sources.len(), 2);
    assert!(collected.ancestor_source_ids.contains("repository@root"));
    assert_eq!(
        collected.source_roots.get("repository@apps/web"),
        Some(&child)
    );

    let request = CompileRequest {
        sources: collected.sources.clone(),
        compiler_version: "0.3.0-test".into(),
    };
    let error = compile_with_layers(
        &request,
        &collected.ancestor_source_ids,
        &collected.source_roots,
    )
    .expect_err("a descendant layer must not weaken an ancestor BLOCK rule");
    assert!(
        matches!(error, CompileError::CentralBlockDowngrade { .. }),
        "{error}"
    );

    let bundle_error = ensure_fresh(&auto_compiler(&root), &scope, &AutoCompilePolicy::default())
        .expect_err("auto compile must fail closed on the downgrade");
    assert!(
        matches!(bundle_error, CompileError::CentralBlockDowngrade { .. }),
        "{bundle_error}"
    );
    assert!(!scope.bundle_dir().join(BUNDLE_ARCHIVE_FILE).exists());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn min_version_guard_rejects_an_older_cli() {
    let root = workspace("min-version");
    fs::create_dir_all(root.join(".git")).expect("git dir");
    fs::write(
        root.join(REPOSITORY_CONFIG_FILE),
        "min_version: 9.9.9\nextends: []\n",
    )
    .expect("config");

    let scope = MonorepoDiscoverer
        .discover_scope(&root, None)
        .expect("scope");
    assert!(
        MonorepoDiscoverer
            .check_min_version(&scope, "9.9.9")
            .is_ok()
    );
    assert!(matches!(
        MonorepoDiscoverer.check_min_version(&scope, "0.3.0"),
        Err(CompileError::VersionMismatch { .. })
    ));

    let _ = fs::remove_dir_all(root);
}

#[test]
fn bundle_sidecars_are_published_next_to_the_archive() {
    let (root, scope) = seed_repository("sidecars");
    ensure_fresh(&auto_compiler(&root), &scope, &AutoCompilePolicy::default())
        .expect("auto compile");

    let bundle_dir = scope.bundle_dir();
    assert!(bundle_dir.join(BUNDLE_ARCHIVE_FILE).is_file());
    assert!(bundle_dir.join(BUNDLE_HASH_FILE).is_file());
    assert!(bundle_dir.join(BUNDLE_FINGERPRINT_FILE).is_file());
    assert!(bundle_dir.join(".compile.lock").is_file());

    let _ = fs::remove_dir_all(root);
}
