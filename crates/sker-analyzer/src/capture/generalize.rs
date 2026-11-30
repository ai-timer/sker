use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::SupportLang;
use serde::Serialize;
use sker_schema::{CaptureError, CaptureExpected, CaptureInput, Language, ParserEngine};
use sqlparser::ast::{
    BinaryOperator, Delete, Expr, FromTable, Ident, LimitClause, Query, Statement, TableFactor,
    Value as SqlValue, ValueWithSpan, Visit, Visitor, VisitorMut,
};
use sqlparser::dialect::{AnsiDialect, Dialect, GenericDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Location, Token, Tokenizer, Whitespace};
use std::fmt::Write as _;
use std::ops::ControlFlow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralizedPattern {
    pub pattern: String,
    pub detector_yaml: Option<String>,
    pub engine: ParserEngine,
    pub target_language: Language,
    pub compliant_snippet: String,
}

#[derive(Serialize)]
struct DetectorYaml<'a> {
    id: &'static str,
    language: &'static str,
    rule: DetectorRule<'a>,
}

#[derive(Serialize)]
struct DetectorRule<'a> {
    pattern: &'a str,
}

const SAFE_QUERY_LIMIT: i64 = 100;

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
    let (mut stmts, comments) =
        parse_sql_with_comments(snippet).map_err(|e| CaptureError::NotDeterministic {
            reason: format!("Snippet is not valid SQL: {e}"),
        })?;

    if stmts.is_empty() {
        return Err(CaptureError::InsufficientInput {
            detail: "No SQL statements parsed".into(),
        });
    }

    if stmts
        .iter()
        .any(|stmt| matches!(stmt, Statement::Drop { .. }))
    {
        if stmts.len() != 1 {
            return Err(CaptureError::NotDeterministic {
                reason: "Cannot safely synthesize a compliant alternative for a multi-statement snippet containing DROP".into(),
            });
        }
        return Ok(GeneralizedPattern {
            pattern: "DROP TABLE".to_string(),
            detector_yaml: None,
            engine: ParserEngine::Sqlparser,
            target_language: Language::Sql,
            compliant_snippet: "CREATE TABLE IF NOT EXISTS temp_table (id INT);".to_string(),
        });
    }

    let mut rewriter = SqlSafetyRewriter::default();
    if let ControlFlow::Break(error) = sqlparser::ast::VisitMut::visit(&mut stmts, &mut rewriter) {
        return Err(*error);
    }

    let patterns = rewriter.finish();
    let pattern = if patterns.is_empty() {
        snippet.trim().to_string()
    } else {
        patterns.join("; ")
    };
    let compliant_snippet = render_sql(&stmts, &comments);
    validate_compliant_sql(&compliant_snippet, stmts.len())?;

    Ok(GeneralizedPattern {
        pattern,
        detector_yaml: None,
        engine: ParserEngine::Sqlparser,
        target_language: Language::Sql,
        compliant_snippet,
    })
}

fn source_location(sql: &str, location: Location) -> Option<&str> {
    let line_index = location.line.checked_sub(1)? as usize;
    let column_index = location.column.checked_sub(1)? as usize;
    let line = sql.lines().nth(line_index)?;
    let byte_offset = line.char_indices().nth(column_index)?.0;
    Some(&line[byte_offset..])
}

