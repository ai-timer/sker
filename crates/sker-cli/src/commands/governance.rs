use super::{atomic_json, find_repo};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sker_schema::{
    CalendarDate, GovernanceAction, GovernanceCandidatePR, GovernanceSyncReport, HashDigest,
    HealthAction, HealthNotice, HealthStatus, RuleEntry, Timestamp,
};
use std::{fs, path::Path, time::Duration};

const JOURNAL_FILE: &str = ".sker/governance-candidates.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    GitHub,
    GitLab,
}

#[derive(Default, Serialize, Deserialize)]
struct GovernanceJournal {
    #[serde(default)]
    candidates: Vec<GovernanceCandidatePR>,
}

#[derive(Deserialize)]
struct HealthResponse {
    notices: Vec<HealthNoticeWire>,
}

#[derive(Deserialize)]
struct HealthNoticeWire {
    rule_id: sker_schema::RuleId,
    status: HealthStatus,
    sample_count: u64,
    noise_rate: Option<f64>,
    last_hit_at: Option<Timestamp>,
    expires_at: Option<Timestamp>,
    first_detected_at: Timestamp,
    message: String,
    action: HealthAction,
    consecutive_noisy_windows: Option<u32>,
    review_by: Option<Value>,
    days_since_last_hit: Option<u32>,
    activated_at: Option<Timestamp>,
}

impl HealthNoticeWire {
    fn into_notice(self) -> Result<HealthNotice> {
        Ok(HealthNotice {
            rule_id: self.rule_id,
            status: self.status,
            sample_count: self.sample_count,
            noise_rate: self.noise_rate,
            last_hit_at: self.last_hit_at,
            expires_at: self.expires_at,
            first_detected_at: self.first_detected_at,
            message: self.message,
            action: self.action,
            consecutive_noisy_windows: self.consecutive_noisy_windows,
            review_by: normalize_review_by(self.review_by)?,
            days_since_last_hit: self.days_since_last_hit,
            activated_at: self.activated_at,
        })
    }
}

pub fn sync(
    repo: &Path,
    ledger_url: Option<&str>,
    playbook_repo: Option<&str>,
    dry_run: bool,
) -> Result<GovernanceSyncReport> {
    let repo = find_repo(repo)?;
    let ledger_url = ledger_url
        .map(str::to_owned)
        .or_else(|| std::env::var("SKER_LEDGER_URL").ok())
        .or_else(|| std::env::var("SKER_TELEMETRY_ENDPOINT").ok())
        .context("Ledger URL is required; pass --ledger-url or set SKER_LEDGER_URL")?;
    let ledger_token = std::env::var("LEDGER_BEARER_TOKEN")
        .or_else(|_| std::env::var("SKER_LEDGER_TOKEN"))
        .ok();
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let notices = match fetch_health(&agent, &ledger_url, ledger_token.as_deref()) {
        Ok(notices) => notices,
        Err(error) => {
            eprintln!("Ledger health request failed: {error}");
            return Ok(GovernanceSyncReport {
                proposed_prs: vec![],
                skipped_rules: vec![],
                ledger_reachable: false,
            });
        }
    };

    let journal_path = repo.join(JOURNAL_FILE);
    let mut journal = load_journal(&journal_path)?;
    let mut report = GovernanceSyncReport {
        proposed_prs: vec![],
        skipped_rules: vec![],
        ledger_reachable: true,
    };

    if dry_run {
        for notice in notices {
            if let Some(action) = governance_action(notice.action) {
                let branch = branch_name(&notice.rule_id, action);
                report.proposed_prs.push(GovernanceCandidatePR {
                    rule_id: notice.rule_id.to_string(),
                    action,
                    pr_number: None,
                    pr_url: None,
                    branch_name: Some(branch),
                    evidence_digest: evidence_digest(&notice)?,
                    evidence_summary: notice.message,
                    state: "preview".into(),
                });
            } else {
                report.skipped_rules.push(notice.rule_id.to_string());
            }
        }
        return Ok(report);
    }

    let playbook_repo = playbook_repo
        .map(str::to_owned)
        .or_else(|| std::env::var("SKER_PLAYBOOK_REPO").ok())
        .or_else(|| std::env::var("GITHUB_REPOSITORY").ok())
        .or_else(|| std::env::var("CI_PROJECT_PATH").ok())
        .context(
            "Playbook repository is required; pass --playbook-repo or set SKER_PLAYBOOK_REPO",
        )?;
    let platform = detect_platform();
    let token = platform_token(platform)?;
    let client = ForgeClient::new(platform, &playbook_repo, token, agent)?;

    for notice in notices {
        let Some(action) = governance_action(notice.action) else {
            report.skipped_rules.push(notice.rule_id.to_string());
            continue;
        };
        let rule_id = notice.rule_id.to_string();
        let branch = branch_name(&notice.rule_id, action);
        if let Some((number, _)) = client.find_open_pr(&branch)? {
            let candidate = client.update_open_pr(number, &notice, action, &branch)?;
            upsert_candidate(&mut journal, candidate.clone());
            report.proposed_prs.push(candidate);
            report.skipped_rules.push(rule_id);
            continue;
        }

        let candidate = client.create_candidate_pr(&notice, action, &branch)?;
        upsert_candidate(&mut journal, candidate.clone());
        report.proposed_prs.push(candidate);
    }
    atomic_json(&journal_path, &journal)?;
    Ok(report)
}

