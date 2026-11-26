use ast_grep_core::tree_sitter::LanguageExt;
use sker_schema::{CaptureError, CaptureExpected, CaptureInput, Language, ParserEngine};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralizedPattern {
    pub pattern: String,
    pub detector_yaml: Option<String>,
    pub engine: ParserEngine,
    pub target_language: Language,
    pub compliant_snippet: String,
}

/// Pure Rust offline structural pattern generalization.
/// Extracts minimal AST features without calling any external LLM service.
pub fn generalize_pattern(input: &CaptureInput) -> Result<GeneralizedPattern, CaptureError> {
    let snippet = input.snippet.trim();
    if snippet.is_empty() {
        return Err(CaptureError::InsufficientInput {
            detail: "Snippet is empty".into(),
        });
    }
    if snippet.len() < 3 {
        return Err(CaptureError::InsufficientInput {
            detail: "Snippet is too short to generalize".into(),
        });
    }

    // Reject non-deterministic / natural language queries
    if is_natural_language_or_ambiguous(snippet) {
        return Err(CaptureError::NotDeterministic {
            reason: "Input appears to be natural language or ambiguous comments, not deterministic code syntax".into(),
        });
    }

    match input.language {
        Language::Sql => generalize_sql(snippet, input.expected),
        Language::Dockerfile => generalize_dockerfile(snippet, input.expected),
        Language::Go
        | Language::Python
        | Language::Typescript
        | Language::Rust
        | Language::Yaml
        | Language::Hcl
        | Language::Java => generalize_ast_grep(input.language, snippet, input.expected),
        Language::Infra => generalize_ast_grep(Language::Yaml, snippet, input.expected),
        Language::Any => Err(CaptureError::UnsupportedLanguage {
            language: "any (must specify concrete language for capture)".into(),
        }),
    }
}

fn is_natural_language_or_ambiguous(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() > 3
        && !text.contains('(')
        && !text.contains('{')
        && !text.contains('=')
        && !text.contains('<')
        && !text.contains('>')
        && !text.contains(':')
        && !text.contains(';')
        && !text.contains('/')
        && !text.to_uppercase().starts_with("SELECT")
        && !text.to_uppercase().starts_with("DROP")
        && !text.to_uppercase().starts_with("DELETE")
        && !text.to_uppercase().starts_with("FROM")
        && !text.to_uppercase().starts_with("USER")
        && !text.to_uppercase().starts_with("RUN")
        && !text.to_uppercase().starts_with("ENV")
    {
        return true;
    }
    false
}

fn generalize_sql(
    snippet: &str,
    _expected: CaptureExpected,
) -> Result<GeneralizedPattern, CaptureError> {
    let stmts =
        crate::lang::sql::parse_sql_auto(snippet).map_err(|e| CaptureError::NotDeterministic {
            reason: format!("Snippet is not valid SQL: {e}"),
        })?;

    if stmts.is_empty() {
        return Err(CaptureError::InsufficientInput {
            detail: "No SQL statements parsed".into(),
        });
    }

    let first = &stmts[0];
    let (pattern, compliant_snippet) = match first {
        sqlparser::ast::Statement::Drop { .. } => (
            "DROP TABLE".to_string(),
            "CREATE TABLE IF NOT EXISTS temp_table (id INT);".to_string(),
        ),
        sqlparser::ast::Statement::Query(q) if q.limit_clause.is_none() && q.fetch.is_none() => (
            "unbounded query limit".to_string(),
            format!("{} LIMIT 100;", snippet.trim_end_matches(';')),
        ),
        sqlparser::ast::Statement::Delete(d) if d.selection.is_none() => (
            "DELETE without WHERE".to_string(),
            format!("{} WHERE id = 1;", snippet.trim_end_matches(';')),
        ),
        _ => {
            let s = snippet.trim();
            (
                s.to_string(),
                "-- compliant alternative SQL query\nSELECT 1;".to_string(),
            )
        }
    };

    Ok(GeneralizedPattern {
        pattern,
        detector_yaml: None,
        engine: ParserEngine::Sqlparser,
        target_language: Language::Sql,
        compliant_snippet,
    })
}

