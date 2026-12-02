use anyhow::{Context, Result, bail};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use sker_analyzer::CredentialError;
use sker_schema::{
    AdjudicationAction, AdjudicationContext, AdjudicationPermission, AdjudicationValidity,
    AgentCredential, CheckReport, CheckStatus, EscalateAdjudication, SemanticVerdictState,
    Timestamp,
};
use std::{fs, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RejectionReason {
    SelfApproval,
    StaleHead,
    UnknownRule,
    MalformedCommand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct RejectedAdjudication {
    rule_id: String,
    approver_login: String,
    reason: RejectionReason,
}

#[derive(Debug, Serialize)]
struct VerifiedAdjudication {
    rule_id: String,
    approver_login: String,
    approver_id: u64,
    approver_permission: AdjudicationPermission,
    head_sha: String,
    pr_number: u64,
    comment_id: u64,
    approved_at: Timestamp,
}

impl From<EscalateAdjudication> for VerifiedAdjudication {
    fn from(value: EscalateAdjudication) -> Self {
        Self {
            rule_id: value.rule_id,
            approver_login: value.approver_login,
            approver_id: value.approver_id,
            approver_permission: value.approver_permission,
            head_sha: value.head_sha,
            pr_number: value.pr_number,
            comment_id: value.comment_id,
            approved_at: value.approved_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct VerificationOutput {
    status: CheckStatus,
    verified_adjudications: Vec<VerifiedAdjudication>,
    rejected_adjudications: Vec<RejectedAdjudication>,
    remaining_escalate_rules: Vec<String>,
}

pub fn run(
    credential_path: &Path,
    report_path: &Path,
    adjudications: Option<&str>,
    pr_context: Option<&str>,
) -> Result<()> {
    let credential: AgentCredential = serde_json::from_str(
        &fs::read_to_string(credential_path)
            .with_context(|| format!("cannot read credential {}", credential_path.display()))?,
    )
    .context("credential is malformed")?;
    let report: CheckReport = serde_json::from_str(
        &fs::read_to_string(report_path)
            .with_context(|| format!("cannot read CheckReport {}", report_path.display()))?,
    )
    .context("CheckReport is malformed")?;

    if report.schema_version != "sker.check-report/v1" {
        bail!("unsupported CheckReport schema_version");
    }
    if credential.schema_version != "sker.agent-credential/v1" {
        bail!("unsupported credential schema_version");
    }
    if credential.credential_blake3.as_str().len() != 64 {
        bail!("credential_blake3 must be 64 lowercase hex characters");
    }
    for verdict in &credential.semantic_verdicts {
        if verdict.declaration.trim().is_empty() {
            bail!(
                "semantic verdict for '{}' has an empty declaration",
                verdict.rule_id
            );
        }
    }

    let report_escalate_rules: Vec<String> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.track == sker_schema::RuleTrack::Semantic
                && finding.disposition == sker_schema::FindingDisposition::PendingSemantic
        })
        .map(|finding| finding.rule_id.clone())
        .collect();
    let mut required = report_escalate_rules.clone();
    required.extend(
        credential
            .semantic_verdicts
            .iter()
            .filter(|verdict| verdict.state == SemanticVerdictState::Escalate)
            .map(|verdict| verdict.rule_id.to_string()),
    );
    required.sort();
    required.dedup();
    let escalations = match sker_analyzer::verify_credential(
        &credential,
        &report.bundle_sha256,
        &report.diff_tree_hash,
        &required,
    ) {
        Ok(()) => vec![],
        Err(CredentialError::RequiresEscalation(rules)) => rules,
        Err(error) => bail!("credential verification failed: {error:?}"),
    };

    let (adjudications, context) = match (adjudications, pr_context) {
        (None, None) => (vec![], None),
        (Some(adjudications), Some(pr_context)) => (
            read_adjudications(adjudications)?,
            Some(read_pr_context(pr_context)?),
        ),
        (Some(_), None) => bail!("--pr-context is required with --adjudications"),
        (None, Some(_)) => bail!("--adjudications is required with --pr-context"),
    };
    let mut verified: Vec<VerifiedAdjudication> = vec![];
    let mut rejected = vec![];
    for adjudication in adjudications {
        match validate_adjudication(&adjudication, context.as_ref(), &report_escalate_rules) {
            Ok(()) => verified.push(adjudication.into()),
            Err(reason) => rejected.push(RejectedAdjudication {
                rule_id: adjudication.rule_id,
                approver_login: adjudication.approver_login,
                reason,
            }),
        }
    }

    let mut audit_events = Vec::new();
    audit_events.extend(verified.iter().map(|item| (item.rule_id.as_str(), true)));
    audit_events.extend(rejected.iter().map(|item| (item.rule_id.as_str(), false)));
    super::telemetry::report_adjudication_events(&report.bundle_sha256, &audit_events);

    let verified_rules: Vec<&str> = verified
        .iter()
        .map(|adjudication| adjudication.rule_id.as_str())
        .collect();
    let mut remaining: Vec<String> = escalations
        .into_iter()
        .filter(|rule_id| !verified_rules.contains(&rule_id.as_str()))
        .collect();
    remaining.sort();
    remaining.dedup();
    let blocked = !remaining.is_empty() || !rejected.is_empty();
    let output = VerificationOutput {
        status: if blocked {
            CheckStatus::Blocked
        } else {
            CheckStatus::Passed
        },
        verified_adjudications: verified,
        rejected_adjudications: rejected,
        remaining_escalate_rules: remaining,
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    if blocked {
        std::process::exit(1);
    }
    Ok(())
}

fn read_json_input<T: DeserializeOwned>(raw: &str, label: &str) -> Result<T> {
    let trimmed = raw.trim();
    let text = if let Some(path) = trimmed.strip_prefix('@') {
        fs::read_to_string(path).with_context(|| format!("cannot read {label} file {path}"))?
    } else if trimmed.starts_with('[') || trimmed.starts_with('{') {
        trimmed.to_string()
    } else {
        fs::read_to_string(trimmed)
            .with_context(|| format!("cannot read {label} file {trimmed}"))?
    };
    serde_json::from_str(&text).with_context(|| format!("{label} JSON is malformed"))
}

fn read_adjudications(raw: &str) -> Result<Vec<EscalateAdjudication>> {
    let value = read_json_input::<Value>(raw, "adjudications")?;
    let items = value
        .as_array()
        .context("adjudications JSON must be an array")?;
    items
        .iter()
        .map(|item| {
            validate_object_keys(
                item,
                &[
                    "rule_id",
                    "approver_login",
                    "approver_id",
                    "approver_permission",
                    "head_sha",
                    "pr_number",
                    "comment_id",
                    "approved_at",
                ],
                "adjudication",
            )?;
            serde_json::from_value(item.clone()).context("adjudication JSON is malformed")
        })
        .collect()
}

fn read_pr_context(raw: &str) -> Result<AdjudicationContext> {
    let value = read_json_input::<Value>(raw, "PR context")?;
    validate_object_keys(
        &value,
        &["pr_number", "head_sha", "author_login", "repository"],
        "PR context",
    )?;
    let context: AdjudicationContext =
        serde_json::from_value(value).context("PR context JSON is malformed")?;
    validate_context(context)
}

fn validate_object_keys(value: &Value, allowed: &[&str], label: &str) -> Result<()> {
    let object = value
        .as_object()
        .with_context(|| format!("{label} must be an object"))?;
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            bail!("{label} contains unsupported field {key}");
        }
    }
    Ok(())
}

fn validate_context(context: AdjudicationContext) -> Result<AdjudicationContext> {
    if context.pr_number == 0 {
        bail!("PR context pr_number must be positive");
    }
    if !is_sha1(&context.head_sha) {
        bail!("PR context head_sha must be 40 lowercase hex characters");
    }
    if context.author_login.trim().is_empty() {
        bail!("PR context author_login must not be empty");
    }
    if context
        .repository
        .as_ref()
        .is_some_and(|repo| repo.trim().is_empty())
    {
        bail!("PR context repository must not be empty");
    }
    Ok(context)
}

fn validate_adjudication(
    adjudication: &EscalateAdjudication,
    context: Option<&AdjudicationContext>,
    escalate_rules: &[String],
) -> std::result::Result<(), RejectionReason> {
    let context = context.ok_or(RejectionReason::MalformedCommand)?;
    if adjudication.rule_id.is_empty()
        || adjudication.rule_id.len() > 128
        || adjudication.approver_login.trim().is_empty()
        || adjudication.approver_id == 0
        || adjudication.pr_number == 0
        || adjudication.comment_id == 0
        || !is_sha1(&adjudication.head_sha)
        || adjudication.pr_number != context.pr_number
        || adjudication.action == Some(AdjudicationAction::Reject)
        || adjudication.validity == Some(AdjudicationValidity::Revoked)
    {
        return Err(RejectionReason::MalformedCommand);
    }
    if adjudication
        .approver_login
        .trim()
        .eq_ignore_ascii_case(context.author_login.trim())
    {
        return Err(RejectionReason::SelfApproval);
    }
    if adjudication.validity == Some(AdjudicationValidity::StaleHead)
        || adjudication.head_sha != context.head_sha
    {
        return Err(RejectionReason::StaleHead);
    }
    if !escalate_rules
        .iter()
        .any(|rule_id| rule_id == &adjudication.rule_id)
    {
        return Err(RejectionReason::UnknownRule);
    }
    Ok(())
}

fn is_sha1(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{AdjudicationPermission, Timestamp};

    fn context() -> AdjudicationContext {
        AdjudicationContext {
            pr_number: 7,
            head_sha: "a".repeat(40),
            author_login: "author".into(),
            repository: None,
        }
    }

    fn adjudication() -> EscalateAdjudication {
        EscalateAdjudication {
            rule_id: "semantic.rule".into(),
            approver_login: "reviewer".into(),
            approver_id: 2,
            approver_permission: AdjudicationPermission::Write,
            head_sha: "a".repeat(40),
            pr_number: 7,
            comment_id: 3,
            approved_at: Timestamp::now(),
            action: Some(AdjudicationAction::Approve),
            validity: Some(AdjudicationValidity::Valid),
        }
    }

    #[test]
    fn validates_non_author_current_head_adjudication() {
        assert!(
            validate_adjudication(
                &adjudication(),
                Some(&context()),
                &["semantic.rule".to_string()]
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_self_stale_unknown_and_revoked_adjudications() {
        let context = context();
        let escalate_rules = ["semantic.rule".to_string()];
        let mut self_approval = adjudication();
        self_approval.approver_login = " author ".into();
        assert_eq!(
            validate_adjudication(&self_approval, Some(&context), &escalate_rules),
            Err(RejectionReason::SelfApproval)
        );

        let mut stale = adjudication();
        stale.head_sha = "b".repeat(40);
        assert_eq!(
            validate_adjudication(&stale, Some(&context), &escalate_rules),
            Err(RejectionReason::StaleHead)
        );

        let mut unknown = adjudication();
        unknown.rule_id = "unknown.rule".into();
        assert_eq!(
            validate_adjudication(&unknown, Some(&context), &escalate_rules),
            Err(RejectionReason::UnknownRule)
        );

        let mut revoked = adjudication();
        revoked.validity = Some(AdjudicationValidity::Revoked);
        assert_eq!(
            validate_adjudication(&revoked, Some(&context), &escalate_rules),
            Err(RejectionReason::MalformedCommand)
        );
    }

    #[test]
    fn rejects_unknown_input_fields() {
        let error = read_pr_context(
            r#"{"pr_number":7,"head_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","author_login":"author","extra":true}"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unsupported field extra"));
    }

    #[test]
    fn reads_path_at_path_and_inline_json() {
        let root = std::env::temp_dir().join(format!("sker-adjudication-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("adjudications.json");
        std::fs::write(&path, "[]").unwrap();
        let from_path =
            read_json_input::<Vec<serde_json::Value>>(path.to_str().unwrap(), "adjudications")
                .unwrap();
        let from_at = read_json_input::<Vec<serde_json::Value>>(
            &format!("@{}", path.display()),
            "adjudications",
        )
        .unwrap();
        let from_inline = read_json_input::<Vec<serde_json::Value>>("[]", "adjudications").unwrap();
        assert!(from_path.is_empty() && from_at.is_empty() && from_inline.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