fn governance_action(action: HealthAction) -> Option<GovernanceAction> {
    match action {
        HealthAction::Review => Some(GovernanceAction::Review),
        HealthAction::Renew => Some(GovernanceAction::Renew),
        HealthAction::None => None,
    }
}

fn branch_name(rule_id: &sker_schema::RuleId, action: GovernanceAction) -> String {
    let action = match action {
        GovernanceAction::Review => "review",
        GovernanceAction::Renew => "renew",
        GovernanceAction::Archive => "archive",
        GovernanceAction::Downgrade => "downgrade",
    };
    format!("sker/governance/{}-{action}", rule_id.as_str())
}

fn evidence_digest(notice: &HealthNotice) -> Result<String> {
    let bytes = serde_json::to_vec(notice).context("serializing governance evidence")?;
    Ok(HashDigest::new(blake3::hash(&bytes).to_hex().to_string())?.to_string())
}

fn normalize_review_by(value: Option<Value>) -> Result<Option<CalendarDate>> {
    match value {
        None => Ok(None),
        Some(Value::String(value)) => {
            if value.len() == 10 {
                Ok(Some(value.parse().context("invalid review_by date")?))
            } else {
                Ok(Some(
                    value
                        .parse::<Timestamp>()
                        .context("invalid review_by timestamp")?
                        .date_utc(),
                ))
            }
        }
        Some(other) => bail!("review_by must be a date or timestamp, got {other}"),
    }
}

fn load_journal(path: &Path) -> Result<GovernanceJournal> {
    if !path.exists() {
        return Ok(GovernanceJournal::default());
    }
    serde_json::from_slice(&fs::read(path)?).context("governance journal is malformed")
}

fn upsert_candidate(journal: &mut GovernanceJournal, candidate: GovernanceCandidatePR) {
    if let Some(existing) = journal
        .candidates
        .iter_mut()
        .find(|current| current.rule_id == candidate.rule_id && current.action == candidate.action)
    {
        *existing = candidate;
    } else {
        journal.candidates.push(candidate);
    }
}

fn fetch_health(
    agent: &ureq::Agent,
    ledger_url: &str,
    token: Option<&str>,
) -> Result<Vec<HealthNotice>> {
    let base = ledger_url.trim_end_matches('/');
    let url = if base.ends_with("/api/v1/events") {
        format!("{}/rules/health", &base[..base.len() - "/events".len()])
    } else if base.ends_with("/api/v1") {
        format!("{base}/rules/health")
    } else {
        format!("{base}/api/v1/rules/health")
    };
    let mut request = agent.get(&url).header("Accept", "application/json");
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {}", token.trim()));
    }
    let response: HealthResponse = request
        .call()
        .with_context(|| format!("requesting Ledger health from {url}"))?
        .body_mut()
        .read_json()
        .context("decoding Ledger health response")?;
    response
        .notices
        .into_iter()
        .map(HealthNoticeWire::into_notice)
        .collect()
}