/// Parses with the same dialect precedence as `parse_sql_auto`, while retaining
/// ordinary comments that sqlparser intentionally omits from its AST.
fn parse_sql_with_comments(sql: &str) -> Result<(Vec<Statement>, Vec<String>), String> {
    let dialects: [&dyn Dialect; 4] = [
        &GenericDialect {},
        &PostgreSqlDialect {},
        &MySqlDialect {},
        &AnsiDialect {},
    ];
    let mut last_error = None;

    for dialect in dialects {
        let tokens = match Tokenizer::new(dialect, sql).tokenize_with_location() {
            Ok(tokens) => tokens,
            Err(error) => {
                last_error = Some(error.to_string());
                continue;
            }
        };
        let mut comments = Vec::new();
        let mut unsupported_comment = None;
        for token in tokens {
            if source_location(sql, token.span.start)
                .is_some_and(|source| source.starts_with("/*!"))
            {
                // The tokenizer expands executable comments into their inner
                // tokens, so their original comment token is no longer present.
                unsupported_comment = Some(
                    "cannot safely preserve executable SQL comments during AST rewriting"
                        .to_string(),
                );
                continue;
            }
            let Token::Whitespace(whitespace) = token.token else {
                continue;
            };
            match whitespace {
                Whitespace::SingleLineComment { prefix, comment } => {
                    comments.push(format!("{prefix}{comment}"));
                }
                Whitespace::MultiLineComment(comment) => {
                    let trimmed = comment.trim_start();
                    if trimmed.starts_with('!') || trimmed.starts_with("M!") {
                        // Executable comments can change SQL semantics and are
                        // not represented in the AST. Do not silently drop them.
                        unsupported_comment = Some(
                            "cannot safely preserve executable SQL comments during AST rewriting"
                                .to_string(),
                        );
                    } else if !trimmed.starts_with('+') {
                        // Optimizer hints are retained by sqlparser's AST.
                        comments.push(format!("/*{comment}*/"));
                    }
                }
                Whitespace::Space | Whitespace::Newline | Whitespace::Tab => {}
            }
        }

        match Parser::parse_sql(dialect, sql) {
            Ok(statements) => {
                if let Some(reason) = unsupported_comment {
                    return Err(reason);
                }
                return Ok((statements, comments));
            }
            Err(error) => last_error = Some(error.to_string()),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        "Failed to parse SQL with any supported dialect (Generic, PostgreSql, MySql, Ansi)".into()
    }))
}

#[derive(Default)]
struct SqlSafetyRewriter {
    saw_unbounded_query: bool,
    saw_delete_without_where: bool,
}

impl VisitorMut for SqlSafetyRewriter {
    type Break = Box<CaptureError>;

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        if crate::lang::sql::query_is_bounded(query) {
            return ControlFlow::Continue(());
        }

