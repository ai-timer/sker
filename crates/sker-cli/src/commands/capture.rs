use super::{bundle, find_repo};
use anyhow::{Context, Result, bail};
use sker_schema::{
    CaptureEngine, CaptureExpected, CaptureInput, CaptureStatus, DiffStatus, Language, RepoPath,
};
use std::{fs, io::Read, path::Path};

pub struct CaptureOptions<'a> {
    pub source: Option<&'a Path>,
    pub before: Option<&'a str>,
    pub after: Option<&'a str>,
    pub intent: Option<&'a str>,
    pub language: Option<&'a str>,
    pub expected: &'a str,
    pub domain: Option<&'a str>,
    pub title: Option<&'a str>,
    pub synonyms: &'a [String],
    pub dry_run: bool,
}

pub fn run(repo: &Path, options: CaptureOptions<'_>) -> Result<()> {
    let CaptureOptions {
        source,
        before,
        after,
        intent,
        language,
        expected,
        domain,
        title,
        synonyms,
        dry_run,
    } = options;
    let repo = find_repo(repo)?;
    let source_path = source.map(RepoPath::new).transpose()?;
    let (snippet, inferred_language) = read_snippet(&repo, source_path.as_ref(), before, after)?;
    let language = match language {
        Some(value) => parse_language(value)?,
        None => inferred_language.context("cannot infer language; pass --language")?,
    };
    let intent = intent.context("capture requires --message")?.trim();
    if intent.is_empty() {
        bail!("capture requires a non-empty --message");
    }
    let input = CaptureInput {
        language,
        intent: intent.to_string(),
        snippet,
        expected: match expected {
            "require" => CaptureExpected::Require,
            "forbid" => CaptureExpected::Forbid,
            _ => unreachable!("clap validates --expected"),
        },
        domain: domain.map(str::to_owned),
        title: title.map(str::to_owned),
        synonyms: if synonyms.is_empty() {
            None
        } else {
            Some(synonyms.to_vec())
        },
    };
    let rule_bundle = bundle(&repo)?;
    let report = if dry_run {
        sker_analyzer::RuleCapturer.capture_preview(&rule_bundle, &input)?
    } else {
        sker_analyzer::RuleCapturer.capture(&rule_bundle, &input, &repo)?
    };
    if dry_run && report.status == CaptureStatus::PreviewOnly {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if !dry_run && report.status == CaptureStatus::PendingCreated {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn read_snippet(
    repo: &Path,
    source: Option<&RepoPath>,
    before: Option<&str>,
    after: Option<&str>,
) -> Result<(String, Option<Language>)> {
    match (before, after) {
        (Some(before), Some(after)) => {
            let source = source.context("--source is required with --before/--after")?;
            let diff = sker_analyzer::extract_diff(
                repo.to_str().context("non-UTF8 repository path")?,
                before,
                after,
            )?;
            let entry = diff
                .into_iter()
                .find(|entry| entry.path == source.as_str())
                .context("source file is unchanged between --before and --after")?;
            let bytes = match entry.status {
                DiffStatus::Deleted => Vec::new(),
                _ => entry.new_blob,
            };
            Ok((
                String::from_utf8_lossy(&bytes).into_owned(),
                infer_language(source),
            ))
        }
        (None, None) => {
            let content = if let Some(source) = source {
                fs::read_to_string(repo.join(source.as_path()))
                    .with_context(|| format!("reading capture source {}", source.as_str()))?
            } else {
                let mut content = String::new();
                std::io::stdin().read_to_string(&mut content)?;
                content
            };
            let language = source.and_then(infer_language);
            Ok((content, language))
        }
        _ => bail!("--before and --after must be provided together"),
    }
}

fn infer_language(path: &RepoPath) -> Option<Language> {
    match path
        .as_path()
        .extension()
        .and_then(|value| value.to_str())?
    {
        "go" => Some(Language::Go),
        "py" => Some(Language::Python),
        "ts" | "tsx" => Some(Language::Typescript),
        "yaml" | "yml" => Some(Language::Yaml),
        "rs" => Some(Language::Rust),
        "sql" => Some(Language::Sql),
        "java" => Some(Language::Java),
        "tf" | "hcl" => Some(Language::Hcl),
        _ => None,
    }
}

fn parse_language(value: &str) -> Result<Language> {
    match value.trim().to_ascii_lowercase().as_str() {
        "go" => Ok(Language::Go),
        "python" | "py" => Ok(Language::Python),
        "typescript" | "ts" => Ok(Language::Typescript),
        "yaml" | "yml" => Ok(Language::Yaml),
        "infra" => Ok(Language::Infra),
        "rust" | "rs" => Ok(Language::Rust),
        "any" => Ok(Language::Any),
        "sql" => Ok(Language::Sql),
        "dockerfile" => Ok(Language::Dockerfile),
        "hcl" | "terraform" | "tf" => Ok(Language::Hcl),
        "java" => Ok(Language::Java),
        _ => bail!("unsupported capture language: {value}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_aliases_and_inference_are_stable() {
        assert_eq!(parse_language("terraform").unwrap(), Language::Hcl);
        assert_eq!(
            infer_language(&RepoPath::new("main.tf").unwrap()),
            Some(Language::Hcl)
        );
        assert!(parse_language("unknown").is_err());
    }
}