fn detect_platform() -> Platform {
    if std::env::var("SKER_PLAYBOOK_PLATFORM")
        .ok()
        .is_some_and(|value| value.eq_ignore_ascii_case("gitlab"))
        || std::env::var_os("GITLAB_HOST").is_some()
        || std::env::var_os("CI_PROJECT_PATH").is_some()
    {
        Platform::GitLab
    } else {
        Platform::GitHub
    }
}

fn platform_token(platform: Platform) -> Result<String> {
    let token = match platform {
        Platform::GitHub => std::env::var("GH_TOKEN").or_else(|_| std::env::var("GITHUB_TOKEN")),
        Platform::GitLab => {
            std::env::var("PRIVATE-TOKEN").or_else(|_| std::env::var("GITLAB_TOKEN"))
        }
    };
    token
        .ok()
        .filter(|token| !token.trim().is_empty())
        .context("Playbook API token is required")
}

struct ForgeClient {
    platform: Platform,
    repo: String,
    token: String,
    api_base: String,
    agent: ureq::Agent,
}

impl ForgeClient {
    fn new(platform: Platform, repo: &str, token: String, agent: ureq::Agent) -> Result<Self> {
        let api_base = match platform {
            Platform::GitHub => std::env::var("GITHUB_API_URL")
                .unwrap_or_else(|_| "https://api.github.com".into())
                .trim_end_matches('/')
                .to_string(),
            Platform::GitLab => {
                let host = std::env::var("GITLAB_HOST")
                    .unwrap_or_else(|_| "https://gitlab.com".into())
                    .trim_end_matches('/')
                    .to_string();
                format!("{host}/api/v4")
            }
        };
        Ok(Self {
            platform,
            repo: repo.to_string(),
            token,
            api_base,
            agent,
        })
    }

    fn find_open_pr(&self, branch: &str) -> Result<Option<(u64, String)>> {
        match self.platform {
            Platform::GitHub => {
                let owner = self
                    .repo
                    .split('/')
                    .next()
                    .context("invalid Playbook repo")?;
                let url = format!(
                    "{}/repos/{}/pulls?state=open&head={}:{}&per_page=100",
                    self.api_base,
                    self.repo,
                    percent_encode(owner),
                    percent_encode(branch)
                );
                let response = self.get(&url)?;
                let Some(pr) = response.as_array().and_then(|items| items.first()) else {
                    return Ok(None);
                };
                Ok(Some((
                    required_u64(pr, "number")?,
                    required_string(pr, "html_url")?.to_string(),
                )))
            }
            Platform::GitLab => {
                let url = format!(
                    "{}/projects/{}/merge_requests?state=opened&source_branch={}",
                    self.api_base,
                    percent_encode(&self.repo),
                    percent_encode(branch)
                );
                let response = self.get(&url)?;
                let Some(pr) = response.as_array().and_then(|items| items.first()) else {
                    return Ok(None);
                };
                Ok(Some((
                    required_u64(pr, "iid")?,
                    required_string(pr, "web_url")?.to_string(),
                )))
            }
        }
    }