        if query.fetch.is_some() {
            query.fetch = None;
        }
        match &mut query.limit_clause {
            None => {
                query.limit_clause = Some(LimitClause::LimitOffset {
                    limit: Some(sql_number(SAFE_QUERY_LIMIT)),
                    offset: None,
                    limit_by: Vec::new(),
                });
                self.saw_unbounded_query = true;
            }
            Some(LimitClause::LimitOffset { limit, .. }) => {
                *limit = Some(sql_number(SAFE_QUERY_LIMIT));
                self.saw_unbounded_query = true;
            }
            Some(LimitClause::OffsetCommaLimit { limit, .. }) => {
                *limit = sql_number(SAFE_QUERY_LIMIT);
                self.saw_unbounded_query = true;
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_statement(&mut self, statement: &mut Statement) -> ControlFlow<Self::Break> {
        let Statement::Delete(delete) = statement else {
            return ControlFlow::Continue(());
        };
        if delete.selection.is_some() {
            return ControlFlow::Continue(());
        }

        let selection = match delete_row_guard(delete) {
            Ok(selection) => selection,
            Err(reason) => {
                return ControlFlow::Break(Box::new(CaptureError::NotDeterministic { reason }));
            }
        };
        delete.selection = Some(selection);
        self.saw_delete_without_where = true;
        ControlFlow::Continue(())
    }
}

impl SqlSafetyRewriter {
    fn finish(self) -> Vec<&'static str> {
        let mut patterns = Vec::new();
        if self.saw_unbounded_query {
            patterns.push("unbounded query limit");
        }
        if self.saw_delete_without_where {
            patterns.push("DELETE without WHERE");
        }
        patterns
    }
}

fn sql_number(value: i64) -> Expr {
    Expr::Value(ValueWithSpan::from(SqlValue::Number(
        value.to_string(),
        false,
    )))
}

fn delete_row_guard(delete: &Delete) -> Result<Expr, String> {
    let explicit_target = match delete.tables.as_slice() {
        [] => None,
        [target] => target.0.last().and_then(|part| part.as_ident()).cloned(),
        _ => {
            return Err(
                "Cannot safely rewrite DELETE with multiple targets: a single id predicate cannot bound every target".into(),
            );
        }
    };
    let from_tables: &[sqlparser::ast::TableWithJoins] = match &delete.from {
        FromTable::WithFromKeyword(tables) | FromTable::WithoutKeyword(tables) => tables,
    };
    let needs_qualifier = explicit_target.is_some()
        || from_tables.len() != 1
        || delete
            .using
            .as_ref()
            .is_some_and(|tables| !tables.is_empty());

    let id = if needs_qualifier {
        let qualifier = explicit_target.or_else(|| {
            from_tables
                .first()
                .and_then(|table| relation_identifier(&table.relation))
        });
        let qualifier = qualifier.ok_or_else(|| {
            "Cannot safely rewrite DELETE because its target has no statically known identifier"
                .to_string()
        })?;
        Expr::CompoundIdentifier(vec![qualifier, Ident::new("id")])
    } else {
        Expr::Identifier(Ident::new("id"))
    };

    Ok(Expr::BinaryOp {
        left: Box::new(id),
        op: BinaryOperator::Eq,
        right: Box::new(sql_number(1)),
    })
}

fn relation_identifier(relation: &TableFactor) -> Option<Ident> {
    let TableFactor::Table { name, alias, .. } = relation else {
        return None;
    };
    alias
        .as_ref()
        .map(|alias| alias.name.clone())
        .or_else(|| name.0.last().and_then(|part| part.as_ident()).cloned())
}

fn render_sql(statements: &[Statement], comments: &[String]) -> String {
    let mut rendered = String::new();
    for comment in comments {
        rendered.push_str(comment);
        rendered.push('\n');
    }
    for (index, statement) in statements.iter().enumerate() {
        if index > 0 {
            rendered.push('\n');
        }
        write!(&mut rendered, "{statement};").expect("writing to a String cannot fail");
    }
    rendered
}

fn validate_compliant_sql(sql: &str, expected_statements: usize) -> Result<(), CaptureError> {
    let statements =
        crate::lang::sql::parse_sql_auto(sql).map_err(|error| CaptureError::NotDeterministic {
            reason: format!("AST-generated compliant SQL cannot be parsed again: {error}"),
        })?;
    if statements.len() != expected_statements {
        return Err(CaptureError::NotDeterministic {
            reason: "AST-generated compliant SQL changed the statement count".into(),
        });
    }

    let mut audit = SqlSafetyAudit::default();
    for statement in &statements {
        let _ = statement.visit(&mut audit);
    }
    if audit.is_safe() {
        Ok(())
    } else {
        Err(CaptureError::NotDeterministic {
            reason:
                "AST-generated compliant SQL is still unbounded or contains an unconditional DELETE"
                    .into(),
        })
    }
}

struct SqlSafetyAudit {
    safe: bool,
}

impl Default for SqlSafetyAudit {
    fn default() -> Self {
        Self { safe: true }
    }
}

impl SqlSafetyAudit {
    fn is_safe(&self) -> bool {
        self.safe
    }
}

impl Visitor for SqlSafetyAudit {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if !crate::lang::sql::query_is_bounded(query) {
            self.safe = false;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        if matches!(statement, Statement::Delete(delete) if delete.selection.is_none()) {
            self.safe = false;
        }
        ControlFlow::Continue(())
    }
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

    let detector_yaml = Some(serialize_detector_yaml(&pattern, support_lang)?);

    Ok(GeneralizedPattern {
        pattern,
        detector_yaml,
        engine: ParserEngine::AstGrep,
        target_language: lang,
        compliant_snippet,
    })
}

fn serialize_detector_yaml(
    pattern: &str,
    support_lang: SupportLang,
) -> Result<String, CaptureError> {
    let language = detector_language_name(support_lang)?;
    let detector = DetectorYaml {
        id: "captured_rule",
        language,
        rule: DetectorRule { pattern },
    };
    serde_yaml_ng::to_string(&detector).map_err(|error| CaptureError::SchemaInvalid {
        detail: format!("serializing ast-grep detector YAML: {error}"),
    })
}

fn detector_language_name(support_lang: SupportLang) -> Result<&'static str, CaptureError> {
    let language = match support_lang {
        SupportLang::Go => "go",
        SupportLang::Python => "python",
        SupportLang::Tsx => "tsx",
        SupportLang::Yaml => "yaml",
        SupportLang::Rust => "rust",
        SupportLang::Hcl => "hcl",
        SupportLang::Java => "java",
        _ => {
            return Err(CaptureError::UnsupportedLanguage {
                language: support_lang.to_string(),
            });
        }
    };
    let parsed =
        language
            .parse::<SupportLang>()
            .map_err(|_| CaptureError::UnsupportedLanguage {
                language: language.to_string(),
            })?;
    if parsed != support_lang {
        return Err(CaptureError::UnsupportedLanguage {
            language: language.to_string(),
        });
    }
    Ok(language)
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

