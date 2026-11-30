use core::ops::ControlFlow;
use sker_schema::AnalysisError;
use sqlparser::ast::{
    BinaryOperator, Expr, LimitClause, Query, Select, SelectItem, Spanned, Statement,
    Value as SqlValue, ValueWithSpan, Visit, Visitor,
};
use sqlparser::dialect::{AnsiDialect, GenericDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlDialect {
    Generic,
    Ansi,
    PostgreSql,
    MySql,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlViolation {
    pub start_line: u32,
    pub end_line: u32,
    pub message: String,
    pub statement: String,
}

pub fn parse_sql_with_dialect(sql: &str, dialect: SqlDialect) -> Result<Vec<Statement>, String> {
    match dialect {
        SqlDialect::Generic => {
            let d = GenericDialect {};
            Parser::parse_sql(&d, sql).map_err(|e| e.to_string())
        }
        SqlDialect::Ansi => {
            let d = AnsiDialect {};
            Parser::parse_sql(&d, sql).map_err(|e| e.to_string())
        }
        SqlDialect::PostgreSql => {
            let d = PostgreSqlDialect {};
            Parser::parse_sql(&d, sql).map_err(|e| e.to_string())
        }
        SqlDialect::MySql => {
            let d = MySqlDialect {};
            Parser::parse_sql(&d, sql).map_err(|e| e.to_string())
        }
    }
}

pub fn parse_sql_auto(sql: &str) -> Result<Vec<Statement>, String> {
    for dialect in [
        SqlDialect::Generic,
        SqlDialect::PostgreSql,
        SqlDialect::MySql,
        SqlDialect::Ansi,
    ] {
        if let Ok(stmts) = parse_sql_with_dialect(sql, dialect) {
            return Ok(stmts);
        }
    }
    Err("Failed to parse SQL with any supported dialect (Generic, PostgreSql, MySql, Ansi)".into())
}

fn check_deadline(deadline: Option<Instant>) -> Result<(), AnalysisError> {
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(AnalysisError::RuleEvaluation {
            rule_id: "<sql>".into(),
            detail: "analysis deadline exceeded".into(),
        });
    }
    Ok(())
}

fn parse_sql_auto_deadline(
    sql: &str,
    deadline: Option<Instant>,
) -> Result<Option<Vec<Statement>>, AnalysisError> {
    for dialect in [
        SqlDialect::Generic,
        SqlDialect::PostgreSql,
        SqlDialect::MySql,
        SqlDialect::Ansi,
    ] {
        check_deadline(deadline)?;
        if let Ok(stmts) = parse_sql_with_dialect(sql, dialect) {
            return Ok(Some(stmts));
        }
    }
    check_deadline(deadline)?;
    Ok(None)
}

fn is_finite_row_bound(expr: &Expr) -> bool {
    match expr {
        Expr::Value(ValueWithSpan {
            value: SqlValue::Number(number, false),
            ..
        }) => number.parse::<u64>().is_ok(),
        _ => false,
    }
}

pub(crate) fn query_is_bounded(query: &Query) -> bool {
    let has_limit = match &query.limit_clause {
        Some(LimitClause::LimitOffset { limit, .. }) => {
            limit.as_ref().is_some_and(is_finite_row_bound)
        }
        Some(LimitClause::OffsetCommaLimit { limit, .. }) => is_finite_row_bound(limit),
        None => false,
    };
    has_limit
        || query
            .fetch
            .as_ref()
            .and_then(|fetch| fetch.quantity.as_ref())
            .is_some_and(is_finite_row_bound)
}

/// Computes statement line numbers using AST `Spanned` trait with robust fallback.
pub fn statement_lines(sql: &str, stmt: &Statement, cursor: &mut usize) -> (u32, u32) {
    let span = stmt.span();
    if span.start.line > 0 && span.end.line >= span.start.line {
        return (span.start.line as u32, span.end.line as u32);
    }

    let stmt_str = stmt.to_string();
    let norm = stmt_str.trim();
    if norm.is_empty() {
        return (1, 1);
    }
    let first_token = norm.split_whitespace().next().unwrap_or("");
    let search_slice = &sql[*cursor..];
    if let Some(pos) = search_slice
        .to_uppercase()
        .find(&first_token.to_uppercase())
    {
        let abs_pos = *cursor + pos;
        let start_line = (sql[..abs_pos].matches('\n').count() + 1) as u32;
        let line_count = norm.matches('\n').count() as u32;
        *cursor = abs_pos + first_token.len();
        (start_line, start_line + line_count)
    } else {
        (1, 1)
    }
}

/// Visitor that inspects SQL AST nodes for safety violations.
pub struct AstRuleVisitor<'a> {
    pub violations: Vec<SqlViolation>,
    pub check_drop: bool,
    pub check_unbounded_select: bool,
    pub check_delete_without_where: bool,
    pub check_wildcard_select: bool,
    pub dangerous_functions: Vec<String>,
    pub pattern_substr: Option<&'a str>,
    pub current_statement_sql: String,
    pub current_stmt_lines: (u32, u32),
    deadline: Option<Instant>,
    timed_out: bool,
}

