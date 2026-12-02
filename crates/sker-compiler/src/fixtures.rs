use ast_grep_core::matcher::Pattern;
use ast_grep_language::{LanguageExt, SupportLang};
use sker_schema::{
    CompileError, EntryFixture, FixturePolarity, FixtureTrigger, Language, RuleEntry, RuleTrack,
    normalize_repo_path,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn fixture_path(path: &str, source_root: Option<&Path>) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let normalized = normalize_repo_path(path).unwrap_or_else(|_| path.to_string());
    if let Some(root) = source_root {
        let from_source = root.join(&normalized);
        if from_source.exists() {
            return from_source;
        }
    }
    if p.exists() {
        return p.to_path_buf();
    }
    let from_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../")
        .join(&normalized);
    if from_manifest.exists() {
        return from_manifest;
    }
    p.to_path_buf()
}

fn matcher_error(rule: &RuleEntry, detail: impl Into<String>) -> CompileError {
    CompileError::InvalidEntry {
        rule_id: Some(rule.rule_id.clone()),
        detail: detail.into(),
    }
}

fn resolve_detector_yaml(
    rule: &RuleEntry,
    source_root: Option<&Path>,
) -> Result<Option<String>, CompileError> {
    if let Some(ref content) = rule.detector_content {
        return Ok(Some(content.clone()));
    }
    let Some(det_ref) = rule.detector.as_deref().or_else(|| {
        rule.signals
            .iter()
            .find_map(|signal| signal.detector.as_deref())
    }) else {
        return Ok(None);
    };
    if det_ref.contains('\n')
        || (det_ref.contains(':') && !det_ref.ends_with(".yaml") && !det_ref.ends_with(".yml"))
    {
        return Ok(Some(det_ref.to_string()));
    }
    if det_ref.starts_with('/') || det_ref.starts_with('\\') {
        return Err(matcher_error(
            rule,
            format!("invalid detector path {det_ref}: absolute path prefixes are forbidden"),
        ));
    }
    let normalized = normalize_repo_path(det_ref)
        .map_err(|error| matcher_error(rule, format!("invalid detector path: {error}")))?;
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../");
    let mut candidates = vec![repo_root.join(&normalized)];
    if let Some(root) = source_root {
        candidates.insert(0, root.join(&normalized));
    }
    candidates.push(repo_root.join("examples/sample-playbook").join(&normalized));
    for candidate in candidates {
        if candidate.exists() {
            return fs::read_to_string(&candidate).map(Some).map_err(|error| {
                matcher_error(
                    rule,
                    format!("reading detector {}: {error}", candidate.display()),
                )
            });
        }
    }
    Err(matcher_error(
        rule,
        format!("detector '{det_ref}' could not be resolved"),
    ))
}

fn signal_language(language: &Language) -> Option<SupportLang> {
    let alias = match language {
        Language::Go => "go",
        Language::Python => "python",
        Language::Typescript => "typescript",
        Language::Yaml | Language::Infra => "yaml",
        Language::Rust => "rust",
        Language::Hcl => "hcl",
        Language::Java => "java",
        Language::Any | Language::Sql | Language::Dockerfile => return None,
    };
    alias.parse().ok()
}

fn validate_matchers(rule: &RuleEntry, source_root: Option<&Path>) -> Result<(), CompileError> {
    if let Some(yaml) = resolve_detector_yaml(rule, source_root)? {
        let configs = ast_grep_config::from_yaml_string::<SupportLang>(&yaml, &Default::default())
            .map_err(|error| {
                matcher_error(rule, format!("parsing detector YAML/matcher: {error}"))
            })?;
        if configs.is_empty() {
            return Err(matcher_error(rule, "detector YAML defines no rules"));
        }
        for config in &configs {
            config
                .get_matcher(&Default::default())
                .map_err(|error| matcher_error(rule, format!("compiling detector: {error}")))?;
        }
    }
    for signal in &rule.signals {
        if signal.pattern.is_empty() {
            continue;
        }
        for language in &signal.languages {
            if let Some(lang) = signal_language(language) {
                Pattern::try_new(&signal.pattern, lang).map_err(|error| {
                    matcher_error(
                        rule,
                        format!("compiling signal {} pattern: {error}", signal.signal_id),
                    )
                })?;
            }
        }
    }
    Ok(())
}

