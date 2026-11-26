pub mod fixtures;
pub mod generalize;

use sker_schema::{
    CaptureEngine, CaptureError, CaptureInput, CaptureProposal, CaptureReport, CaptureStatus,
    ProposalState, RuleBundle,
};
use std::fs;
use std::path::Path;

#[derive(Debug, Default, Clone, Copy)]
pub struct RuleCapturer;

impl CaptureEngine for RuleCapturer {
    fn capture_preview(
        &self,
        _bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError> {
        let pattern_info = match generalize::generalize_pattern(input) {
            Ok(g) => g,
            Err(CaptureError::NotDeterministic { reason }) => {
                return Ok(CaptureReport {
                    status: CaptureStatus::NotDeterministic,
                    entry: None,
                    fixture_results: vec![],
                    reason,
                });
            }
            Err(CaptureError::UnsupportedLanguage { language }) => {
                return Ok(CaptureReport {
                    status: CaptureStatus::UnsupportedLanguage,
                    entry: None,
                    fixture_results: vec![],
                    reason: format!("Language '{language}' is not supported for capture"),
                });
            }
            Err(e) => return Err(e),
        };

        fixtures::synthesize_and_verify(input, &pattern_info)
    }

    fn capture(
        &self,
        bundle: &RuleBundle,
        input: &CaptureInput,
    ) -> Result<CaptureReport, CaptureError> {
        let report = self.capture_preview(bundle, input)?;

        if let (CaptureStatus::PendingCreated, Some(entry)) = (report.status, &report.entry) {
            let digest = blake3::hash(format!("{}:{}", entry.rule_id, input.snippet).as_bytes())
                .to_hex()
                .to_string();
            let proposal_id = format!("prop-{}", &digest[..12]);

            let proposal = CaptureProposal {
                proposal_id: proposal_id.clone(),
                state: ProposalState::Pending,
                entry: entry.clone(),
                created_at: "2026-11-24T20:00:00Z".into(),
            };

            let proposals_dir = Path::new(".sker/proposals");
            if let Ok(()) = fs::create_dir_all(proposals_dir) {
                let file_path = proposals_dir.join(format!("{proposal_id}.json"));
                if let Ok(json) = serde_json::to_string_pretty(&proposal) {
                    let _ = fs::write(file_path, json);
                }
            }
        }

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleMetadata, CaptureExpected, Language};

    fn test_bundle() -> RuleBundle {
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: "test".into(),
            bundle_sha256: "0".repeat(64),
            sources: vec![],
            rules: vec![],
            metadata: BundleMetadata {
                created_at: "2026-11-24T20:00:00Z".into(),
                compiler_version: "0.2.0".into(),
            },
        }
    }

    #[test]
    fn test_capture_preview_pending_created() {
        let capturer = RuleCapturer;
        let bundle = test_bundle();
        let input = CaptureInput {
            language: Language::Sql,
            intent: "Forbid DROP database or tables".into(),
            snippet: "DROP TABLE users;".into(),
            expected: CaptureExpected::Forbid,
            domain: Some("sql.safety".into()),
            title: Some("Forbid drop table".into()),
            synonyms: None,
        };

        let report = capturer
            .capture_preview(&bundle, &input)
            .expect("capture_preview");
        assert_eq!(report.status, CaptureStatus::PendingCreated);
        assert!(report.entry.is_some());
        let entry = report.entry.unwrap();
        assert_eq!(entry.track, sker_schema::RuleTrack::Deterministic);
        assert_eq!(entry.severity, sker_schema::RuleSeverity::Block);
        assert_eq!(report.fixture_results.len(), 2);
    }

    #[test]
    fn test_capture_preview_rejects_ambiguous() {
        let capturer = RuleCapturer;
        let bundle = test_bundle();
        let input = CaptureInput {
            language: Language::Go,
            intent: "be nice".into(),
            snippet: "write clean and secure code".into(),
            expected: CaptureExpected::Forbid,
            domain: None,
            title: None,
            synonyms: None,
        };

        let report = capturer.capture_preview(&bundle, &input).expect("report");
        assert_eq!(report.status, CaptureStatus::NotDeterministic);
        assert!(report.entry.is_none());
    }
}
