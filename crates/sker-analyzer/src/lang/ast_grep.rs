use ast_grep_core::Pattern;
use ast_grep_core::tree_sitter::LanguageExt;
use ast_grep_language::SupportLang;
use sker_schema::Language;

/// Maps a schema Language enum to ast-grep SupportLang.
pub fn support_lang_from_schema(lang: Language) -> Option<SupportLang> {
    match lang {
        Language::Go => Some(SupportLang::Go),
        Language::Python => Some(SupportLang::Python),
        Language::Typescript => Some(SupportLang::Tsx),
        Language::Yaml | Language::Infra => Some(SupportLang::Yaml),
        Language::Rust => Some(SupportLang::Rust),
        Language::Hcl => Some(SupportLang::Hcl),
        Language::Java => Some(SupportLang::Java),
        Language::Sql | Language::Dockerfile | Language::Any => None,
    }
}

/// Infers SupportLang from file extension or filename.
pub fn support_lang_from_path(path: &str) -> Option<SupportLang> {
    let filename = path.rsplit('/').next().unwrap_or(path);
    let ext = filename.rsplit('.').next().unwrap_or("");
    match ext {
        "go" => Some(SupportLang::Go),
        "py" => Some(SupportLang::Python),
        "ts" | "tsx" | "js" | "jsx" => Some(SupportLang::Tsx),
        "yaml" | "yml" => Some(SupportLang::Yaml),
        "rs" => Some(SupportLang::Rust),
        "tf" | "hcl" => Some(SupportLang::Hcl),
        "java" => Some(SupportLang::Java),
        _ => None,
    }
}

/// Matches a code snippet against a pattern using the specified SupportLang.
pub fn find_matches(
    lang: SupportLang,
    src: &str,
    pattern_str: &str,
) -> Result<Vec<(u32, u32, String)>, String> {
    let root = lang.ast_grep(src);
    let pattern = Pattern::new(pattern_str, lang);
    let mut matches = Vec::new();
    for node in root.root().find_all(pattern) {
        let start = node.start_pos().line() as u32 + 1;
        let end = node.end_pos().line() as u32 + 1;
        let text = node.text().to_string();
        matches.push((start, end, text));
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_support_lang_mapping() {
        assert_eq!(
            support_lang_from_schema(Language::Hcl),
            Some(SupportLang::Hcl)
        );
        assert_eq!(
            support_lang_from_schema(Language::Java),
            Some(SupportLang::Java)
        );
        assert_eq!(support_lang_from_path("main.tf"), Some(SupportLang::Hcl));
        assert_eq!(
            support_lang_from_path("terragrunt.hcl"),
            Some(SupportLang::Hcl)
        );
        assert_eq!(support_lang_from_path("App.java"), Some(SupportLang::Java));
    }

    #[test]
    fn test_hcl_ast_grep_matching() {
        let hcl_src = r#"
resource "aws_security_group" "allow_all" {
  name = "allow_all"
  ingress {
    cidr_blocks = ["0.0.0.0/0"]
  }
}
"#;
        let matches = find_matches(SupportLang::Hcl, hcl_src, "cidr_blocks = [\"0.0.0.0/0\"]")
            .expect("hcl pattern match succeeds");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].0 >= 4);
    }

    #[test]
    fn test_java_ast_grep_matching() {
        let java_src = r#"
public class Vulnerable {
    public void deserialize(byte[] data) throws Exception {
        ObjectInputStream in = new ObjectInputStream(new ByteArrayInputStream(data));
        in.readObject();
    }
}
"#;
        let matches = find_matches(
            SupportLang::Java,
            java_src,
            "new ObjectInputStream($$$ARGS)",
        )
        .expect("java pattern match succeeds");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].0 >= 3);
    }
}