fn triggers(
    rule: &RuleEntry,
    source: &str,
    path: &str,
    source_root: Option<&Path>,
) -> Result<bool, CompileError> {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let inferred = match ext {
        "go" => Language::Go,
        "py" => Language::Python,
        "ts" | "tsx" => Language::Typescript,
        "yaml" | "yml" => Language::Yaml,
        "rs" => Language::Rust,
        "sql" => Language::Sql,
        "dockerfile" => Language::Dockerfile,
        "tf" | "hcl" => Language::Hcl,
        "java" => Language::Java,
        _ => {
            let file_name = Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if file_name.eq_ignore_ascii_case("dockerfile")
                || file_name.starts_with("Dockerfile.")
                || file_name.ends_with(".dockerfile")
            {
                Language::Dockerfile
            } else {
                Language::Any
            }
        }
    };

    if let Some(yaml) = resolve_detector_yaml(rule, source_root)? {
        let configs = ast_grep_config::from_yaml_string::<SupportLang>(&yaml, &Default::default())
            .map_err(|error| {
                matcher_error(rule, format!("parsing detector YAML/matcher: {error}"))
            })?;
        for config in configs {
            let lang = config.language;
            let grep = lang.ast_grep(source);
            let matcher = config
                .get_matcher(&Default::default())
                .map_err(|error| matcher_error(rule, format!("compiling detector: {error}")))?;
            if grep.root().find(matcher).is_some() {
                return Ok(true);
            }
        }
    }

    for signal in rule
        .signals
        .iter()
        .filter(|s| s.languages.contains(&inferred) || s.languages.contains(&Language::Any))
    {
        if signal.pattern.is_empty() {
            continue;
        }
        let mut ast_supported = false;
        for language in &signal.languages {
            let Some(lang) = signal_language(language) else {
                continue;
            };
            ast_supported = true;
            let matcher = Pattern::try_new(&signal.pattern, lang).map_err(|error| {
                matcher_error(
                    rule,
                    format!("compiling signal {} pattern: {error}", signal.signal_id),
                )
            })?;
            let found = lang.ast_grep(source).root().find(matcher).is_some();
            if found || source.contains(&signal.pattern) {
                return Ok(true);
            }
            break;
        }
        if !ast_supported && source.contains(&signal.pattern) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn validate_one(
    rule: &RuleEntry,
    fixture: &EntryFixture,
    source_root: Option<&Path>,
) -> Result<(), CompileError> {
    let path = fixture_path(&fixture.path, source_root);
    let source = fs::read_to_string(&path).map_err(|_| CompileError::FixtureFailure {
        rule_id: rule.rule_id.clone(),
        fixture_id: fixture.fixture_id.clone(),
    })?;
    let found = triggers(rule, &source, &fixture.path, source_root)?;
    let expected = fixture.expected == FixtureTrigger::Trigger;
    if found != expected {
        return Err(CompileError::FixtureFailure {
            rule_id: rule.rule_id.clone(),
            fixture_id: fixture.fixture_id.clone(),
        });
    }
    Ok(())
}
pub fn validate_fixtures(rules: &[RuleEntry]) -> Result<(), CompileError> {
    validate_fixtures_with_roots(rules, &BTreeMap::new())
}

pub(crate) fn validate_fixtures_with_roots(
    rules: &[RuleEntry],
    rule_roots: &BTreeMap<String, PathBuf>,
) -> Result<(), CompileError> {
    for rule in rules.iter().filter(|r| r.track == RuleTrack::Deterministic) {
        let source_root = rule_roots.get(&rule.rule_id).map(PathBuf::as_path);
        validate_matchers(rule, source_root)?;
        let mut positive = false;
        let mut negative = false;
        for fixture in &rule.fixtures {
            validate_one(rule, fixture, source_root)?;
            positive |= fixture.polarity == FixturePolarity::Positive;
            negative |= fixture.polarity == FixturePolarity::Negative;
        }
        if !positive || !negative {
            return Err(CompileError::FixtureFailure {
                rule_id: rule.rule_id.clone(),
                fixture_id: "missing polarity".into(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RULE: &str =
        include_str!("../../../examples/sample-playbook/rules/go-no-logging.yaml");

    fn sample_rule() -> RuleEntry {
        serde_yaml_ng::from_str(SAMPLE_RULE).unwrap()
    }

    #[test]
    fn malformed_detector_yaml_fails_without_signal_fallback() {
        let mut rule = sample_rule();
        rule.detector = None;
        rule.detector_content = Some("rule: [".into());
        let error = validate_fixtures(std::slice::from_ref(&rule)).unwrap_err();
        assert!(
            error.to_string().contains("detector YAML/matcher"),
            "{error}"
        );
    }

    #[test]
    fn invalid_detector_matcher_fails_without_signal_fallback() {
        let mut rule = sample_rule();
        rule.detector = None;
        rule.detector_content =
            Some("id: broken\nlanguage: Go\nrule:\n  kind: definitely_not_a_node_kind\n".into());
        let error = validate_fixtures(std::slice::from_ref(&rule)).unwrap_err();
        assert!(
            error.to_string().contains("detector YAML/matcher"),
            "{error}"
        );
    }

    #[test]
    fn invalid_signal_pattern_returns_an_error_instead_of_panicking() {
        let mut rule = sample_rule();
        rule.detector = None;
        rule.detector_content = None;
        rule.signals[0].pattern = "$$$ARGS".into();
        let error = validate_fixtures(std::slice::from_ref(&rule)).unwrap_err();
        assert!(error.to_string().contains("compiling signal"));
    }

    #[test]
    fn valid_detector_fixtures_pass() {
        validate_fixtures(&[sample_rule()]).unwrap();
    }

    #[test]
    fn ast_rule_alias_remains_normalized_to_detector() {
        let rule: RuleEntry =
            serde_yaml_ng::from_str(&SAMPLE_RULE.replace("detector:", "ast_rule:")).unwrap();
        assert_eq!(
            rule.detector.as_deref(),
            Some("detectors/go-no-logging.yaml")
        );
        validate_fixtures(&[rule]).unwrap();
    }
}
