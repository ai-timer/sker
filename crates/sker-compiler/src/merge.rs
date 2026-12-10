use sker_schema::{
    CompileError, OverrideGraph, RuleEntry, RuleSeverity, RuleSource, RuleSourceKind, SourceLock,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub(crate) fn merge(
    sources: &[RuleSource],
    fixtures: bool,
    source_roots: &BTreeMap<String, PathBuf>,
) -> Result<(Vec<SourceLock>, Vec<RuleEntry>), CompileError> {
    merge_layered(sources, &BTreeSet::new(), fixtures, source_roots)
}

/// Merges sources that may originate from different Monorepo layers.
///
/// `ancestor_source_ids` names the sources contributed by ancestor layers. A rule
/// coming from an ancestor layer (or from a central playbook) is protected: no
/// descendant layer may redefine it with a weaker severity, attach exemptions to
/// it, or override it with a weaker rule.
pub(crate) fn merge_layered(
    sources: &[RuleSource],
    ancestor_source_ids: &BTreeSet<String>,
    fixtures: bool,
    source_roots: &BTreeMap<String, PathBuf>,
) -> Result<(Vec<SourceLock>, Vec<RuleEntry>), CompileError> {
    let mut locks = Vec::new();
    let mut rules = BTreeMap::<String, (RuleEntry, bool)>::new();
    for source in sources {
        source
            .lock
            .validate()
            .map_err(|e| CompileError::BundleSerialization {
                detail: e.to_string(),
            })?;
        locks.push(source.lock.clone());
        let protected_origin = is_protected_origin(source, ancestor_source_ids);
        for rule in &source.rules {
            rule.validate().map_err(|e| CompileError::InvalidEntry {
                rule_id: Some(rule.rule_id.clone()),
                detail: e.to_string(),
            })?;
            match rules.get(&rule.rule_id) {
                None => {
                    rules.insert(rule.rule_id.clone(), (rule.clone(), protected_origin));
                }
                Some((existing, existing_protected)) => {
                    if *existing_protected && !protected_origin && weakens(existing, rule) {
                        return Err(CompileError::CentralBlockDowngrade {
                            rule_id: rule.rule_id.clone(),
                            override_id: source.lock.source_id.clone(),
                        });
                    }
                    return Err(CompileError::RuleConflict {
                        rule_ids: vec![rule.rule_id.clone()],
                    });
                }
            }
        }
    }

    let mut graph = OverrideGraph::default();
    for (rule, _) in rules.values() {
        graph.add_rule(rule);
    }
    if let Err(CompileError::OverrideCycle { rule_ids }) = graph.topological_order() {
        return Err(CompileError::OverrideCycle { rule_ids });
    }

    for (id, (rule, protected)) in &rules {
        if !protected || rule.severity != RuleSeverity::Block {
            continue;
        }
        for source in sources
            .iter()
            .filter(|source| !is_protected_origin(source, ancestor_source_ids))
        {
            for candidate in &source.rules {
                let targets = candidate
                    .overrides
                    .iter()
                    .any(|edge| edge.target_rule_id == *id);
                if targets
                    && (candidate.severity != RuleSeverity::Block
                        || !candidate.exemptions.is_empty())
                {
                    return Err(CompileError::CentralBlockDowngrade {
                        rule_id: id.clone(),
                        override_id: candidate.rule_id.clone(),
                    });
                }
            }
        }
    }

    let mut seen = BTreeSet::new();
    for lock in &locks {
        if !seen.insert((&lock.source_id, &lock.version)) {
            return Err(CompileError::RuleConflict {
                rule_ids: vec![lock.source_id.clone()],
            });
        }
    }
    let rules: Vec<_> = rules.into_values().map(|(rule, _)| rule).collect();
    if fixtures {
        let rule_roots = sources
            .iter()
            .filter_map(|source| {
                source_roots
                    .get(&source.lock.source_id)
                    .map(|root| (source.lock.source_id.clone(), root.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        let roots_by_rule = rules
            .iter()
            .filter_map(|rule| {
                sources
                    .iter()
                    .find(|source| {
                        source
                            .rules
                            .iter()
                            .any(|entry| entry.rule_id == rule.rule_id)
                    })
                    .and_then(|source| rule_roots.get(&source.lock.source_id))
                    .map(|root| (rule.rule_id.clone(), root.clone()))
            })
            .collect::<BTreeMap<_, _>>();
        crate::fixtures::validate_fixtures_with_roots(&rules, &roots_by_rule)?;
    }
    Ok((locks, rules))
}

fn is_protected_origin(source: &RuleSource, ancestor_source_ids: &BTreeSet<String>) -> bool {
    source.lock.kind == RuleSourceKind::CentralPlaybook
        || ancestor_source_ids.contains(&source.lock.source_id)
}

fn weakens(protected: &RuleEntry, candidate: &RuleEntry) -> bool {
    protected.severity == RuleSeverity::Block
        && (candidate.severity != RuleSeverity::Block || !candidate.exemptions.is_empty())
}
