use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Output},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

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
fixtures: []
compliant_alternatives: ["Use a reviewed migration"]
lifecycle:
  kind: ordinary
  cooldown_hours: 24
consult:
  synonyms: []
  keywords: []
tags: [sql]
"#;

fn temp_repo() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sker-v021-governance-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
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

struct MockForge {
    base: String,
    creates: Arc<AtomicUsize>,
    updates: Arc<AtomicUsize>,
    errors: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MockForge {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let creates = Arc::new(AtomicUsize::new(0));
        let updates = Arc::new(AtomicUsize::new(0));
        let errors = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let server_creates = Arc::clone(&creates);
        let server_updates = Arc::clone(&updates);
        let server_errors = Arc::clone(&errors);
        let server_stop = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !server_stop.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("Forge fixture accept failed: {error}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let (method, target, headers, body) = read_request(&mut stream);
                let path = target.split('?').next().unwrap_or(&target);
                let expected_token = if path.starts_with("/api/") {
                    "ledger-test-token"
                } else {
                    "forge-test-token"
                };
                let auth = headers.get("authorization").map(String::as_str)
                    == Some(format!("Bearer {expected_token}").as_str());
                let (status, response) = if !auth {
                    (401, json!({"message": "unauthorized"}))
                } else {
                    route(&method, path, &body, &server_creates, &server_updates)
                };
                if status >= 400 {
                    server_errors.fetch_add(1, Ordering::SeqCst);
                }
                let bytes = if path.starts_with("/repos/acme/playbook/contents/") && status == 200 {
                    SQL_RULE.as_bytes().to_vec()
                } else {
                    serde_json::to_vec(&response).unwrap()
                };
                let content_type = if path.starts_with("/repos/acme/playbook/contents/") {
                    "application/yaml"
                } else {
                    "application/json"
                };
                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    401 => "Unauthorized",
                    _ => "Error",
                };
                write!(stream, "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
                stream.write_all(&bytes).unwrap();
            }
        });
        Self {
            base: format!("http://{address}"),
            creates,
            updates,
            errors,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for MockForge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

fn read_request(
    stream: &mut TcpStream,
) -> (
    String,
    String,
    std::collections::HashMap<String, String>,
    Value,
) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let mut headers = std::collections::HashMap::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            if name == "content-length" {
                content_length = value.trim().parse().unwrap_or(0);
            }
            headers.insert(name, value.trim().to_string());
        }
    }
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or(Value::Null)
    };
    (method, target, headers, body)
}

fn route(
    method: &str,
    path: &str,
    body: &Value,
    creates: &AtomicUsize,
    updates: &AtomicUsize,
) -> (u16, Value) {
    let repo = "/repos/acme/playbook";
    let head = "e".repeat(40);
    let tree = "b".repeat(40);
    match (method, path) {
        ("GET", "/api/v1/rules/health") => (
            200,
            json!({
                "notices": [{
                    "rule_id": "sql.no-drop", "status": "noisy", "sample_count": 12,
                    "noise_rate": 0.75, "last_hit_at": "2026-11-29T00:00:00Z",
                    "expires_at": null, "first_detected_at": "2026-11-01T00:00:00Z",
                    "message": "rule is noisy", "action": "review",
                    "consecutive_noisy_windows": 3, "review_by": "2027-01-02",
                    "days_since_last_hit": 1, "activated_at": null
                }]
            }),
        ),
        ("GET", p) if p.starts_with(&format!("{repo}/pulls")) => {
            if creates.load(Ordering::SeqCst) == 1 {
                (
                    200,
                    json!([{"number": 7, "html_url": "https://forge.example/pr/7", "draft": true}]),
                )
            } else {
                (200, json!([]))
            }
        }
        ("GET", p) if p == repo => (200, json!({"default_branch": "main"})),
        ("GET", p) if p.starts_with(&format!("{repo}/git/ref/heads/")) => {
            (200, json!({"object": {"sha": head}}))
        }
        ("GET", p) if p.starts_with(&format!("{repo}/git/commits/")) => {
            (200, json!({"sha": head, "tree": {"sha": tree}}))
        }
        ("GET", p) if p.starts_with(&format!("{repo}/git/trees/")) => (
            200,
            json!({
                "sha": tree, "truncated": false,
                "tree": [{"path": "rules/sql.no-drop.yaml", "type": "blob", "sha": "c".repeat(40)}]
            }),
        ),
        ("GET", p) if p.starts_with(&format!("{repo}/contents/")) => (200, json!({})),
        ("POST", p) if p == format!("{repo}/git/blobs") => (201, json!({"sha": "c".repeat(40)})),
        ("POST", p) if p == format!("{repo}/git/trees") => (201, json!({"sha": "d".repeat(40)})),
        ("POST", p) if p == format!("{repo}/git/commits") => (201, json!({"sha": head})),
        ("POST", p) if p == format!("{repo}/git/refs") => {
            (201, json!({"ref": body["ref"], "object": {"sha": head}}))
        }
        ("PATCH", p) if p.starts_with(&format!("{repo}/git/refs/heads/")) => {
            (200, json!({"object": {"sha": head}}))
        }
        ("POST", p) if p == format!("{repo}/pulls") => {
            creates.fetch_add(1, Ordering::SeqCst);
            (
                201,
                json!({"number": 7, "html_url": "https://forge.example/pr/7", "draft": true}),
            )
        }
        ("PATCH", p) if p == format!("{repo}/pulls/7") => {
            updates.fetch_add(1, Ordering::SeqCst);
            (
                200,
                json!({"number": 7, "html_url": "https://forge.example/pr/7", "draft": true}),
            )
        }
        _ => (
            404,
            json!({"message": format!("unhandled {method} {path}")}),
        ),
    }
}