    fn update_open_pr(
        &self,
        number: u64,
        notice: &HealthNotice,
        action: GovernanceAction,
        branch: &str,
    ) -> Result<GovernanceCandidatePR> {
        match self.platform {
            Platform::GitHub => {
                let repo_url = format!("{}/repos/{}", self.api_base, self.repo);
                let reference = self.get(&format!(
                    "{repo_url}/git/ref/heads/{}",
                    percent_encode(branch)
                ))?;
                let head_sha = required_string(&reference["object"], "sha")?;
                let tree = self.github_tree(&repo_url, head_sha)?;
                let (rule_path, blob_sha) =
                    self.github_updated_blob(&repo_url, notice, action, branch, &tree)?;
                let new_tree: Value = self.post(
                    &format!("{repo_url}/git/trees"),
                    json!({
                        "base_tree": required_string(&tree, "sha")?,
                        "tree": [{"path": rule_path, "mode": "100644", "type": "blob", "sha": blob_sha}]
                    }),
                )?;
                let tree_sha = required_string(&new_tree, "sha")?;
                let title = pr_title(&notice.rule_id, action);
                let commit: Value = self.post(
                    &format!("{repo_url}/git/commits"),
                    json!({"message": title, "tree": tree_sha, "parents": [head_sha]}),
                )?;
                self.patch(
                    &format!("{repo_url}/git/refs/heads/{}", percent_encode(branch)),
                    json!({"sha": required_string(&commit, "sha")?}),
                )?;
                let pr: Value = self.patch(
                    &format!("{repo_url}/pulls/{number}"),
                    json!({"title": title, "body": pr_body(notice), "draft": true}),
                )?;
                candidate_from_pr(notice, action, branch, "number", "html_url", "updated", &pr)
            }
            Platform::GitLab => {
                let project_url =
                    format!("{}/projects/{}", self.api_base, percent_encode(&self.repo));
                let tree = self.gitlab_tree(&project_url, branch)?;
                let rule_path = find_rule_path(&tree, notice.rule_id.as_str())?;
                let file_url = format!(
                    "{project_url}/repository/files/{}/raw?ref={}",
                    percent_encode(&rule_path),
                    percent_encode(branch)
                );
                let raw = self
                    .agent
                    .get(&file_url)
                    .header("PRIVATE-TOKEN", &self.token)
                    .call()
                    .with_context(|| format!("reading Playbook rule {rule_path}"))?
                    .body_mut()
                    .read_to_string()
                    .context("decoding Playbook rule")?;
                let rule: RuleEntry =
                    serde_yaml_ng::from_str(&raw).context("parsing Playbook rule entry")?;
                self.put(
                    &format!(
                        "{project_url}/repository/files/{}",
                        percent_encode(&rule_path)
                    ),
                    json!({
                        "branch": branch,
                        "content": updated_rule_yaml(&rule, action)?,
                        "commit_message": pr_title(&notice.rule_id, action)
                    }),
                )?;
                let mr: Value = self.put(
                    &format!("{project_url}/merge_requests/{number}"),
                    json!({
                        "title": pr_title(&notice.rule_id, action),
                        "description": pr_body(notice)
                    }),
                )?;
                candidate_from_pr(notice, action, branch, "iid", "web_url", "updated", &mr)
            }
        }
    }

    fn github_tree(&self, repo_url: &str, commit_sha: &str) -> Result<Value> {
        let commit: Value = self.get(&format!("{repo_url}/git/commits/{commit_sha}"))?;
        let tree_sha = required_string(&commit["tree"], "sha")?;
        let tree: Value = self.get(&format!("{repo_url}/git/trees/{tree_sha}?recursive=1"))?;
        if tree.get("truncated").and_then(Value::as_bool) == Some(true) {
            bail!("GitHub tree response was truncated; refusing to guess the rule path");
        }
        Ok(tree)
    }