fn generalize_dockerfile(
    snippet: &str,
    _expected: CaptureExpected,
) -> Result<GeneralizedPattern, CaptureError> {
    let df = dockerfile_parser::Dockerfile::parse(snippet).map_err(|e| {
        CaptureError::NotDeterministic {
            reason: format!("Snippet is not valid Dockerfile: {e:?}"),
        }
    })?;

    if df.instructions.is_empty() {
        return Err(CaptureError::InsufficientInput {
            detail: "No Dockerfile instructions parsed".into(),
        });
    }

    let first = &df.instructions[0];
    let (pattern, compliant) = match first {
        dockerfile_parser::Instruction::From(f) => {
            if f.image.content.contains("latest") || !f.image.content.contains(':') {
                (
                    "latest tag forbidden".to_string(),
                    "FROM alpine:3.19".to_string(),
                )
            } else {
                (
                    format!("FROM {}", f.image.content),
                    "FROM alpine:3.19".to_string(),
                )
            }
        }
        dockerfile_parser::Instruction::Misc(m)
            if m.instruction.content.eq_ignore_ascii_case("USER") =>
        {
            let u = m.arguments.to_string().trim().to_lowercase();
            if u == "root" || u == "0" || u.starts_with("root:") || u.starts_with("0:") {
                ("non root user".to_string(), "USER appuser".to_string())
            } else {
                ("USER".to_string(), "USER appuser".to_string())
            }
        }
        dockerfile_parser::Instruction::Env(_e) => (
            "sensitive secrets scan".to_string(),
            "# pass secrets via runtime mount or vault".to_string(),
        ),
        dockerfile_parser::Instruction::Run(r) => {
            let cmd = match &r.expr {
                dockerfile_parser::ShellOrExecExpr::Shell(s) => s.to_string(),
                dockerfile_parser::ShellOrExecExpr::Exec(e) => format!("{e:?}"),
            };
            if cmd.contains("sudo") {
                ("RUN sudo".to_string(), "RUN echo safe".to_string())
            } else {
                (
                    snippet.trim().to_string(),
                    "# compliant RUN instruction\nRUN echo safe".to_string(),
                )
            }
        }
        _ => (
            snippet.trim().to_string(),
            "# compliant Dockerfile instruction\nUSER appuser".to_string(),
        ),
    };

    Ok(GeneralizedPattern {
        pattern,
        detector_yaml: None,
        engine: ParserEngine::DockerfileParser,
        target_language: Language::Dockerfile,
        compliant_snippet: compliant,
    })
}

fn generalize_ast_grep(
    lang: Language,
    snippet: &str,
    _expected: CaptureExpected,
) -> Result<GeneralizedPattern, CaptureError> {
    let support_lang = crate::lang::ast_grep::support_lang_from_schema(lang).ok_or_else(|| {
        CaptureError::UnsupportedLanguage {
            language: format!("{lang:?}"),
        }
    })?;

    // Verify snippet parses into valid AST
    let root = support_lang.ast_grep(snippet);
    let root_node = root.root();
    if root_node.children().count() == 0 && snippet.trim().is_empty() {
        return Err(CaptureError::InsufficientInput {
            detail: "Code did not produce any AST nodes".into(),
        });
    }

    // Heuristic pattern generalization:
    // If call with arguments like foo(bar, "baz"), replace args with meta-variables
    let pattern = if let Some(open_paren) = snippet.find('(') {
        if let Some(close_paren) = snippet.rfind(')') {
            if close_paren > open_paren {
                let call_prefix = &snippet[..open_paren];
                let inner = &snippet[open_paren + 1..close_paren];
                if inner.contains(',') {
                    format!("{call_prefix}($ARG1, $$$ARGS)")
                } else if !inner.trim().is_empty() {
                    format!("{call_prefix}($ARG)")
                } else {
                    format!("{call_prefix}()")
                }
            } else {
                snippet.trim().to_string()
            }
        } else {
            snippet.trim().to_string()
        }
    } else {
        snippet.trim().to_string()
    };

    let compliant_snippet = match lang {
        Language::Go => "// compliant alternative\n// safe call or sanitized value\n".to_string(),
        Language::Python => "# compliant alternative\npass\n".to_string(),
        Language::Typescript => "// compliant alternative\nconst safe = true;\n".to_string(),
        Language::Rust => "// compliant alternative\n// safe implementation\n".to_string(),
        Language::Hcl => "cidr_blocks = [\"10.0.0.0/16\"]\n".to_string(),
        Language::Java => "// compliant alternative\n// safe parser used\n".to_string(),
        _ => "# compliant alternative\n".to_string(),
    };

    let detector_yaml = Some(format!(
        "id: captured_rule\nlanguage: {:?}\nrule:\n  pattern: {}\n",
        support_lang, pattern
    ));

    Ok(GeneralizedPattern {
        pattern,
        detector_yaml,
        engine: ParserEngine::AstGrep,
        target_language: lang,
        compliant_snippet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reject_natural_language() {
        let input = CaptureInput {
            language: Language::Go,
            intent: "prevent bad code".into(),
            snippet: "never write insecure functions please".into(),
            expected: CaptureExpected::Forbid,
            domain: None,
            title: None,
            synonyms: None,
        };
        let res = generalize_pattern(&input);
        assert!(matches!(res, Err(CaptureError::NotDeterministic { .. })));
    }

    #[test]
    fn test_generalize_go_call() {
        let input = CaptureInput {
            language: Language::Go,
            intent: "forbid fmt.Printf".into(),
            snippet: "fmt.Printf(\"debug: %v\", err)".into(),
            expected: CaptureExpected::Forbid,
            domain: Some("go.logging".into()),
            title: None,
            synonyms: None,
        };
        let pattern_res = generalize_pattern(&input).expect("generalize go");
        assert_eq!(pattern_res.engine, ParserEngine::AstGrep);
        assert!(pattern_res.pattern.contains("fmt.Printf"));
        assert!(pattern_res.pattern.contains("$ARG"));
    }

    #[test]
    fn test_generalize_sql_drop() {
        let input = CaptureInput {
            language: Language::Sql,
            intent: "forbid drop".into(),
            snippet: "DROP TABLE users;".into(),
            expected: CaptureExpected::Forbid,
            domain: Some("sql.safety".into()),
            title: None,
            synonyms: None,
        };
        let pattern_res = generalize_pattern(&input).expect("generalize sql");
        assert_eq!(pattern_res.engine, ParserEngine::Sqlparser);
        assert_eq!(pattern_res.pattern, "DROP TABLE");
    }
}
