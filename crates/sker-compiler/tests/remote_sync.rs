use flate2::Compression;
use flate2::write::GzEncoder;
use sker_compiler::{LockFile, LockSource, RemoteSyncer, load_federated_sources, sha256_hex};
use sker_schema::{RemoteLock, RemotePlaybookRef, RemotePlaybookSync, RuleSourceKind, SyncError};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tar::Builder;

fn build_mock_tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut tar = Builder::new(&mut enc);
        for (name, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, *name, *content).unwrap();
        }
        tar.finish().unwrap();
    }
    enc.finish().unwrap()
}

/// Simple single-threaded or scoped mock HTTP server for testing.
struct MockHttpServer {
    port: u16,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockHttpServer {
    fn try_start(response_bytes: Vec<u8>, status_code: u16) -> Option<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let _ = listener.set_nonblocking(true);
        let port = listener.local_addr().ok()?.port();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);

        let handle = thread::spawn(move || {
            while !shutdown_clone.load(Ordering::Relaxed) {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req_buf = [0u8; 2048];
                    let _ = stream.read(&mut req_buf);

                    let header = format!(
                        "HTTP/1.1 {} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        status_code,
                        response_bytes.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&response_bytes);
                    let _ = stream.flush();
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
        });

        Some(Self {
            port,
            shutdown,
            handle: Some(handle),
        })
    }