impl<'a> AstRuleVisitor<'a> {
    pub fn new() -> Self {
        Self {
            violations: Vec::new(),
            check_drop: false,
            check_unbounded_select: false,
            check_delete_without_where: false,
            check_wildcard_select: false,
            dangerous_functions: Vec::new(),
            pattern_substr: None,
            current_statement_sql: String::new(),
            current_stmt_lines: (1, 1),
            deadline: None,
            timed_out: false,
        }
    }

    pub(crate) fn with_deadline(mut self, deadline: Option<Instant>) -> Self {
        self.deadline = deadline;
        self
    }

    fn check_deadline(&mut self) -> ControlFlow<()> {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.timed_out = true;
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
}

impl Default for AstRuleVisitor<'_> {
    fn default() -> Self {
        Self::new()
    }
}

fn is_tautology_expr(expr: &Expr) -> bool {
    match expr {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Eq,
            right,
        } => left.to_string() == right.to_string(),
        Expr::Value(v) => v.to_string().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

impl<'a> Visitor for AstRuleVisitor<'a> {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        self.check_deadline()?;
        let stmt_str = statement.to_string();
        self.current_statement_sql = stmt_str.clone();

        // 1. DROP statements
        if self.check_drop && matches!(statement, Statement::Drop { .. }) {
            self.violations.push(SqlViolation {
                start_line: self.current_stmt_lines.0,
                end_line: self.current_stmt_lines.1,
                message: "DROP statement is forbidden by deterministic policy".to_string(),
                statement: stmt_str.clone(),
            });
        }

        // 2. DELETE without WHERE clause (or WHERE clause is tautology like 1=1)
        if self.check_delete_without_where
            && let Statement::Delete(delete) = statement
        {
            let is_unconditional = match &delete.selection {
                None => true,
                Some(expr) => is_tautology_expr(expr),
            };
            if is_unconditional {
                self.violations.push(SqlViolation {
                    start_line: self.current_stmt_lines.0,
                    end_line: self.current_stmt_lines.1,
                    message: "DELETE statement without valid WHERE clause is forbidden".to_string(),
                    statement: stmt_str.clone(),
                });
            }
        }

        // 3. Substring pattern match on statement if configured
        if let Some(pat) = self.pattern_substr
            && !pat.is_empty()
            && (stmt_str.to_uppercase().contains(&pat.to_uppercase()) || stmt_str.contains(pat))
        {
            self.violations.push(SqlViolation {
                start_line: self.current_stmt_lines.0,
                end_line: self.current_stmt_lines.1,
                message: format!("SQL statement matches forbidden pattern: {pat}"),
                statement: stmt_str.clone(),
            });
        }

        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.check_deadline()?;
        if self.check_unbounded_select && !query_is_bounded(query) {
            let stmt_str = query.to_string();
            self.violations.push(SqlViolation {
                start_line: self.current_stmt_lines.0,
                end_line: self.current_stmt_lines.1,
                message: "SELECT query without LIMIT clause is forbidden".to_string(),
                statement: stmt_str,
            });
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        self.check_deadline()?;
        if self.check_wildcard_select {
            let has_wildcard = select.projection.iter().any(|item| {
                matches!(
                    item,
                    SelectItem::Wildcard(..) | SelectItem::QualifiedWildcard(..)
                )
            });
            if has_wildcard {
                self.violations.push(SqlViolation {
                    start_line: self.current_stmt_lines.0,
                    end_line: self.current_stmt_lines.1,
                    message: "Wildcard SELECT (*) is forbidden; specify explicit column names"
                        .to_string(),
                    statement: select.to_string(),
                });
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        self.check_deadline()?;
        if let Expr::Function(func) = expr {
            let func_name = func.name.to_string().to_uppercase();
            for dang in &self.dangerous_functions {
                if func_name == dang.to_uppercase() || func_name.ends_with(&dang.to_uppercase()) {
                    self.violations.push(SqlViolation {
                        start_line: self.current_stmt_lines.0,
                        end_line: self.current_stmt_lines.1,
                        message: format!("Dangerous SQL function invoked: {func_name}"),
                        statement: expr.to_string(),
                    });
                }
            }
        }

        if let Some(pat) = self.pattern_substr
            && !pat.is_empty()
            && pat.len() > 3
        {
            let expr_str = expr.to_string();
            if expr_str.to_uppercase().contains(&pat.to_uppercase()) || expr_str.contains(pat) {
                self.violations.push(SqlViolation {
                    start_line: self.current_stmt_lines.0,
                    end_line: self.current_stmt_lines.1,
                    message: format!("SQL expression matches forbidden pattern: {pat}"),
                    statement: expr_str,
                });
            }
        }
        ControlFlow::Continue(())
    }
}

/// Checks SQL source against a pattern or detector YAML configuration.
pub fn check_sql_rules(sql: &str, pattern: &str, detector_yaml: Option<&str>) -> Vec<SqlViolation> {
    check_sql_rules_with_deadline(sql, pattern, detector_yaml, None).unwrap_or_default()
}

pub(crate) fn check_sql_rules_with_deadline(
    sql: &str,
    pattern: &str,
    detector_yaml: Option<&str>,
    deadline: Option<Instant>,
) -> Result<Vec<SqlViolation>, AnalysisError> {
    check_deadline(deadline)?;
    let Some(statements) = parse_sql_auto_deadline(sql, deadline)? else {
        return Ok(Vec::new());
    };

    let mut visitor = AstRuleVisitor::new().with_deadline(deadline);

    let pat_upper = pattern.to_uppercase();
    let yaml_upper = detector_yaml.unwrap_or("").to_uppercase();

    // Configure checks from pattern or detector
    if pat_upper.contains("DROP") || yaml_upper.contains("DROP") {
        visitor.check_drop = true;
    }
    if pat_upper.contains("LIMIT")
        || pat_upper.contains("UNBOUNDED")
        || yaml_upper.contains("LIMIT")
        || yaml_upper.contains("UNBOUNDED")
    {
        visitor.check_unbounded_select = true;
    }
    if pat_upper.contains("DELETE")
        || pat_upper.contains("WHERE")
        || yaml_upper.contains("DELETE")
        || yaml_upper.contains("WHERE")
    {
        visitor.check_delete_without_where = true;
    }
    if pat_upper.contains("WILDCARD")
        || pat_upper.contains("SELECT *")
        || yaml_upper.contains("WILDCARD")
    {
        visitor.check_wildcard_select = true;
    }

    for fn_name in ["XP_CMDSHELL", "SLEEP", "BENCHMARK", "LOAD_FILE"] {
        if pat_upper.contains(fn_name) || yaml_upper.contains(fn_name) {
            visitor.dangerous_functions.push(fn_name.to_string());
        }
    }

    if !pattern.trim().is_empty()
        && !visitor.check_drop
        && !visitor.check_unbounded_select
        && !visitor.check_delete_without_where
        && !visitor.check_wildcard_select
        && visitor.dangerous_functions.is_empty()
    {
        visitor.pattern_substr = Some(pattern.trim());
    }

    let mut cursor = 0;
    for stmt in &statements {
        check_deadline(deadline)?;
        visitor.current_stmt_lines = statement_lines(sql, stmt, &mut cursor);
        let _ = stmt.visit(&mut visitor);
        if visitor.timed_out {
            return Err(AnalysisError::RuleEvaluation {
                rule_id: "<sql>".into(),
                detail: "analysis deadline exceeded".into(),
            });
        }
    }
    check_deadline(deadline)?;

    visitor.violations.dedup_by(|a, b| {
        a.start_line == b.start_line && a.message == b.message && a.statement == b.statement
    });

    Ok(visitor.violations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dialects_parse() {
        let generic_sql = "SELECT id, name FROM users WHERE id = 1 LIMIT 10;";
        assert!(parse_sql_with_dialect(generic_sql, SqlDialect::Generic).is_ok());

        let pg_sql = "SELECT * FROM users WHERE tags @> ARRAY['admin'] LIMIT 5;";
        assert!(parse_sql_with_dialect(pg_sql, SqlDialect::PostgreSql).is_ok());

        let mysql_sql = "SELECT `id`, `name` FROM `users` LIMIT 10;";
        assert!(parse_sql_with_dialect(mysql_sql, SqlDialect::MySql).is_ok());

        let ansi_sql = "SELECT id FROM users;";
        assert!(parse_sql_with_dialect(ansi_sql, SqlDialect::Ansi).is_ok());
    }

    #[test]
    fn test_visitor_detects_drop() {
        let sql = r#"
CREATE TABLE temp_logs (id INT);
DROP TABLE users;
SELECT * FROM temp_logs LIMIT 1;
"#;
        let violations = check_sql_rules(sql, "DROP TABLE", None);
        assert!(!violations.is_empty());
        assert!(violations.iter().any(|v| v.message.contains("DROP")));
    }

    #[test]
    fn test_visitor_detects_unbounded_select() {
        let sql = "SELECT id, email FROM accounts;";
        let violations = check_sql_rules(sql, "unbounded query limit", None);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].message.contains("LIMIT"));

        let compliant_sql = "SELECT id, email FROM accounts LIMIT 50;";
        let clean = check_sql_rules(compliant_sql, "unbounded query limit", None);
        assert!(clean.is_empty());
    }

    #[test]
    fn test_unbounded_limit_and_fetch_forms_are_rejected() {
        for sql in [
            "SELECT id FROM accounts LIMIT ALL;",
            "SELECT id FROM accounts LIMIT NULL;",
            "SELECT id FROM accounts LIMIT @page_size;",
            "SELECT id FROM accounts FETCH FIRST ROWS ONLY;",
            "SELECT id FROM accounts FETCH FIRST NULL ROWS ONLY;",
            "SELECT id FROM accounts FETCH FIRST @page_size ROWS ONLY;",
        ] {
            assert!(parse_sql_auto(sql).is_ok(), "fixture must parse: {sql}");
            let violations = check_sql_rules(sql, "unbounded query limit", None);
            assert_eq!(violations.len(), 1, "unbounded SQL accepted: {sql}");
        }

        for sql in [
            "SELECT id FROM accounts LIMIT 0;",
            "SELECT id FROM accounts LIMIT 50;",
            "SELECT id FROM accounts LIMIT 5, 50;",
            "SELECT id FROM accounts FETCH FIRST 10 ROWS ONLY;",
            "SELECT id FROM accounts FETCH FIRST 10 PERCENT ROWS WITH TIES;",
        ] {
            assert!(parse_sql_auto(sql).is_ok(), "fixture must parse: {sql}");
            assert!(
                check_sql_rules(sql, "unbounded query limit", None).is_empty(),
                "bounded SQL rejected: {sql}"
            );
        }
    }

    #[test]
    fn test_sql_deadline_degrades_before_parsing() {
        let error = check_sql_rules_with_deadline(
            "SELECT id FROM accounts;",
            "unbounded query limit",
            None,
            Some(Instant::now()),
        )
        .expect_err("expired deadline must interrupt SQL checking");
        assert!(crate::rules::is_deadline_exceeded(&error));
    }

    #[test]
    fn test_visitor_detects_delete_without_where() {
        let sql = "DELETE FROM customer_orders;";
        let violations = check_sql_rules(sql, "DELETE without WHERE", None);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].message.contains("WHERE"));

        let clean_sql = "DELETE FROM customer_orders WHERE status = 'cancelled';";
        let clean = check_sql_rules(clean_sql, "DELETE without WHERE", None);
        assert!(clean.is_empty());

        let tautology_sql = "DELETE FROM customer_orders WHERE 1 = 1;";
        let tautology_v = check_sql_rules(tautology_sql, "DELETE without WHERE", None);
        assert_eq!(tautology_v.len(), 1);
    }
}
