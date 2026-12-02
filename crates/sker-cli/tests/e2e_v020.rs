use rustls_pki_types::pem::PemObject;
use serde_json::{Value, json};
use sker_schema::{
    AdjudicationPermission, AgentCredential, AnalysisSummary, CheckFinding, CheckReport,
    CheckStatus, CredentialIssuer, EscalateAdjudication, FindingDisposition, HashDigest, RuleId,
    RuleSeverity, RuleTrack, SemanticVerdict, SemanticVerdictState, Timestamp, credential_blake3,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const TLS_CERT: &[u8] = include_bytes!("fixtures/tls/cert.pem");
const TLS_KEY: &[u8] = include_bytes!("fixtures/tls/key.pem");
const REMOTE_TOKEN: &str = "e2e-remote-token";
const SQL_RULE: &str = r#"
schema_version: sker.entry/v1
rule_id: sql.no-drop
version: 1.0.0
title: Forbid DROP TABLE
domain: sql.safety
description: DROP TABLE is forbidden
severity: BLOCK
track: deterministic
scope:
  include_paths: ["**/*.sql"]
signals:
  - signal_id: drop
    languages: [sql]
    description: drop statement
    pattern: "DROP TABLE"
exemptions: []
overrides: []
fixtures:
  - fixture_id: drop-positive
    polarity: positive
    path: fixtures/drop.sql
    expected: trigger
  - fixture_id: drop-negative
    polarity: negative
    path: fixtures/safe.sql
    expected: no_trigger
compliant_alternatives: ["Use a reviewed migration"]
lifecycle:
  kind: ordinary
  cooldown_hours: 24
consult:
  synonyms: [destructive migration]
  keywords: [drop table]
tags: [sql]
"#;

fn temp_dir(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "sker-v020-{label}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn sker_with(repo: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sker"));
    command.current_dir(repo);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().unwrap()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn append_file(
    archive: &mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>,
    path: &str,
    bytes: &[u8],
) {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append_data(&mut header, path, bytes).unwrap();
}

fn remote_archive() -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut archive = tar::Builder::new(encoder);
    append_file(
        &mut archive,
        "sker.yaml",
        b"schema_version: sker.playbook/v1\nplaybook_id: remote-e2e\nrules:\n  - rules/sql.no-drop.yaml\n",
    );
    append_file(&mut archive, "rules/sql.no-drop.yaml", SQL_RULE.as_bytes());
    append_file(&mut archive, "fixtures/drop.sql", b"DROP TABLE users;\n");
    append_file(&mut archive, "fixtures/safe.sql", b"SELECT 1;\n");
    archive.into_inner().unwrap().finish().unwrap()
}