    fn stop(mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn sample_playbook_bytes() -> Vec<u8> {
    let manifest = r#"schema_version: sker.playbook/v1
playbook_id: corp-governance
rules:
  - rules/remote-rule.yaml
"#;

    let rule = r#"schema_version: sker.entry/v1
rule_id: remote.security-check
version: 1.0.0
title: Remote security check rule
domain: security.remote
description: Rule distributed from remote playbook.
rationale: Enforce company-wide remote policy.
severity: BLOCK
track: deterministic
scope:
  include_paths:
    - "**/*.rs"
signals:
  - signal_id: remote-signal
    languages: [rust]
    description: Remote check
    pattern: "unsafe"
exemptions: []
overrides: []
fixtures:
  - fixture_id: pos
    polarity: positive
    path: fixtures/pos.rs
    expected: trigger
  - fixture_id: neg
    polarity: negative
    path: fixtures/neg.rs
    expected: no_trigger
compliant_alternatives:
  - "Use safe Rust"
lifecycle:
  kind: ordinary
  cooldown_hours: 24
consult:
  synonyms: ["remote", "security"]
  keywords: ["remote"]
tags: ["remote"]
"#;

    let pos = "fn main() { unsafe { } }\n";
    let neg = "fn main() { println!(\"safe\"); }\n";

    build_mock_tar_gz(&[
        ("corp-governance-1.0.0/sker.yaml", manifest.as_bytes()),
        (
            "corp-governance-1.0.0/rules/remote-rule.yaml",
            rule.as_bytes(),
        ),
        ("corp-governance-1.0.0/fixtures/pos.rs", pos.as_bytes()),
        ("corp-governance-1.0.0/fixtures/neg.rs", neg.as_bytes()),
    ])
}

/// Helper that provides either an HTTP URL (if mock server works) or file:// archive URL.
fn test_source_url(
    archive_bytes: &[u8],
    temp_dir: &std::path::Path,
) -> (String, Option<MockHttpServer>) {
    let archive_path = temp_dir.join("playbook.tar.gz");
    fs::write(&archive_path, archive_bytes).unwrap();

    if let Some(server) = MockHttpServer::try_start(archive_bytes.to_vec(), 200) {
        // Test whether connecting to localhost is permitted by the environment
        if ureq::get(&format!("http://127.0.0.1:{}/playbook.tar.gz", server.port))
            .call()
            .is_ok()
        {
            return (
                format!("http://127.0.0.1:{}/playbook.tar.gz", server.port),
                Some(server),
            );
        }
        server.stop();
    }

    (sker_schema::path_to_file_url(&archive_path), None)
}

#[test]
fn test_remote_sync_success_and_caching() {
    let archive_bytes = sample_playbook_bytes();
    let expected_archive_sha256 = sha256_hex(&archive_bytes);

    let unique_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("sker_remote_test_{unique_id}"));
    let cache_dir = temp_dir.join("cache");
    fs::create_dir_all(&cache_dir).unwrap();

    let (url, server) = test_source_url(&archive_bytes, &temp_dir);

    let syncer = RemoteSyncer::with_cache_dir(&cache_dir);

    let source = RemotePlaybookRef {
        source_id: "corp-governance".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url,
        ref_name: Some("v1.0.0".into()),
        token_env: None,
        version: Some("v1.0.0".into()),
        subpath: None,
    };

    let report = syncer.sync(&source).unwrap();
    assert_eq!(report.source_id, "corp-governance");
    assert_eq!(report.archive_sha256, expected_archive_sha256);
    assert!(!report.content_sha256.is_empty());
    assert!(report.cached_path.exists());
    assert!(report.cached_path.join("sker.yaml").exists());
    assert!(report.cached_path.join("manifest.json").exists());

    // Verify cached metadata matches
    let cached_meta = syncer.verify_cached(&source).unwrap();
    assert_eq!(cached_meta.archive_sha256, expected_archive_sha256);
    assert_eq!(cached_meta.content_sha256, report.content_sha256);

    // Corrupted cache fails closed
    fs::write(report.cached_path.join("sker.yaml"), "tampered: true").unwrap();
    let corrupted_verify = syncer.verify_cached(&source);
    assert!(matches!(
        corrupted_verify,
        Err(SyncError::ArchiveIntegrity { .. })
    ));

    if let Some(s) = server {
        s.stop();
    }
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_remote_sync_token_auth_handling() {
    let archive_bytes = sample_playbook_bytes();
    let unique_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("sker_cache_auth_{unique_id}"));
    fs::create_dir_all(&temp_dir).unwrap();

    let (url, server) = test_source_url(&archive_bytes, &temp_dir);
    let cache_dir = temp_dir.join("cache");
    let syncer = RemoteSyncer::with_cache_dir(&cache_dir);

    // Missing token environment variable -> fails with AuthFailed
    let source_missing_env = RemotePlaybookRef {
        source_id: "protected-source".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url: url.clone(),
        ref_name: None,
        token_env: Some("NON_EXISTENT_SKER_TOKEN_ENV_12345".into()),
        version: None,
        subpath: None,
    };

    let err = syncer.sync(&source_missing_env).unwrap_err();
    assert!(matches!(err, SyncError::AuthFailed { .. }));

    // Valid token in environment -> succeeds
    let token_var = format!("SKER_TEST_TOKEN_{unique_id}");
    unsafe { std::env::set_var(&token_var, "secret-token-xyz") };

    let source_with_token = RemotePlaybookRef {
        source_id: "protected-source".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url,
        ref_name: None,
        token_env: Some(token_var.clone()),
        version: None,
        subpath: None,
    };

    let report = syncer.sync(&source_with_token).unwrap();
    assert_eq!(report.source_id, "protected-source");

    unsafe { std::env::remove_var(&token_var) };
    if let Some(s) = server {
        s.stop();
    }
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_offline_fallback_with_locked_cache() {
    let archive_bytes = sample_playbook_bytes();
    let unique_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let repo_dir = std::env::temp_dir().join(format!("sker_offline_test_{unique_id}"));
    let cache_dir = repo_dir.join("cache");
    fs::create_dir_all(&repo_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();

    // Set SKER_CACHE_DIR to isolate tests
    unsafe { std::env::set_var("SKER_CACHE_DIR", &cache_dir) };

    let (url, server) = test_source_url(&archive_bytes, &repo_dir);

    let syncer = RemoteSyncer::with_cache_dir(cache_dir.join("playbooks"));

    let source = RemotePlaybookRef {
        source_id: "corp-governance".into(),
        kind: RuleSourceKind::CentralPlaybook,
        url: url.clone(),
        ref_name: Some("v1.0.0".into()),
        token_env: None,
        version: Some("v1.0.0".into()),
        subpath: None,
    };

    // 1. Initial sync
    let sync_report = syncer.sync(&source).unwrap();

    // Write .sker.yaml and .sker.lock in repo_dir
    let config_content = format!(
        r#"extends:
  - url: "{}"
    source_id: "corp-governance"
    ref: "v1.0.0"
"#,
        source.url
    );
    fs::write(repo_dir.join(".sker.yaml"), config_content).unwrap();

    let lock_file = LockFile {
        schema_version: "sker.sources/v1".into(),
        sources: vec![LockSource {
            kind: RuleSourceKind::CentralPlaybook,
            source_id: "corp-governance".into(),
            version: "v1.0.0".into(),
            path: "remote://corp-governance".into(),
            content_hash: sync_report.content_sha256.clone(),
            remote: Some(RemoteLock {
                url: source.url.clone(),
                ref_name: Some("v1.0.0".into()),
                archive_sha256: sync_report.archive_sha256.clone(),
                content_sha256: sync_report.content_sha256.clone(),
            }),
        }],
    };
    fs::write(
        repo_dir.join(".sker.lock"),
        serde_yaml_ng::to_string(&lock_file).unwrap(),
    )
    .unwrap();

    // 2. Stop server or remove archive file to simulate offline network
    if let Some(s) = server {
        s.stop();
    }
    let _ = fs::remove_file(repo_dir.join("playbook.tar.gz"));

    // 3. Offline load_federated_sources runs cleanly using locked local cache!
    let (sources, ok) = load_federated_sources(&repo_dir, false).unwrap();
    assert!(ok);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].lock.source_id, "corp-governance");
    assert_eq!(sources[0].rules.len(), 1);

    // 4. Corrupt the cached file -> lock mismatch error (fails closed)
    let rule_in_cache = sync_report.cached_path.join("rules/remote-rule.yaml");
    fs::write(&rule_in_cache, "corrupted content").unwrap();

    let mismatch = load_federated_sources(&repo_dir, false);
    assert!(mismatch.is_err());

    unsafe { std::env::remove_var("SKER_CACHE_DIR") };
    let _ = fs::remove_dir_all(&repo_dir);
}