    fn github_updated_blob(
        &self,
        repo_url: &str,
        notice: &HealthNotice,
        action: GovernanceAction,
        reference: &str,
        tree: &Value,
    ) -> Result<(String, String)> {
        let rule_path = find_rule_path(tree, notice.rule_id.as_str())?;
        let file_url = format!(
            "{repo_url}/contents/{}?ref={}",
            percent_encode(&rule_path),
            percent_encode(reference)
        );
        let raw = self
            .agent
            .get(&file_url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github.raw+json")
            .header("User-Agent", "sker")
            .call()
            .with_context(|| format!("reading Playbook rule {rule_path}"))?
            .body_mut()
            .read_to_string()
            .context("decoding Playbook rule")?;
        let rule: RuleEntry =
            serde_yaml_ng::from_str(&raw).context("parsing Playbook rule entry")?;
        let blob: Value = self.post(
            &format!("{repo_url}/git/blobs"),
            json!({"content": updated_rule_yaml(&rule, action)?, "encoding": "utf-8"}),
        )?;
        Ok((rule_path, required_string(&blob, "sha")?.to_string()))
    }

    fn gitlab_tree(&self, project_url: &str, reference: &str) -> Result<Value> {
        let mut entries = Vec::new();
        let mut page = 1;
        loop {
            let url = format!(
                "{project_url}/repository/tree?recursive=true&per_page=100&ref={}&page={page}",
                percent_encode(reference)
            );
            let response = self.get(&url)?;
            let page_entries = response
                .as_array()
                .context("GitLab tree response is not an array")?;
            if page_entries.is_empty() {
                break;
            }
            entries.extend(page_entries.iter().cloned());
            if page_entries.len() < 100 {
                break;
            }
            page += 1;
        }
        Ok(Value::Array(entries))
    }

    fn create_candidate_pr(
        &self,
        notice: &HealthNotice,
        action: GovernanceAction,
        branch: &str,
    ) -> Result<GovernanceCandidatePR> {
        match self.platform {
            Platform::GitHub => self.create_github_pr(notice, action, branch),
            Platform::GitLab => self.create_gitlab_mr(notice, action, branch),
        }
    }

    fn create_github_pr(
        &self,
        notice: &HealthNotice,
        action: GovernanceAction,
        branch: &str,
    ) -> Result<GovernanceCandidatePR> {
        let repo_url = format!("{}/repos/{}", self.api_base, self.repo);
        let repository: Value = self.get(&repo_url)?;
        let default_branch = required_string(&repository, "default_branch")?;
        let reference_url = format!(
            "{repo_url}/git/ref/heads/{}",
            percent_encode(default_branch)
        );
        let reference: Value = self.get(&reference_url)?;
        let base_sha = required_string(&reference["object"], "sha")?;
        let tree = self.github_tree(&repo_url, base_sha)?;
        let (rule_path, blob_sha) =
            self.github_updated_blob(&repo_url, notice, action, default_branch, &tree)?;
        let new_tree: Value = self.post(
            &format!("{repo_url}/git/trees"),
            json!({
                "base_tree": required_string(&tree, "sha")?,
                "tree": [{"path": rule_path, "mode": "100644", "type": "blob", "sha": blob_sha}]
            }),
        )?;
        let tree_sha = required_string(&new_tree, "sha")?;
        let title = pr_title(&notice.rule_id, action);
        let commit: Value = self.post(
            &format!("{repo_url}/git/commits"),
            json!({"message": title, "tree": tree_sha, "parents": [base_sha]}),
        )?;
        let commit_sha = required_string(&commit, "sha")?;
        let ref_result = self.post(
            &format!("{repo_url}/git/refs"),
            json!({"ref": format!("refs/heads/{branch}"), "sha": commit_sha}),
        );
        if let Err(error) = ref_result {
            if !is_already_exists(&error) {
                return Err(error);
            }
            bail!(
                "candidate branch {branch} already exists without an open PR; refusing to overwrite it"
            );
        }
        let pr: Value = self.post(
            &format!("{repo_url}/pulls"),
            json!({
                "title": title,
                "head": branch,
                "base": default_branch,
                "body": pr_body(notice),
                "draft": true
            }),
        )?;
        candidate_from_pr(
            notice,
            action,
            branch,
            "number",
            "html_url",
            "candidate",
            &pr,
        )
    }

    fn create_gitlab_mr(
        &self,
        notice: &HealthNotice,
        action: GovernanceAction,
        branch: &str,
    ) -> Result<GovernanceCandidatePR> {
        let project_url = format!("{}/projects/{}", self.api_base, percent_encode(&self.repo));
        let project: Value = self.get(&project_url)?;
        let default_branch = required_string(&project, "default_branch")?;
        let tree = self.gitlab_tree(&project_url, default_branch)?;
        let rule_path = find_rule_path(&tree, notice.rule_id.as_str())?;
        let file_url = format!(
            "{project_url}/repository/files/{}/raw?ref={}",
            percent_encode(&rule_path),
            percent_encode(default_branch)
        );
        let raw = self
            .agent
            .get(&file_url)
            .header("PRIVATE-TOKEN", &self.token)
            .call()
            .with_context(|| format!("reading Playbook rule {rule_path}"))?
            .body_mut()
            .read_to_string()
            .context("decoding Playbook rule")?;
        let rule: RuleEntry =
            serde_yaml_ng::from_str(&raw).context("parsing Playbook rule entry")?;
        let updated = updated_rule_yaml(&rule, action)?;
        let branch_result = self.post(
            &format!("{project_url}/repository/branches"),
            json!({"branch": branch, "ref": default_branch}),
        );
        if let Err(error) = branch_result {
            if !is_already_exists(&error) {
                return Err(error);
            }
            bail!(
                "candidate branch {branch} already exists without an open MR; refusing to overwrite it"
            );
        }
        self.put(
            &format!(
                "{project_url}/repository/files/{}",
                percent_encode(&rule_path)
            ),
            json!({
                "branch": branch,
                "content": updated,
                "commit_message": pr_title(&notice.rule_id, action)
            }),
        )?;
        let mr: Value = self.post(
            &format!("{project_url}/merge_requests"),
            json!({
                "source_branch": branch,
                "target_branch": default_branch,
                "title": pr_title(&notice.rule_id, action),
                "description": pr_body(notice),
                "remove_source_branch": true
            }),
        )?;
        candidate_from_pr(notice, action, branch, "iid", "web_url", "candidate", &mr)
    }

    fn get(&self, url: &str) -> Result<Value> {
        let mut request = self.agent.get(url).header("User-Agent", "sker");
        match self.platform {
            Platform::GitHub => {
                request = request
                    .header("Authorization", &format!("Bearer {}", self.token))
                    .header("Accept", "application/vnd.github+json");
            }
            Platform::GitLab => request = request.header("PRIVATE-TOKEN", &self.token),
        }
        request
            .call()
            .with_context(|| format!("GET {url} failed"))?
            .body_mut()
            .read_json()
            .context("decoding Forge API response")
    }

    fn post(&self, url: &str, body: Value) -> Result<Value> {
        let mut request = self.agent.post(url).header("User-Agent", "sker");
        match self.platform {
            Platform::GitHub => {
                request = request
                    .header("Authorization", &format!("Bearer {}", self.token))
                    .header("Accept", "application/vnd.github+json");
            }
            Platform::GitLab => request = request.header("PRIVATE-TOKEN", &self.token),
        }
        request
            .send_json(body)
            .with_context(|| format!("POST {url} failed"))?
            .body_mut()
            .read_json()
            .context("decoding Forge API response")
    }

    fn put(&self, url: &str, body: Value) -> Result<Value> {
        let mut request = self.agent.put(url).header("User-Agent", "sker");
        match self.platform {
            Platform::GitHub => {
                request = request
                    .header("Authorization", &format!("Bearer {}", self.token))
                    .header("Accept", "application/vnd.github+json");
            }
            Platform::GitLab => request = request.header("PRIVATE-TOKEN", &self.token),
        }
        request
            .send_json(body)
            .with_context(|| format!("PUT {url} failed"))?
            .body_mut()
            .read_json()
            .context("decoding Forge API response")
    }

    fn patch(&self, url: &str, body: Value) -> Result<Value> {
        let mut request = self.agent.patch(url).header("User-Agent", "sker");
        match self.platform {
            Platform::GitHub => {
                request = request
                    .header("Authorization", &format!("Bearer {}", self.token))
                    .header("Accept", "application/vnd.github+json");
            }
            Platform::GitLab => request = request.header("PRIVATE-TOKEN", &self.token),
        }
        request
            .send_json(body)
            .with_context(|| format!("PATCH {url} failed"))?
            .body_mut()
            .read_json()
            .context("decoding Forge API response")
    }
}

fn candidate_from_pr(
    notice: &HealthNotice,
    action: GovernanceAction,
    branch: &str,
    number_field: &str,
    url_field: &str,
    state: &str,
    pr: &Value,
) -> Result<GovernanceCandidatePR> {
    Ok(GovernanceCandidatePR {
        rule_id: notice.rule_id.to_string(),
        action,
        pr_number: Some(required_u64(pr, number_field)?),
        pr_url: Some(required_string(pr, url_field)?.to_string()),
        branch_name: Some(branch.to_string()),
        evidence_digest: evidence_digest(notice)?,
        evidence_summary: notice.message.clone(),
        state: state.into(),
    })
}

fn find_rule_path(tree: &Value, rule_id: &str) -> Result<String> {
    let entries = tree
        .get("tree")
        .or_else(|| tree.as_array().map(|_| tree))
        .and_then(Value::as_array)
        .context("Forge tree response has no tree array")?;
    for entry in entries {
        if entry
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t != "blob")
        {
            continue;
        }
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let stem = file_name
            .strip_suffix(".yaml")
            .or_else(|| file_name.strip_suffix(".yml"))
            .unwrap_or(file_name);
        if stem == rule_id {
            return Ok(path.to_string());
        }
    }
    bail!("rule {rule_id} was not found in the Playbook repository")
}