    fn capture_input(language: Language, snippet: impl Into<String>) -> CaptureInput {
        CaptureInput {
            language,
            intent: "capture deterministic safety rule".into(),
            snippet: snippet.into(),
            expected: CaptureExpected::Forbid,
            domain: None,
            title: None,
            synonyms: None,
        }
    }

    fn parse_sql(sql: &str) -> Vec<Statement> {
        crate::lang::sql::parse_sql_auto(sql).expect("SQL should parse")
    }

    fn assert_sql_safe(sql: &str) {
        let statements = parse_sql(sql);
        assert!(!statements.is_empty());
        let violations = crate::lang::sql::check_sql_rules(
            sql,
            "unbounded query limit; DELETE without WHERE",
            None,
        );
        assert!(violations.is_empty(), "unsafe SQL: {sql}; {violations:?}");
    }

    #[test]
    fn detector_yaml_round_trips_special_pattern_characters() {
        let pattern = "key: \"double\" 'single' # hash\nC:\\tmp\\file";
        let yaml = serialize_detector_yaml(pattern, SupportLang::Yaml).expect("serialize YAML");
        let value: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&yaml).expect("generated YAML should parse");
        assert_eq!(value["id"].as_str(), Some("captured_rule"));
        assert_eq!(value["language"].as_str(), Some("yaml"));
        assert_eq!(value["rule"]["pattern"].as_str(), Some(pattern));
    }

    #[test]
    fn detector_yaml_uses_lowercase_ast_grep_languages() {
        let cases = [
            (
                Language::Go,
                "fmt.Printf(\"%s\", value)",
                SupportLang::Go,
                "go",
            ),
            (
                Language::Python,
                "print(\"hello\", value)",
                SupportLang::Python,
                "python",
            ),
            (
                Language::Typescript,
                "console.log(\"hello\", value)",
                SupportLang::Tsx,
                "tsx",
            ),
            (Language::Yaml, "key: value", SupportLang::Yaml, "yaml"),
            (Language::Infra, "key: value", SupportLang::Yaml, "yaml"),
            (
                Language::Rust,
                "println!(\"hello\", value)",
                SupportLang::Rust,
                "rust",
            ),
            (Language::Hcl, "name = \"example\"", SupportLang::Hcl, "hcl"),
            (
                Language::Java,
                "System.out.println(\"hello\")",
                SupportLang::Java,
                "java",
            ),
        ];

        for (language, snippet, expected_support, expected_name) in cases {
            let result =
                generalize_pattern(&capture_input(language, snippet)).expect("generalize code");
            let yaml = result.detector_yaml.expect("detector YAML");
            let value: serde_yaml_ng::Value =
                serde_yaml_ng::from_str(&yaml).expect("detector YAML should parse");
            assert_eq!(value["language"].as_str(), Some(expected_name));
            assert_eq!(
                value["rule"]["pattern"].as_str(),
                Some(result.pattern.as_str())
            );
            let configs = ast_grep_config::from_yaml_string::<SupportLang>(
                &yaml,
                &ast_grep_config::GlobalRules::default(),
            )
            .expect("ast-grep should accept detector YAML");
            assert_eq!(configs.len(), 1);
            assert_eq!(configs[0].language, expected_support);
        }
    }

    #[test]
    fn sql_query_preserves_ctes_aggregation_order_and_offset() {
        let snippet = r#"
WITH regional AS (
    SELECT customer_id, region, COUNT(*) AS order_count
    FROM orders
    WHERE status = 'shipped'
    GROUP BY customer_id, region
    HAVING COUNT(*) > 1
)
SELECT r.customer_id, r.order_count
FROM regional AS r
JOIN customers AS c ON c.id = r.customer_id
ORDER BY r.order_count DESC, c.name ASC
OFFSET 7 ROWS;
"#;
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite complex query");
        let sql = result.compliant_snippet;
        let upper = sql.to_uppercase();
        for clause in [
            "WITH REGIONAL",
            "GROUP BY",
            "HAVING",
            "ORDER BY",
            "OFFSET 7 ROWS",
            "LIMIT 100",
        ] {
            assert!(upper.contains(clause), "missing {clause}: {sql}");
        }
        assert!(sql.trim_end().ends_with(';'));
        assert_sql_safe(&sql);

        let statements = parse_sql(&sql);
        let Statement::Query(query) = &statements[0] else {
            panic!("expected query");
        };
        assert!(query.with.is_some());
        assert!(query.order_by.is_some());
        assert!(matches!(
            query.limit_clause,
            Some(LimitClause::LimitOffset {
                limit: Some(_),
                offset: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn sql_union_preserves_set_operation_and_order() {
        let snippet =
            "SELECT id FROM users WHERE active UNION ALL SELECT id FROM admins ORDER BY id DESC;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite union query");
        let sql = result.compliant_snippet;
        assert!(sql.to_uppercase().contains("UNION ALL"));
        assert!(sql.to_uppercase().contains("ORDER BY ID DESC"));
        assert!(sql.to_uppercase().contains("LIMIT 100"));
        assert_sql_safe(&sql);

        let statements = parse_sql(&sql);
        let Statement::Query(query) = &statements[0] else {
            panic!("expected query");
        };
        assert!(matches!(
            *query.body,
            sqlparser::ast::SetExpr::SetOperation { .. }
        ));
    }

    #[test]
    fn sql_comments_and_trailing_semicolon_survive_ast_rewrite() {
        let snippet = r#"-- leading: # "quotes" \ path
/* block: # 'single' "double" */
SELECT '-- not a comment #' AS marker /* inline */ FROM users
WHERE name = 'it''s # fine'; -- trailing
"#;
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite commented query");
        let sql = result.compliant_snippet;
        assert!(sql.contains("-- leading: # \"quotes\" \\ path"));
        assert!(sql.contains("/* block: # 'single' \"double\" */"));
        assert!(sql.contains("/* inline */"));
        assert!(sql.contains("-- trailing"));
        assert!(sql.contains("'it''s # fine'"));
        assert!(sql.trim_end().ends_with(';'));
        assert!(!sql.trim_end().ends_with(";;"));
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_existing_limit_and_fetch_are_not_rewritten() {
        for snippet in [
            "SELECT id FROM users ORDER BY id LIMIT 5 OFFSET 2;",
            "SELECT id FROM users ORDER BY id FETCH FIRST 10 ROWS ONLY;",
        ] {
            let result = generalize_pattern(&capture_input(Language::Sql, snippet))
                .expect("keep bounded query");
            assert_eq!(result.pattern, snippet);
            let sql = result.compliant_snippet;
            assert!(!sql.to_uppercase().contains("LIMIT 100"));
            assert_sql_safe(&sql);
        }
    }

    #[test]
    fn sql_unbounded_limit_and_fetch_forms_are_rewritten() {
        for snippet in [
            "SELECT id FROM users LIMIT ALL;",
            "SELECT id FROM users LIMIT NULL;",
            "SELECT id FROM users LIMIT @page_size;",
            "SELECT id FROM users FETCH FIRST ROWS ONLY;",
            "SELECT id FROM users FETCH FIRST NULL ROWS ONLY;",
            "SELECT id FROM users FETCH FIRST @page_size ROWS ONLY;",
            "SELECT id FROM users LIMIT 5, @page_size;",
        ] {
            let result = generalize_pattern(&capture_input(Language::Sql, snippet))
                .expect("rewrite unbounded form");
            assert_eq!(result.pattern, "unbounded query limit");
            let sql = result.compliant_snippet;
            assert!(sql.to_uppercase().contains("100"), "{sql}");
            assert!(!sql.to_uppercase().contains("@PAGE_SIZE"), "{sql}");
            assert!(!sql.to_uppercase().contains("FETCH FIRST"), "{sql}");
            assert_sql_safe(&sql);
        }
    }

    #[test]
    fn sql_nested_queries_are_also_bounded() {
        let snippet = "SELECT u.id, (SELECT COUNT(*) FROM audit_log) AS events FROM users AS u;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite nested queries");
        let sql = result.compliant_snippet;
        assert_eq!(sql.to_uppercase().matches("LIMIT 100").count(), 2);
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_delete_gets_ast_selection_guard() {
        let result = generalize_pattern(&capture_input(Language::Sql, "DELETE FROM users;"))
            .expect("rewrite delete");
        assert_eq!(result.pattern, "DELETE without WHERE");
        let sql = result.compliant_snippet;
        assert!(sql.to_uppercase().contains("WHERE ID = 1"));
        assert!(sql.trim_end().ends_with(';'));
        assert_sql_safe(&sql);

        let statements = parse_sql(&sql);
        let Statement::Delete(delete) = &statements[0] else {
            panic!("expected delete");
        };
        assert_eq!(
            delete.selection.as_ref().expect("selection").to_string(),
            "id = 1"
        );
    }

    #[test]
    fn sql_complex_single_target_delete_preserves_join_order_and_limit() {
        let snippet = "DELETE /*+ INDEX(u) */ u FROM users AS u JOIN audit_log AS a ON a.user_id = u.id ORDER BY u.id DESC LIMIT 2;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite complex delete");
        let sql = result.compliant_snippet;
        let upper = sql.to_uppercase();
        assert!(upper.contains("DELETE"));
        assert!(upper.contains("JOIN AUDIT_LOG"));
        assert!(upper.contains("WHERE U.ID = 1"));
        assert!(upper.contains("ORDER BY U.ID DESC"));
        assert!(upper.contains("LIMIT 2"));
        assert!(upper.contains("/*+ INDEX(U) */"));
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_delete_using_preserves_returning_and_qualifies_guard() {
        let snippet = "DELETE FROM users AS u USING audit_log AS a RETURNING u.id;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite delete using");
        let sql = result.compliant_snippet;
        let upper = sql.to_uppercase();
        assert!(upper.contains("USING AUDIT_LOG"));
        assert!(upper.contains("WHERE U.ID = 1"));
        assert!(upper.contains("RETURNING U.ID"));
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_existing_delete_selection_is_preserved() {
        let snippet = "DELETE FROM users WHERE id = 7 ORDER BY id LIMIT 1;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("keep guarded delete");
        assert_eq!(result.pattern, snippet);
        let sql = result.compliant_snippet;
        assert!(sql.to_uppercase().contains("WHERE ID = 7"));
        assert!(!sql.to_uppercase().contains("ID = 1"));
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_multiple_statements_are_all_rewritten() {
        let snippet = "SELECT id FROM users; DELETE FROM audit_log;";
        let result = generalize_pattern(&capture_input(Language::Sql, snippet))
            .expect("rewrite multiple statements");
        let sql = result.compliant_snippet;
        assert_eq!(parse_sql(&sql).len(), 2);
        assert!(sql.to_uppercase().contains("LIMIT 100"));
        assert!(sql.to_uppercase().contains("WHERE ID = 1"));
        assert_sql_safe(&sql);
    }

    #[test]
    fn sql_unsafe_rewrites_return_capture_error() {
        let multi_target = generalize_pattern(&capture_input(
            Language::Sql,
            "DELETE u, a FROM users AS u JOIN audit_log AS a ON a.user_id = u.id;",
        ));
        assert!(matches!(
            multi_target,
            Err(CaptureError::NotDeterministic { reason })
                if reason.contains("multiple targets")
        ));

        let executable_comment = generalize_pattern(&capture_input(
            Language::Sql,
            "SELECT /*! SQL_NO_CACHE */ id FROM users;",
        ));
        assert!(
            matches!(
                executable_comment,
                Err(CaptureError::NotDeterministic { ref reason })
                    if reason.contains("executable SQL comments")
            ),
            "{executable_comment:?}"
        );

        let invalid = generalize_pattern(&capture_input(Language::Sql, "SELECT FROM;"));
        assert!(matches!(
            invalid,
            Err(CaptureError::NotDeterministic { .. })
        ));
    }
}
