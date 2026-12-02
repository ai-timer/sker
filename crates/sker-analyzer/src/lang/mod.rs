pub mod ast_grep;
pub mod dockerfile;
pub mod sql;

use sker_schema::{Language, ParserEngine};

/// Returns the primary parsing engine for a given schema Language.
pub fn engine_for_language(lang: Language) -> ParserEngine {
    match lang {
        Language::Sql => ParserEngine::Sqlparser,
        Language::Dockerfile => ParserEngine::DockerfileParser,
        _ => ParserEngine::AstGrep,
    }
}

/// Infers the ParserEngine from file path.
pub fn engine_for_path(path: &str) -> Option<ParserEngine> {
    let filename = path.rsplit('/').next().unwrap_or(path);
    if filename.eq_ignore_ascii_case("Dockerfile")
        || filename.starts_with("Dockerfile.")
        || path.ends_with(".dockerfile")
    {
        return Some(ParserEngine::DockerfileParser);
    }
    let ext = filename.rsplit('.').next().unwrap_or("");
    match ext {
        "sql" => Some(ParserEngine::Sqlparser),
        "go" | "py" | "ts" | "tsx" | "js" | "jsx" | "yaml" | "yml" | "rs" | "tf" | "hcl"
        | "java" => Some(ParserEngine::AstGrep),
        _ => None,
    }
}