fn updated_rule_yaml(rule: &RuleEntry, action: GovernanceAction) -> Result<String> {
    let days = match action {
        GovernanceAction::Renew => 90,
        GovernanceAction::Review => 30,
        GovernanceAction::Archive | GovernanceAction::Downgrade => {
            bail!("governance action {:?} cannot update review_by", action)
        }
    };
    let review_by = Timestamp::now()
        .checked_add_hours(i64::from(days) * 24)
        .context("review date overflow")?
        .date_utc();
    let mut updated = rule.clone();
    updated.lifecycle.review_by = Some(review_by);
    Ok(serde_yaml_ng::to_string(&updated)?)
}

fn pr_title(rule_id: &sker_schema::RuleId, action: GovernanceAction) -> String {
    format!("governance: {action:?} {rule_id}")
}

fn pr_body(notice: &HealthNotice) -> String {
    format!(
        "Candidate governance update generated from Ledger health evidence.\n\n- Rule: `{}`\n- Status: `{}`\n- Samples: {}\n- Evidence: {}\n\nHuman review is required; this PR must not be auto-merged.",
        notice.rule_id,
        notice.status.as_str(),
        notice.sample_count,
        notice.message
    )
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .with_context(|| format!("Forge API response is missing string field {field}"))
}

fn required_u64(value: &Value, field: &str) -> Result<u64> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .with_context(|| format!("Forge API response is missing integer field {field}"))
}

