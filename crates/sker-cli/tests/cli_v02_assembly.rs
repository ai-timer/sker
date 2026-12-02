use serde_json::{Value, json};
use sker_schema::{
    AdjudicationContext, AdjudicationPermission, AgentCredential, AnalysisSummary, CheckFinding,
    CheckReport, CheckStatus, CredentialIssuer, EscalateAdjudication, FindingDisposition,
    HashDigest, RuleId, RuleSeverity, RuleTrack, SemanticVerdict, SemanticVerdictState, Timestamp,
    credential_blake3,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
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
fixtures:
  - fixture_id: drop-positive
    polarity: positive
    path: presets/preset-sql/fixtures/drop_table_pos.sql
    expected: trigger
  - fixture_id: drop-negative
    polarity: negative
    path: presets/preset-sql/fixtures/drop_table_neg.sql
    expected: no_trigger
compliant_alternatives: ["Use a reviewed migration"]
lifecycle:
  kind: ordinary
  cooldown_hours: 24
consult:
  synonyms: []
  keywords: []
tags: [sql]
"#;

fn temp_repo(label: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "sker-v02-{label}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn sker(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(args)
        .output()
        .unwrap()
}

fn sker_env(args: &[&str], key: &str, value: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sker"))
        .args(args)
        .env(key, value)
        .output()
        .unwrap()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn post_json(addr: SocketAddr, body: &Value) -> String {
    let payload = serde_json::to_vec(body).unwrap();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    )
    .unwrap();
    stream.write_all(&payload).unwrap();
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

fn federated_repo() -> PathBuf {
    let repo = temp_repo("federated");
    fs::create_dir_all(repo.join("playbook/rules")).unwrap();
    fs::create_dir_all(repo.join("playbook/fixtures")).unwrap();
    fs::write(
        repo.join("playbook/fixtures/drop.sql"),
        "DROP TABLE users;\n",
    )
    .unwrap();
    fs::write(repo.join("playbook/fixtures/safe.sql"), "SELECT 1;\n").unwrap();
    fs::write(repo.join(".sker.yaml"), "extends:\n  - ./playbook\n").unwrap();
    fs::write(
        repo.join("playbook/sker.yaml"),
        "schema_version: sker.playbook/v1\nplaybook_id: integration\nrules:\n  - rules/no-drop.yaml\n",
    )
    .unwrap();
    fs::write(repo.join("playbook/rules/no-drop.yaml"), SQL_RULE.trim()).unwrap();
    repo
}

fn compile(repo: &Path) {
    let output = sker(&["compile", "--update-lock", "--repo", repo.to_str().unwrap()]);
    assert_success(&output);
    assert!(repo.join(".sker/bundle.rkyv").exists());
}

#[test]
fn command_surface_and_http_bind_policy_are_exposed() {
    let help = sker(&["--help"]);
    assert_success(&help);
    let help = String::from_utf8_lossy(&help.stdout);
    for command in [
        "sync",
        "cache",
        "capture",
        "rule",
        "model",
        "governance",
        "mcp",
        "hook",
    ] {
        assert!(help.contains(command), "missing command {command}");
    }

    let verify_help = sker(&["verify-credential", "--help"]);
    assert_success(&verify_help);
    let verify_help = String::from_utf8_lossy(&verify_help.stdout);
    assert!(verify_help.contains("--adjudications"));
    assert!(verify_help.contains("--pr-context"));

    let repo = temp_repo("bind-policy");
    let output = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args([
            "mcp",
            "--repo",
            repo.to_str().unwrap(),
            "--http",
            "0.0.0.0:38917",
        ])
        .env_remove("SKER_MCP_HTTP_TOKEN")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("requires at least one --allowed-hosts"),
        "non-loopback bind without token must fail closed"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn mcp_http_loopback_serves_stateless_read_only_tools() {
    let repo = federated_repo();
    compile(&repo);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let child = Command::new(env!("CARGO_BIN_EXE_sker"))
        .args([
            "mcp",
            "--repo",
            repo.to_str().unwrap(),
            "--http",
            &format!("127.0.0.1:{}", addr.port()),
        ])
        .env_remove("SKER_MCP_HTTP_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = KillOnDrop(child);
    let stderr = child.0.stderr.take().unwrap();
    let mut stderr = BufReader::new(stderr);
    let mut ready = String::new();
    stderr.read_line(&mut ready).unwrap();
    assert!(ready.contains("ready on http://"), "{ready}");

    let init = post_json(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2026-07-28",
                "capabilities": {},
                "clientInfo": {"name": "cli-test", "version": "1"}
            }
        }),
    );
    assert!(init.starts_with("HTTP/1.1 200 OK"), "{init}");
    assert!(init.contains("\"result\""), "{init}");

    let tools = post_json(
        addr,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    assert!(tools.starts_with("HTTP/1.1 200 OK"), "{tools}");
    assert!(tools.contains("sker_consult"), "{tools}");
    assert!(tools.contains("sker_capture_preview"), "{tools}");

    let write_tool = post_json(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "sker_attest", "arguments": {}}
        }),
    );
    assert!(write_tool.starts_with("HTTP/1.1 405"), "{write_tool}");
    drop(stderr);
    drop(child);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn federated_sync_compile_cache_and_post_tool_hook_are_wired() {
    let repo = federated_repo();
    let sync = sker(&["sync", "--repo", repo.to_str().unwrap()]);
    assert_success(&sync);
    assert!(repo.join(".sker.lock").exists());
    assert!(String::from_utf8_lossy(&sync.stdout).contains("synchronized 1 source"));

    compile(&repo);
    let prune = sker(&["cache", "prune", "--repo", repo.to_str().unwrap()]);
    assert_success(&prune);
    assert!(String::from_utf8_lossy(&prune.stdout).contains("pruned"));

    let hook = |tool_name: &str, content: &str, hard_block: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sker"));
        command.args([
            "hook",
            "--repo",
            repo.to_str().unwrap(),
            "--event",
            "post-tool-use",
        ]);
        if hard_block {
            command.arg("--hard-block");
        }
        if cfg!(debug_assertions) {
            command.args(["--budget-ms", "500"]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({
            "hook_event_name": "PostToolUse",
            "tool_name": tool_name,
            "tool_input": {"file_path": "migrations/001.sql", "content": content}
        });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };

    let blocked = hook("write_file", "DROP TABLE users;", false);
    assert_success(&blocked);
    let blocked = stdout_json(&blocked);
    assert_eq!(blocked["verdict"], "intercept");
    assert_eq!(blocked["rule_ids"], json!(["sql.no-drop"]));

    let hard_blocked = hook("edit_file", "DROP TABLE users;", true);
    assert_eq!(hard_blocked.status.code(), Some(1));
    assert_eq!(stdout_json(&hard_blocked)["verdict"], "intercept");

    let readonly = hook("read_file", "DROP TABLE users;", false);
    assert_success(&readonly);
    assert_eq!(
        stdout_json(&readonly)["additional_context"],
        "skipped_readonly"
    );

    let sker_tool = hook("sker_consult", "DROP TABLE users;", false);
    assert_success(&sker_tool);
    assert_eq!(
        stdout_json(&sker_tool)["additional_context"],
        "skipped_sker_tool"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn terraform_template_alias_supports_skip_and_rename() {
    let repo = temp_repo("preset");
    let list = sker(&["rule", "template", "list"]);
    assert_success(&list);
    let list = stdout_json(&list);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|pack| pack["pack_id"] == "preset-hcl")
    );
    assert!(
        !list
            .as_array()
            .unwrap()
            .iter()
            .any(|pack| pack["pack_id"] == "preset-terraform")
    );

    let imported = sker(&[
        "rule",
        "template",
        "import",
        "terraform",
        "--repo",
        repo.to_str().unwrap(),
    ]);
    assert_success(&imported);
    let imported = stdout_json(&imported);
    assert_eq!(imported["pack_id"], "preset-hcl");
    assert_eq!(imported["imported_rule_ids"].as_array().unwrap().len(), 3);

    let skipped = sker(&[
        "rule",
        "template",
        "import",
        "terraform",
        "--conflict",
        "skip",
        "--repo",
        repo.to_str().unwrap(),
    ]);
    assert_success(&skipped);
    let skipped = stdout_json(&skipped);
    assert_eq!(skipped["skipped_rule_ids"].as_array().unwrap().len(), 3);

    let renamed = sker(&[
        "rule",
        "template",
        "import",
        "terraform",
        "--conflict",
        "rename",
        "--repo",
        repo.to_str().unwrap(),
    ]);
    assert_success(&renamed);
    let renamed = stdout_json(&renamed);
    assert_eq!(renamed["renamed_rule_ids"].as_array().unwrap().len(), 3);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn capture_distinguishes_preview_from_persisted_pending_proposal() {
    let repo = federated_repo();
    compile(&repo);
    fs::create_dir_all(repo.join("migrations")).unwrap();
    fs::write(repo.join("migrations/001.sql"), "DROP TABLE accounts;\n").unwrap();

    let preview = sker(&[
        "capture",
        "--repo",
        repo.to_str().unwrap(),
        "--source",
        "migrations/001.sql",
        "--message",
        "Forbid destructive drop table statements",
        "--dry-run",
    ]);
    assert_success(&preview);
    assert_eq!(stdout_json(&preview)["status"], "preview_only");
    assert!(!repo.join(".sker/proposals").exists());

    let persisted = sker(&[
        "capture",
        "--repo",
        repo.to_str().unwrap(),
        "--source",
        "migrations/001.sql",
        "--message",
        "Forbid destructive drop table statements",
    ]);
    assert_success(&persisted);
    assert_eq!(stdout_json(&persisted)["status"], "pending_created");
    let proposals = fs::read_dir(repo.join(".sker/proposals")).unwrap();
    assert_eq!(proposals.count(), 1);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn model_status_uses_the_isolated_model_store() {
    let model_dir = temp_repo("model");
    let output = sker_env(&["model", "status"], "SKER_MODEL_DIR", &model_dir);
    assert_success(&output);
    let output = stdout_json(&output);
    assert_eq!(output["model_id"], sker_schema::DEFAULT_MODEL_ID);
    assert_eq!(output["status"], "not_downloaded");
    fs::remove_dir_all(model_dir).unwrap();
}

fn spawn_health_server(body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).unwrap();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    format!("http://{address}")
}

#[test]
fn governance_dry_run_reads_ledger_health_without_opening_prs() {
    let repo = temp_repo("governance");
    let body = json!({
        "window": {"days": 7},
        "generated_at": "2026-11-30T00:00:00Z",
        "notices": [{
            "rule_id": "sql.no-drop",
            "status": "noisy",
            "sample_count": 12,
            "noise_rate": 0.75,
            "last_hit_at": "2026-11-29T00:00:00Z",
            "expires_at": null,
            "first_detected_at": "2026-11-01T00:00:00Z",
            "message": "rule is noisy",
            "action": "review",
            "consecutive_noisy_windows": 3,
            "review_by": "2027-01-02",
            "days_since_last_hit": 1,
            "activated_at": null
        }]
    })
    .to_string();
    let ledger_url = spawn_health_server(body);
    let output = sker(&[
        "governance",
        "sync",
        "--repo",
        repo.to_str().unwrap(),
        "--ledger-url",
        &ledger_url,
        "--dry-run",
    ]);
    assert_success(&output);
    let report = stdout_json(&output);
    assert_eq!(report["ledger_reachable"], true);
    assert_eq!(report["proposed_prs"][0]["rule_id"], "sql.no-drop");
    assert_eq!(report["proposed_prs"][0]["action"], "review");
    assert_eq!(report["proposed_prs"][0]["state"], "preview");
    assert!(!repo.join(".sker/governance-candidates.json").exists());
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

fn adjudication(head_sha: &str, approver: &str) -> EscalateAdjudication {
    EscalateAdjudication {
        rule_id: "semantic.rule".into(),
        approver_login: approver.into(),
        approver_id: 2,
        approver_permission: AdjudicationPermission::Write,
        head_sha: head_sha.into(),
        pr_number: 7,
        comment_id: 3,
        approved_at: Timestamp::now(),
        action: None,
        validity: None,
    }
}

#[test]
fn verify_credential_releases_only_non_author_current_head_adjudications() {
    let repo = temp_repo("credential");
    let (credential, report) = credential_and_report();
    let credential_path = repo.join("credential.json");
    let report_path = repo.join("report.json");
    let adjudications_path = repo.join("adjudications.json");
    let context_path = repo.join("context.json");
    fs::write(&credential_path, serde_json::to_vec(&credential).unwrap()).unwrap();
    fs::write(&report_path, serde_json::to_vec(&report).unwrap()).unwrap();
    fs::write(
        &adjudications_path,
        serde_json::to_vec(&[adjudication(&"a".repeat(40), "reviewer")]).unwrap(),
    )
    .unwrap();
    fs::write(
        &context_path,
        serde_json::to_vec(&AdjudicationContext {
            pr_number: 7,
            head_sha: "a".repeat(40),
            author_login: "author".into(),
            repository: None,
        })
        .unwrap(),
    )
    .unwrap();

    let passed = sker(&[
        "verify-credential",
        "--credential",
        credential_path.to_str().unwrap(),
        "--report",
        report_path.to_str().unwrap(),
        "--adjudications",
        adjudications_path.to_str().unwrap(),
        "--pr-context",
        &format!("@{}", context_path.display()),
    ]);
    assert_success(&passed);
    let passed = stdout_json(&passed);
    assert_eq!(passed["status"], "passed");
    assert_eq!(
        passed["verified_adjudications"].as_array().unwrap().len(),
        1
    );
    assert!(
        passed["remaining_escalate_rules"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let stale = sker(&[
        "verify-credential",
        "--credential",
        credential_path.to_str().unwrap(),
        "--report",
        report_path.to_str().unwrap(),
        "--adjudications",
        &json!([adjudication(&"b".repeat(40), "reviewer")]).to_string(),
        "--pr-context",
        &json!({"pr_number": 7, "head_sha": "a".repeat(40), "author_login": "author"}).to_string(),
    ]);
    assert_eq!(stale.status.code(), Some(1));
    let stale = stdout_json(&stale);
    assert_eq!(stale["status"], "blocked");
    assert_eq!(stale["rejected_adjudications"][0]["reason"], "stale_head");
    assert_eq!(stale["remaining_escalate_rules"], json!(["semantic.rule"]));

    let self_approval = sker(&[
        "verify-credential",
        "--credential",
        credential_path.to_str().unwrap(),
        "--report",
        report_path.to_str().unwrap(),
        "--adjudications",
        &json!([adjudication(&"a".repeat(40), "author")]).to_string(),
        "--pr-context",
        &json!({"pr_number": 7, "head_sha": "a".repeat(40), "author_login": "author"}).to_string(),
    ]);
    assert_eq!(self_approval.status.code(), Some(1));
    assert_eq!(
        stdout_json(&self_approval)["rejected_adjudications"][0]["reason"],
        "self_approval"
    );
    fs::remove_dir_all(repo).unwrap();
}