struct HttpsArchiveServer {
    url: String,
    requests: Arc<AtomicUsize>,
    authorized_requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl HttpsArchiveServer {
    fn start() -> Self {
        let archive = remote_archive();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let authorized_requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let config = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(
                    rustls_pki_types::CertificateDer::pem_slice_iter(TLS_CERT)
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap(),
                    rustls_pki_types::PrivateKeyDer::from_pem_slice(TLS_KEY).unwrap(),
                )
                .unwrap(),
        );
        let server_requests = Arc::clone(&requests);
        let server_authorized = Arc::clone(&authorized_requests);
        let server_stop = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !server_stop.load(Ordering::SeqCst) {
                let (mut tcp, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("HTTPS fixture accept failed: {error}"),
                };
                let _ = tcp.set_nonblocking(false);
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
                let Ok(mut connection) = rustls::ServerConnection::new(Arc::clone(&config)) else {
                    continue;
                };
                let mut stream = rustls::Stream::new(&mut connection, &mut tcp);
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                loop {
                    match stream.read(&mut byte) {
                        Ok(0) => break,
                        Ok(_) => {
                            request.push(byte[0]);
                            if request.ends_with(b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if request.is_empty() {
                    continue;
                }
                server_requests.fetch_add(1, Ordering::SeqCst);
                let request_text = String::from_utf8_lossy(&request);
                let authorized = request_text.to_ascii_lowercase().contains(&format!(
                    "authorization: bearer {}",
                    REMOTE_TOKEN.to_ascii_lowercase()
                ));
                let (status, body) = if authorized {
                    server_authorized.fetch_add(1, Ordering::SeqCst);
                    ("200 OK", archive.as_slice())
                } else {
                    ("401 Unauthorized", b"unauthorized".as_slice())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if stream.write_all(response.as_bytes()).is_ok() {
                    let _ = stream.write_all(body);
                }
            }
        });
        Self {
            url: format!("https://localhost:{}/playbook.tar.gz", address.port()),
            requests,
            authorized_requests,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for HttpsArchiveServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

fn remote_repo(server: &HttpsArchiveServer) -> PathBuf {
    let repo = temp_dir("remote");
    let cache = repo.join("cache");
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        repo.join(".sker.yaml"),
        format!(
            "extends:\n  - url: {}\n    source_id: remote-e2e\n    kind: central_playbook\n    version: 1.0.0\n    token_env: SKER_E2E_REMOTE_TOKEN\n",
            server.url
        ),
    )
    .unwrap();
    repo
}

fn tls_ca_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls/ca.pem")
}

#[test]
fn https_sync_verified_then_compiles_from_disconnected_locked_cache() {
    let server = HttpsArchiveServer::start();
    let repo = remote_repo(&server);
    let cache = repo.join("cache");
    let ca = tls_ca_path();
    let rejected = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["sync", "--repo", repo.to_str().unwrap()])
        .env("SKER_CACHE_DIR", &cache)
        .env("SKER_E2E_REMOTE_TOKEN", REMOTE_TOKEN)
        .env_remove("SKER_TLS_CA_FILE")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .output()
        .unwrap();
    assert!(
        !rejected.status.success(),
        "untrusted self-signed TLS was accepted"
    );

    let synchronized = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["sync", "--repo", repo.to_str().unwrap()])
        .env("SKER_CACHE_DIR", &cache)
        .env("SKER_E2E_REMOTE_TOKEN", REMOTE_TOKEN)
        .env("SKER_TLS_CA_FILE", &ca)
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .output()
        .unwrap();
    assert_success(&synchronized);
    assert_eq!(server.authorized_requests.load(Ordering::SeqCst), 1);
    assert!(server.requests.load(Ordering::SeqCst) >= 1);
    let lock: Value =
        serde_yaml_ng::from_slice(&fs::read(repo.join(".sker.lock")).unwrap()).unwrap();
    let remote = &lock["sources"][0]["remote"];
    let archive_hash = remote["archive_sha256"].as_str().unwrap();
    let content_hash = remote["content_sha256"].as_str().unwrap();
    assert_eq!(archive_hash.len(), 64);
    assert_eq!(content_hash.len(), 64);
    assert_ne!(archive_hash, content_hash);
    assert!(
        cache
            .join("playbooks")
            .join(archive_hash)
            .join("manifest.json")
            .exists()
    );

    drop(server);
    let disconnected_sync = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["sync", "--repo", repo.to_str().unwrap()])
        .env("SKER_CACHE_DIR", &cache)
        .env("SKER_E2E_REMOTE_TOKEN", REMOTE_TOKEN)
        .env("SKER_TLS_CA_FILE", &ca)
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert!(!disconnected_sync.status.success());

    let compiled = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["compile", "--repo", repo.to_str().unwrap()])
        .env("SKER_CACHE_DIR", &cache)
        .env("SKER_TLS_CA_FILE", &ca)
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert_success(&compiled);
    assert!(repo.join(".sker/bundle.rkyv").exists());
    assert!(
        String::from_utf8_lossy(&fs::read(repo.join(".sker/bundle.json")).unwrap())
            .contains("sql.no-drop")
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn capture_presets_and_post_tool_microcheck_complete_on_release_binary() {
    let server = HttpsArchiveServer::start();
    let repo = remote_repo(&server);
    let cache = repo.join("cache");
    let ca = tls_ca_path();
    let sync = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["sync", "--repo", repo.to_str().unwrap()])
        .env("SKER_CACHE_DIR", &cache)
        .env("SKER_E2E_REMOTE_TOKEN", REMOTE_TOKEN)
        .env("SKER_TLS_CA_FILE", &ca)
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .output()
        .unwrap();
    assert_success(&sync);
    drop(server);
    assert_success(&sker_with(
        &repo,
        &["compile"],
        &[("SKER_CACHE_DIR", &cache)],
    ));

    fs::create_dir_all(repo.join("migrations")).unwrap();
    fs::write(repo.join("migrations/001.sql"), "DROP TABLE accounts;\n").unwrap();
    let preview = sker_with(
        &repo,
        &[
            "capture",
            "--source",
            "migrations/001.sql",
            "--message",
            "Forbid destructive drops",
            "--dry-run",
        ],
        &[],
    );
    assert_success(&preview);
    assert_eq!(stdout_json(&preview)["status"], "preview_only");
    assert!(!repo.join(".sker/proposals").exists());
    let captured = sker_with(
        &repo,
        &[
            "capture",
            "--source",
            "migrations/001.sql",
            "--message",
            "Forbid destructive drops",
        ],
        &[],
    );
    assert_success(&captured);
    assert_eq!(stdout_json(&captured)["status"], "pending_created");
    assert_eq!(
        fs::read_dir(repo.join(".sker/proposals")).unwrap().count(),
        1
    );

    for pack in ["sql", "dockerfile", "hcl", "java"] {
        let imported = sker_with(&repo, &["rule", "template", "import", pack], &[]);
        assert_success(&imported);
        let report = stdout_json(&imported);
        assert_eq!(report["pack_id"], format!("preset-{pack}"));
        assert_eq!(report["imported_rule_ids"].as_array().unwrap().len(), 3);
    }
    assert_success(&sker_with(
        &repo,
        &["compile"],
        &[("SKER_CACHE_DIR", &cache)],
    ));

    let mut hook = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args([
            "hook",
            "--repo",
            repo.to_str().unwrap(),
            "--event",
            "post-tool-use",
            "--hard-block",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(
            &json!({
                "tool_name": "write_file",
                "tool_input": {
                    "file_path": "migrations/002.sql",
                    "content": "DROP TABLE orders;\n"
                }
            })
            .to_string()
            .into_bytes(),
        )
        .unwrap();
    let hook = hook.wait_with_output().unwrap();
    let result: Value = serde_json::from_slice(&hook.stdout).unwrap();
    if cfg!(debug_assertions) && result["verdict"] == "degraded" {
        assert_eq!(
            result["degraded_reason"], "timeout",
            "hook output: {result}"
        );
        assert_eq!(hook.status.code(), Some(0), "hook output: {result}");
    } else {
        assert_eq!(hook.status.code(), Some(1), "hook output: {result}");
        assert_eq!(result["verdict"], "intercept");
        assert!(
            result["rule_ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|rule_id| rule_id == "sql.no-drop"),
            "hook output: {result}"
        );
    }

    let safe = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["hook", "--repo", repo.to_str().unwrap(), "post-tool-use"])
        .env("SKER_MODEL_DIR", repo.join("empty-model"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut safe = safe;
    safe.stdin
        .take()
        .unwrap()
        .write_all(
            &json!({
                "tool_name": "write_file",
                "tool_input": {
                    "file_path": "migrations/003.sql",
                    "content": "SELECT 1;\n"
                }
            })
            .to_string()
            .into_bytes(),
        )
        .unwrap();
    let safe = safe.wait_with_output().unwrap();
    assert_success(&safe);
    let safe_result = stdout_json(&safe);
    if cfg!(debug_assertions) && safe_result["verdict"] == "degraded" {
        assert_eq!(safe_result["degraded_reason"], "timeout");
    } else {
        assert_eq!(safe_result["verdict"], "pass");
    }
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn missing_and_corrupt_models_are_isolated_and_bm25_remains_available() {
    let repo = temp_dir("model-e2e");
    fs::create_dir_all(repo.join("playbook/rules")).unwrap();
    fs::create_dir_all(repo.join("playbook/fixtures")).unwrap();
    fs::write(repo.join("playbook/sker.yaml"), "schema_version: sker.playbook/v1\nplaybook_id: local\nrules:\n  - rules/sql.no-drop.yaml\n").unwrap();
    fs::write(repo.join("playbook/rules/sql.no-drop.yaml"), SQL_RULE).unwrap();
    fs::write(
        repo.join("playbook/fixtures/drop.sql"),
        "DROP TABLE users;\n",
    )
    .unwrap();
    fs::write(repo.join("playbook/fixtures/safe.sql"), "SELECT 1;\n").unwrap();
    fs::write(repo.join(".sker.yaml"), "extends:\n  - ./playbook\n").unwrap();
    assert_success(&sker_with(&repo, &["compile", "--update-lock"], &[]));

    let model_dir = repo.join("isolated-model");
    let initial = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["model", "status"])
        .env("SKER_MODEL_DIR", &model_dir)
        .output()
        .unwrap();
    assert_success(&initial);
    assert_eq!(stdout_json(&initial)["status"], "not_downloaded");

    let bad_weights = repo.join("bad.safetensors");
    fs::write(&bad_weights, b"not the release-pinned weights").unwrap();
    let download = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args([
            "model",
            "download",
            "--url",
            &format!("file://{}", bad_weights.display()),
        ])
        .env("SKER_MODEL_DIR", &model_dir)
        .output()
        .unwrap();
    assert!(!download.status.success());
    let error = String::from_utf8_lossy(&download.stderr);
    assert!(error.contains("artifact isolated and lexical fallback remains available"));
    assert!(error.contains(sker_schema::DEFAULT_MODEL_SHA256));
    assert!(model_dir.join("model.safetensors.corrupt").exists());
    assert!(!model_dir.join("CURRENT").exists());

    fs::write(
        model_dir.join("model.safetensors"),
        b"tampered active weights",
    )
    .unwrap();
    fs::write(model_dir.join("tokenizer.json"), b"{}").unwrap();
    let corrupt = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["model", "status"])
        .env("SKER_MODEL_DIR", &model_dir)
        .output()
        .unwrap();
    assert_success(&corrupt);
    assert_eq!(stdout_json(&corrupt)["status"], "corrupt");
    assert!(!model_dir.join("model.safetensors").exists());
    assert!(model_dir.join("model.safetensors.corrupt").exists());

    let search = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["search", "--repo", repo.to_str().unwrap(), "drop table"])
        .env("SKER_MODEL_DIR", &model_dir)
        .env("SKER_LEDGER_URL", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert_success(&search);
    let search = stdout_json(&search);
    assert!(!search["rules"].as_array().unwrap().is_empty());
    assert!(search.to_string().contains("sql.no-drop"));
    let other_model = repo.join("other-empty-model");
    let isolated = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(["model", "status"])
        .env("SKER_MODEL_DIR", &other_model)
        .output()
        .unwrap();
    assert_success(&isolated);
    assert_eq!(stdout_json(&isolated)["status"], "not_downloaded");
    fs::remove_dir_all(repo).unwrap();
}

fn post_http(address: SocketAddr, payload: &Value) -> String {
    let bytes = serde_json::to_vec(payload).unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(stream, "POST /mcp HTTP/1.1\r\nHost: {address}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
    stream.write_all(&bytes).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

struct KillOnDrop(Child);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn http_mcp_exposes_read_only_tools_and_rejects_writes_with_405() {
    let repo = temp_dir("mcp-e2e");
    fs::create_dir_all(repo.join("playbook/rules")).unwrap();
    fs::create_dir_all(repo.join("playbook/fixtures")).unwrap();
    fs::write(repo.join("playbook/sker.yaml"), "schema_version: sker.playbook/v1\nplaybook_id: local\nrules:\n  - rules/sql.no-drop.yaml\n").unwrap();
    fs::write(repo.join("playbook/rules/sql.no-drop.yaml"), SQL_RULE).unwrap();
    fs::write(
        repo.join("playbook/fixtures/drop.sql"),
        "DROP TABLE users;\n",
    )
    .unwrap();
    fs::write(repo.join("playbook/fixtures/safe.sql"), "SELECT 1;\n").unwrap();
    fs::write(repo.join(".sker.yaml"), "extends:\n  - ./playbook\n").unwrap();
    assert_success(&sker_with(&repo, &["compile", "--update-lock"], &[]));
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reservation.local_addr().unwrap();
    drop(reservation);
    let child = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args([
            "mcp",
            "--repo",
            repo.to_str().unwrap(),
            "--http",
            &address.to_string(),
        ])
        .env_remove("SKER_MCP_HTTP_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = KillOnDrop(child);
    let stderr = child.0.stderr.take().unwrap();
    let mut ready = String::new();
    BufReader::new(stderr).read_line(&mut ready).unwrap();
    assert!(ready.contains("sker-mcp ready"), "{ready}");

    let initialize = post_http(
        address,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}}
        }),
    );
    assert!(initialize.starts_with("HTTP/1.1 200"), "{initialize}");
    assert!(initialize.contains("\"protocolVersion\""), "{initialize}");
    assert!(initialize.contains("\"capabilities\""), "{initialize}");
    let tools = post_http(
        address,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    assert!(tools.starts_with("HTTP/1.1 200"), "{tools}");
    for tool in ["sker_consult", "sker_search", "sker_capture_preview"] {
        assert!(tools.contains(tool), "missing {tool}: {tools}");
    }
    assert!(!tools.contains("sker_attest"));
    let write = post_http(
        address,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "sker_attest", "arguments": {}}
        }),
    );
    assert!(write.starts_with("HTTP/1.1 405"), "{write}");
    fs::remove_dir_all(repo).unwrap();
}

fn credential_and_report() -> (AgentCredential, CheckReport) {
    let bundle_hash = "a".repeat(64);
    let diff_hash = "b".repeat(64);
    let mut credential = AgentCredential {
        schema_version: "sker.agent-credential/v1".into(),
        bundle_sha256: HashDigest::new(bundle_hash.clone()).unwrap(),
        diff_tree_hash: HashDigest::new(diff_hash.clone()).unwrap(),
        consult_trace: vec![],
        semantic_verdicts: vec![SemanticVerdict {
            rule_id: RuleId::new("semantic.rule").unwrap(),
            state: SemanticVerdictState::Escalate,
            declaration: "Architectural review requested".into(),
            rationale_digest: None,
            evidence_path: None,
            evidence_line: None,
        }],
        issuer: CredentialIssuer::LocalCli,
        created_at: Timestamp::now(),
        credential_blake3: HashDigest::new("0".repeat(64)).unwrap(),
    };
    credential.credential_blake3 =
        HashDigest::new(credential_blake3(&credential).unwrap()).unwrap();
    let report = CheckReport {
        schema_version: "sker.check-report/v1".into(),
        status: CheckStatus::Blocked,
        bundle_sha256: bundle_hash,
        diff_tree_hash: diff_hash,
        changed_line_count: 1,
        findings: vec![CheckFinding {
            rule_id: "semantic.rule".into(),
            path: "src/main.rs".into(),
            start_line: 1,
            end_line: 1,
            track: RuleTrack::Semantic,
            severity: RuleSeverity::Block,
            disposition: FindingDisposition::PendingSemantic,
            message: "review required".into(),
            alternatives: vec![],
            baseline_anchor: None,
        }],
        analysis: AnalysisSummary {
            complete: true,
            unsupported_paths: vec![],
            warnings: vec![],
        },
    };
    (credential, report)
}

fn adjudication(
    head_sha: &str,
    approver: &str,
    permission: AdjudicationPermission,
) -> EscalateAdjudication {
    EscalateAdjudication {
        rule_id: "semantic.rule".into(),
        approver_login: approver.into(),
        approver_id: 2,
        approver_permission: permission,
        head_sha: head_sha.into(),
        pr_number: 7,
        comment_id: 3,
        approved_at: Timestamp::now(),
        action: None,
        validity: None,
    }
}

#[test]
fn adjudications_bind_non_author_permission_and_current_head() {
    let repo = temp_dir("adjudication-e2e");
    let (credential, report) = credential_and_report();
    let credential_path = repo.join("credential.json");
    let report_path = repo.join("report.json");
    fs::write(&credential_path, serde_json::to_vec(&credential).unwrap()).unwrap();
    fs::write(&report_path, serde_json::to_vec(&report).unwrap()).unwrap();
    let context = json!({"pr_number": 7, "head_sha": "a".repeat(40), "author_login": "author"});
    let verify = |approvals: Value| {
        Command::new(env!("CARGO_BIN_EXE_sker"))
            .args([
                "verify-credential",
                "--credential",
                credential_path.to_str().unwrap(),
                "--report",
                report_path.to_str().unwrap(),
                "--adjudications",
                &approvals.to_string(),
                "--pr-context",
                &context.to_string(),
            ])
            .output()
            .unwrap()
    };
    let passed = verify(json!([adjudication(
        &"a".repeat(40),
        "reviewer",
        AdjudicationPermission::Write
    )]));
    assert_success(&passed);
    assert_eq!(stdout_json(&passed)["status"], "passed");
    for (approval, reason) in [
        (
            adjudication(&"a".repeat(40), "author", AdjudicationPermission::Write),
            "self_approval",
        ),
        (
            adjudication(
                &"b".repeat(40),
                "reviewer",
                AdjudicationPermission::Maintain,
            ),
            "stale_head",
        ),
    ] {
        let rejected = verify(json!([approval]));
        assert_eq!(rejected.status.code(), Some(1));
        assert_eq!(
            stdout_json(&rejected)["rejected_adjudications"][0]["reason"],
            reason
        );
    }
    let mut insufficient = serde_json::to_value(adjudication(
        &"a".repeat(40),
        "reviewer",
        AdjudicationPermission::Write,
    ))
    .unwrap();
    insufficient["approver_permission"] = json!("read");
    let rejected = verify(json!([insufficient]));
    assert!(
        !rejected.status.success(),
        "read permission must not authorize escalation"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn core_workflows_complete_without_network_ledger_or_vector_model() {
    let repo = temp_dir("offline-e2e");
    fs::create_dir_all(repo.join("playbook/rules")).unwrap();
    fs::create_dir_all(repo.join("playbook/fixtures")).unwrap();
    fs::write(repo.join("playbook/sker.yaml"), "schema_version: sker.playbook/v1\nplaybook_id: offline\nrules:\n  - rules/sql.no-drop.yaml\n").unwrap();
    fs::write(repo.join("playbook/rules/sql.no-drop.yaml"), SQL_RULE).unwrap();
    fs::write(
        repo.join("playbook/fixtures/drop.sql"),
        "DROP TABLE users;\n",
    )
    .unwrap();
    fs::write(repo.join("playbook/fixtures/safe.sql"), "SELECT 1;\n").unwrap();
    fs::write(repo.join(".sker.yaml"), "extends:\n  - ./playbook\n").unwrap();
    fs::write(repo.join("query.sql"), "SELECT 1;\n").unwrap();
    let model = repo.join("no-model");
    let offline = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sker"));
        command
            .current_dir(&repo)
            .args(args)
            .env("SKER_MODEL_DIR", &model)
            .env("HTTP_PROXY", "http://127.0.0.1:9")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("ALL_PROXY", "http://127.0.0.1:9")
            .env_remove("SKER_LEDGER_URL")
            .env_remove("SKER_TELEMETRY_ENDPOINT");
        command.output().unwrap()
    };
    assert_success(&offline(&["compile", "--update-lock"]));
    assert_success(&offline(&[
        "consult",
        "--intent",
        "review destructive SQL",
        "--paths",
        "query.sql",
    ]));
    assert_success(&offline(&["search", "drop table"]));
    assert_success(&offline(&[
        "capture",
        "--source",
        "query.sql",
        "--message",
        "Require bounded queries",
        "--dry-run",
    ]));
    assert_success(&offline(&["model", "status"]));
    assert_success(&offline(&["doctor"]));
    assert_success(&offline(&["rule", "template", "list"]));
    assert!(!model.join("CURRENT").exists());
    fs::remove_dir_all(repo).unwrap();
}