fn is_already_exists(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<ureq::Error>(),
        Some(ureq::Error::StatusCode(409 | 422))
    )
}

fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_url_and_review_date_are_normalized() -> Result<()> {
        assert_eq!(
            normalize_review_by(Some(Value::String("2027-01-02".into())))?,
            Some(CalendarDate::from_ymd(2027, 1, 2)?)
        );
        assert_eq!(
            normalize_review_by(Some(Value::String("2027-01-02T03:04:05Z".into())))?,
            Some(CalendarDate::from_ymd(2027, 1, 2)?)
        );
        assert_eq!(
            percent_encode("group/project rules"),
            "group%2Fproject%20rules"
        );
        Ok(())
    }

    #[test]
    fn governance_branch_is_stable() {
        let rule_id = sker_schema::RuleId::new("sql.no-drop").unwrap();
        assert_eq!(
            branch_name(&rule_id, GovernanceAction::Review),
            "sker/governance/sql.no-drop-review"
        );
    }

    #[test]
    fn find_rule_path_matches_yaml_stem() {
        let tree = json!({"tree": [
            {"path": "rules/go.no-fmt-printf.yaml", "type": "blob"},
            {"path": "rules/sql.no-drop.yml", "type": "blob"}
        ]});
        assert_eq!(
            find_rule_path(&tree, "sql.no-drop").unwrap(),
            "rules/sql.no-drop.yml"
        );
    }
}
