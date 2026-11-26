use dockerfile_parser::{Dockerfile, Instruction, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerfileViolation {
    pub start_line: u32,
    pub end_line: u32,
    pub message: String,
    pub instruction: String,
}

fn byte_to_line(src: &str, byte_offset: usize) -> u32 {
    let safe_offset = byte_offset.min(src.len());
    (src[..safe_offset].matches('\n').count() + 1) as u32
}

pub fn span_to_lines(src: &str, span: Span) -> (u32, u32) {
    let start_line = byte_to_line(src, span.start);
    let end_line = byte_to_line(src, span.end);
    (start_line, end_line.max(start_line))
}

pub fn check_dockerfile_rules(
    content: &str,
    pattern: &str,
    detector_yaml: Option<&str>,
) -> Vec<DockerfileViolation> {
    let dockerfile = match Dockerfile::parse(content) {
        Ok(df) => df,
        Err(_) => return Vec::new(),
    };

    let mut violations = Vec::new();
    let pat_upper = pattern.to_uppercase();
    let yaml_upper = detector_yaml.unwrap_or("").to_uppercase();

    let check_latest = pat_upper.contains("LATEST")
        || pat_upper.contains("TAG")
        || yaml_upper.contains("LATEST")
        || yaml_upper.contains("TAG");

    let forbid_root_user = pat_upper.contains("USER ROOT")
        || pat_upper.contains("USER 0")
        || pat_upper.contains("FORBID ROOT")
        || pat_upper.contains("NON ROOT USER")
        || pat_upper.contains("NON-ROOT USER")
        || yaml_upper.contains("ROOT");

    let require_non_root = pat_upper.contains("REQUIRE NON-ROOT")
        || pat_upper.contains("REQUIRE_NON_ROOT")
        || yaml_upper.contains("REQUIRE_NON_ROOT");

    let check_secrets = pat_upper.contains("SECRET")
        || pat_upper.contains("PASSWORD")
        || pat_upper.contains("API_KEY")
        || pat_upper.contains("TOKEN")
        || pat_upper.contains("CREDENTIAL")
        || yaml_upper.contains("SECRET");

    let mut has_non_root_user = false;
    let mut last_span = Span::new(0, 0);

    for instruction in &dockerfile.instructions {
        match instruction {
            Instruction::From(from_ins) => {
                last_span = from_ins.span;
                if check_latest {
                    let image_str = from_ins.image.content.as_str();
                    if !image_str.eq_ignore_ascii_case("scratch") {
                        let is_latest = image_str.ends_with(":latest")
                            || (!image_str.contains(':') && !image_str.contains('@'))
                            || from_ins
                                .image_parsed
                                .tag
                                .as_ref()
                                .is_some_and(|t| t == "latest");
                        if is_latest {
                            let (start, end) = span_to_lines(content, from_ins.span);
                            violations.push(DockerfileViolation {
                                start_line: start,
                                end_line: end,
                                message: format!(
                                    "Avoid using 'latest' or untagged base image: {image_str}"
                                ),
                                instruction: format!("FROM {image_str}"),
                            });
                        }
                    }
                }
            }
            Instruction::Misc(misc) => {
                last_span = misc.span;
                if misc.instruction.content.eq_ignore_ascii_case("USER") {
                    let user_arg = misc.arguments.to_string().trim().to_lowercase();
                    if user_arg == "root"
                        || user_arg == "0"
                        || user_arg.starts_with("root:")
                        || user_arg.starts_with("0:")
                    {
                        if forbid_root_user {
                            let (start, end) = span_to_lines(content, misc.span);
                            violations.push(DockerfileViolation {
                                start_line: start,
                                end_line: end,
                                message: "Explicit USER root is forbidden".to_string(),
                                instruction: format!("USER {user_arg}"),
                            });
                        }
                    } else if !user_arg.is_empty() {
                        has_non_root_user = true;
                    }
                }
            }
            Instruction::Env(env) => {
                last_span = env.span;
                if check_secrets {
                    for var in &env.vars {
                        let key = var.key.content.to_uppercase();
                        if key.contains("PASSWORD")
                            || key.contains("SECRET")
                            || key.contains("TOKEN")
                            || key.contains("API_KEY")
                            || key.contains("PRIVATE_KEY")
                            || key.contains("CREDENTIAL")
                        {
                            let (start, end) = span_to_lines(content, env.span);
                            violations.push(DockerfileViolation {
                                start_line: start,
                                end_line: end,
                                message: format!("Avoid hardcoding secrets in ENV: {key}"),
                                instruction: format!("ENV {key}=..."),
                            });
                        }
                    }
                }
            }
            Instruction::Arg(arg) => {
                last_span = arg.span;
                if check_secrets {
                    let key = arg.name.content.to_uppercase();
                    if key.contains("PASSWORD")
                        || key.contains("SECRET")
                        || key.contains("TOKEN")
                        || key.contains("API_KEY")
                        || key.contains("PRIVATE_KEY")
                    {
                        let (start, end) = span_to_lines(content, arg.span);
                        violations.push(DockerfileViolation {
                            start_line: start,
                            end_line: end,
                            message: format!("Avoid passing sensitive secrets via ARG: {key}"),
                            instruction: format!("ARG {key}"),
                        });
                    }
                }
            }
            Instruction::Run(run) => {
                last_span = run.span;
                let cmd = match &run.expr {
                    dockerfile_parser::ShellOrExecExpr::Shell(s) => s.to_string(),
                    dockerfile_parser::ShellOrExecExpr::Exec(e) => format!("{e:?}"),
                };
                if pat_upper.contains("SUDO") && cmd.contains("sudo") {
                    let (start, end) = span_to_lines(content, run.span);
                    violations.push(DockerfileViolation {
                        start_line: start,
                        end_line: end,
                        message: "Avoid using sudo in RUN commands".to_string(),
                        instruction: cmd,
                    });
                }
            }
            Instruction::Copy(copy) => {
                last_span = copy.span;
            }
            Instruction::Cmd(cmd) => {
                last_span = cmd.span;
            }
            Instruction::Entrypoint(entry) => {
                last_span = entry.span;
            }
            Instruction::Label(label) => {
                last_span = label.span;
            }
        }

        // Generic pattern matching if specified and specific handlers were not engaged
        if !pattern.trim().is_empty()
            && !check_latest
            && !forbid_root_user
            && !require_non_root
            && !check_secrets
        {
            let ins_str = format!("{instruction:?}");
            if ins_str.to_uppercase().contains(&pat_upper) {
                let (start, end) = span_to_lines(content, last_span);
                violations.push(DockerfileViolation {
                    start_line: start,
                    end_line: end,
                    message: format!("Dockerfile matched pattern: {pattern}"),
                    instruction: ins_str,
                });
            }
        }
    }

    if require_non_root && !has_non_root_user && !dockerfile.instructions.is_empty() {
        let (start, end) = if last_span.end > 0 {
            span_to_lines(content, last_span)
        } else {
            (1, 1)
        };
        violations.push(DockerfileViolation {
            start_line: start,
            end_line: end,
            message: "Dockerfile runs as default root user; specify non-root USER".to_string(),
            instruction: "USER nonroot".to_string(),
        });
    }

    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dockerfile_latest_tag_detection() {
        let df = r#"
FROM alpine:latest
RUN echo hello
USER appuser
"#;
        let violations = check_dockerfile_rules(df, "latest tag forbidden", None);
        assert!(!violations.is_empty());
        assert!(violations.iter().any(|v| v.message.contains("latest")));

        let clean_df = r#"
FROM alpine:3.19
RUN echo hello
USER appuser
"#;
        let clean = check_dockerfile_rules(clean_df, "latest tag forbidden", None);
        assert!(clean.is_empty());
    }

    #[test]
    fn test_dockerfile_non_root_user_detection() {
        let root_df = r#"
FROM alpine:3.19
USER root
RUN echo dangerous
"#;
        let violations = check_dockerfile_rules(root_df, "non root user", None);
        assert!(!violations.is_empty());
        assert!(violations.iter().any(|v| v.message.contains("root")));

        let compliant_df = r#"
FROM alpine:3.19
USER appuser
RUN echo safe
"#;
        let clean = check_dockerfile_rules(compliant_df, "non root user", None);
        assert!(clean.is_empty());
    }

    #[test]
    fn test_dockerfile_sensitive_env_detection() {
        let secret_df = r#"
FROM alpine:3.19
ENV AWS_SECRET_ACCESS_KEY=123456
USER appuser
"#;
        let violations = check_dockerfile_rules(secret_df, "sensitive secrets scan", None);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].message.contains("AWS_SECRET_ACCESS_KEY"));
    }
}