#[test]
fn governance_sync_creates_one_candidate_then_updates_it_without_duplicate_pr() {
    let forge = MockForge::start();
    let repo = temp_repo();
    let sync = || {
        Command::new(env!("CARGO_BIN_EXE_sker"))
            .args([
                "governance",
                "sync",
                "--repo",
                repo.to_str().unwrap(),
                "--ledger-url",
                &forge.base,
                "--playbook-repo",
                "acme/playbook",
            ])
            .env("GITHUB_API_URL", &forge.base)
            .env("GH_TOKEN", "forge-test-token")
            .env("LEDGER_BEARER_TOKEN", "ledger-test-token")
            .env("SKER_PLAYBOOK_PLATFORM", "github")
            .env_remove("GITLAB_HOST")
            .env_remove("CI_PROJECT_PATH")
            .output()
            .unwrap()
    };
    let first = sync();
    assert_success(&first);
    let first = stdout_json(&first);
    assert_eq!(first["ledger_reachable"], true);
    assert_eq!(first["proposed_prs"].as_array().unwrap().len(), 1);
    assert_eq!(first["proposed_prs"][0]["state"], "candidate");
    assert_eq!(first["proposed_prs"][0]["pr_number"], 7);
    assert_eq!(forge.creates.load(Ordering::SeqCst), 1);
    assert_eq!(forge.updates.load(Ordering::SeqCst), 0);

    let second = sync();
    assert_success(&second);
    let second = stdout_json(&second);
    assert_eq!(second["proposed_prs"].as_array().unwrap().len(), 1);
    assert_eq!(second["proposed_prs"][0]["state"], "updated");
    assert_eq!(second["proposed_prs"][0]["pr_number"], 7);
    assert_eq!(second["skipped_rules"], json!(["sql.no-drop"]));
    assert_eq!(
        forge.creates.load(Ordering::SeqCst),
        1,
        "duplicate PR was created"
    );
    assert_eq!(forge.updates.load(Ordering::SeqCst), 1);
    assert_eq!(forge.errors.load(Ordering::SeqCst), 0);

    let journal: Value =
        serde_json::from_slice(&fs::read(repo.join(".sker/governance-candidates.json")).unwrap())
            .unwrap();
    assert_eq!(journal["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(
        journal["candidates"][0]["branch_name"],
        "sker/governance/sql.no-drop-review"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn human_sample_validation_and_cohens_kappa_are_calculated_offline() {
    let sample = json!({
        "sample_id": "550e8400-e29b-41d4-a716-446655440010",
        "reviewer": "reviewer",
        "credential_blake3": "a".repeat(64),
        "rule_id": "sql.no-drop",
        "claimed_state": "comply",
        "verdict": "false_comply",
        "evidence_ref": "src/main.rs:12",
        "reviewed_at": "2026-11-30T00:00:00Z"
    });
    let validated = sker_ledger::routes::validate_human_sample(&sample).unwrap();
    assert_eq!(
        validated.verdict,
        sker_schema::HumanSampleVerdict::FalseComply
    );
    assert_eq!(validated.evidence_ref.as_deref(), Some("src/main.rs:12"));

    let mut missing_evidence = sample.clone();
    missing_evidence["evidence_ref"] = Value::Null;
    let (status, error) =
        sker_ledger::routes::validate_human_sample(&missing_evidence).unwrap_err();
    assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.0["code"], "invalid_sample");

    use sker_ledger::metrics::human_sampling::SampleConfusionCounts;
    let counts = SampleConfusionCounts {
        comply_agree: 30,
        comply_false_comply: 5,
        not_trig_false_comply: 5,
        not_trig_agree: 60,
    };
    assert_eq!(counts.total(), 100);
    assert_eq!(counts.agree_count(), 90);
    assert_eq!(counts.false_comply_count(), 10);
    assert_eq!(counts.mismatch_rate(), Some(0.1));
    assert!((counts.cohens_kappa().unwrap() - 0.780_219_780_219_780_2).abs() < 1e-12);
    let empty = SampleConfusionCounts::default();
    assert_eq!(empty.total(), 0);
    assert_eq!(empty.mismatch_rate(), None);
    assert_eq!(empty.cohens_kappa(), None);
}
