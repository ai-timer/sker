//! Reciprocal Rank Fusion (RRF) combining Tantivy BM25 lexical recall and dense vector semantic recall.
use sker_schema::{RecallTrack, RepoPath, RuleBundle, RuleEntry, RuleId, RuleMatch};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_RRF_K: usize = 60;

#[derive(Debug, Clone)]
pub struct ScoredCandidate {
    pub rule_index: usize,
    pub rrf_score: f64,
    pub track: RecallTrack,
}

/// Perform Reciprocal Rank Fusion over lexical and semantic hit rankings.
///
/// Guaranteed property (FR-015): All candidates present in `lexical_hits` are preserved in the
/// output candidate set.
pub fn reciprocal_rank_fusion(
    lexical_hits: &[(usize, f64)],
    semantic_hits: &[(usize, f64)],
    bundle: &RuleBundle,
    limit: usize,
    rrf_k: usize,
) -> Vec<RuleMatch> {
    let mut scores: BTreeMap<usize, f64> = BTreeMap::new();
    let mut in_lexical: HashSet<usize> = HashSet::new();
    let mut in_semantic: HashSet<usize> = HashSet::new();

    let k = rrf_k.max(1) as f64;

    for (rank, (idx, _score)) in lexical_hits.iter().enumerate() {
        in_lexical.insert(*idx);
        let rrf_inc = 1.0 / (k + (rank + 1) as f64);
        *scores.entry(*idx).or_insert(0.0) += rrf_inc;
    }

    for (rank, (idx, _score)) in semantic_hits.iter().enumerate() {
        in_semantic.insert(*idx);
        let rrf_inc = 1.0 / (k + (rank + 1) as f64);
        *scores.entry(*idx).or_insert(0.0) += rrf_inc;
    }

    let mut candidates: Vec<ScoredCandidate> = scores
        .into_iter()
        .map(|(rule_index, rrf_score)| {
            let is_lex = in_lexical.contains(&rule_index);
            let is_sem = in_semantic.contains(&rule_index);
            let track = match (is_lex, is_sem) {
                (true, true) => RecallTrack::Both,
                (true, false) => RecallTrack::Lexical,
                (false, true) => RecallTrack::Semantic,
                (false, false) => RecallTrack::Lexical,
            };
            ScoredCandidate {
                rule_index,
                rrf_score,
                track,
            }
        })
        .collect();

    // Sort by RRF score descending, tie break deterministically by rule_id
    candidates.sort_by(|a, b| {
        b.rrf_score.total_cmp(&a.rrf_score).then_with(|| {
            let id_a = bundle
                .rules
                .get(a.rule_index)
                .map(|r| r.rule_id.as_str())
                .unwrap_or("");
            let id_b = bundle
                .rules
                .get(b.rule_index)
                .map(|r| r.rule_id.as_str())
                .unwrap_or("");
            id_a.cmp(id_b)
        })
    });

    // Normalize RRF scores to 0.0..=0.95 range
    let max_score = candidates
        .first()
        .map(|c| c.rrf_score)
        .unwrap_or(1.0)
        .max(1e-9);

    // Apply limit, but ensure all lexical hits are preserved if possible
    let truncated_candidates = if candidates.len() > limit {
        let mut selected = Vec::new();
        let mut lexical_remaining: HashSet<usize> = in_lexical.clone();

        for cand in candidates {
            if selected.len() < limit || lexical_remaining.contains(&cand.rule_index) {
                lexical_remaining.remove(&cand.rule_index);
                selected.push(cand);
            }
        }
        selected
    } else {
        candidates
    };

    truncated_candidates
        .into_iter()
        .filter_map(|cand| {
            bundle.rules.get(cand.rule_index).map(|rule| {
                let norm_score = ((cand.rrf_score / max_score) * 0.95).clamp(0.0, 0.95);
                as_hybrid_match(rule, norm_score, cand.track)
            })
        })
        .collect()
}

fn as_hybrid_match(rule: &RuleEntry, score: f64, track: RecallTrack) -> RuleMatch {
    RuleMatch {
        rule_id: RuleId::new(rule.rule_id.clone())
            .expect("rule identity must satisfy RuleEntry validation"),
        title: rule.title.clone(),
        domain: rule.domain.clone(),
        severity: rule.severity,
        track: rule.track,
        paths: rule
            .scope
            .include_paths
            .iter()
            .map(|path| RepoPath::new(path).expect("rule scope must contain repository paths"))
            .collect(),
        summary: rule.description.clone(),
        score,
        recall_track: Some(track),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sker_schema::{BundleMetadata, RuleSourceKind, SourceLock, compute_bundle_sha256};

    fn sample_rule(id: &str) -> RuleEntry {
        let mut rule: RuleEntry = serde_yaml_ng::from_str(include_str!(
            "../../../examples/sample-playbook/rules/go-no-logging.yaml"
        ))
        .unwrap();
        rule.rule_id = id.to_string();
        rule
    }

    fn sample_bundle(rules: Vec<RuleEntry>) -> RuleBundle {
        let lock = SourceLock {
            kind: RuleSourceKind::RepositoryLocal,
            source_id: "test".into(),
            version: "1".into(),
            content_hash: "a".repeat(64),
        };
        let hash = compute_bundle_sha256(std::slice::from_ref(&lock), &rules).unwrap();
        RuleBundle {
            schema_version: "sker.bundle/v1".into(),
            bundle_id: hash.clone(),
            bundle_sha256: hash,
            sources: vec![lock],
            rules,
            metadata: BundleMetadata {
                created_at: "2026-11-25T00:00:00Z".parse().unwrap(),
                compiler_version: "test".into(),
            },
        }
    }

    #[test]
    fn test_rrf_recall_tracks_and_preservation() {
        let bundle = sample_bundle(vec![
            sample_rule("rule-0"),
            sample_rule("rule-1"),
            sample_rule("rule-2"),
        ]);

        // rule-0 in lexical only
        // rule-1 in both
        // rule-2 in semantic only
        let lexical = vec![(0, 0.9), (1, 0.8)];
        let semantic = vec![(1, 0.95), (2, 0.7)];

        let matches = reciprocal_rank_fusion(&lexical, &semantic, &bundle, 10, 60);

        assert_eq!(matches.len(), 3);
        // rule-1 was in both, so its RRF score should be highest
        assert_eq!(matches[0].rule_id.as_str(), "rule-1");
        assert_eq!(matches[0].recall_track, Some(RecallTrack::Both));

        let r0 = matches
            .iter()
            .find(|m| m.rule_id.as_str() == "rule-0")
            .unwrap();
        assert_eq!(r0.recall_track, Some(RecallTrack::Lexical));

        let r2 = matches
            .iter()
            .find(|m| m.rule_id.as_str() == "rule-2")
            .unwrap();
        assert_eq!(r2.recall_track, Some(RecallTrack::Semantic));

        // Test limit truncation preserves all lexical hits
        let truncated = reciprocal_rank_fusion(&lexical, &semantic, &bundle, 1, 60);
        let ids: Vec<_> = truncated.iter().map(|m| m.rule_id.as_str()).collect();
        // Both lexical hits rule-0 and rule-1 must be preserved
        assert!(ids.contains(&"rule-0"));
        assert!(ids.contains(&"rule-1"));
    }
}
