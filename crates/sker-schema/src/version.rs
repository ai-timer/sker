use std::cmp::Ordering;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CompileError, SchemaError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_release: Option<String>,
}

impl SemVer {
    pub fn parse(input: &str) -> Result<Self, SchemaError> {
        let trimmed = input.trim();
        let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let without_build = without_v.split('+').next().unwrap_or(without_v);
        let (core, pre_release) = match without_build.split_once('-') {
            Some((core, pre)) => {
                if pre.is_empty()
                    || pre.split('.').any(|id| {
                        id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                {
                    return Err(SchemaError::InvalidEntry(format!(
                        "invalid SemVer pre-release in `{input}`"
                    )));
                }
                (core, Some(pre.to_string()))
            }
            None => (without_build, None),
        };

        let mut parts = core.split('.');
        let major = parse_numeric_part(parts.next(), input)?;
        let minor = parse_numeric_part(parts.next(), input)?;
        let patch = parse_numeric_part(parts.next(), input)?;
        if parts.next().is_some() {
            return Err(SchemaError::InvalidEntry(format!(
                "invalid SemVer `{input}`: expected major.minor.patch"
            )));
        }

        Ok(Self {
            major,
            minor,
            patch,
            pre_release,
        })
    }
}

fn parse_numeric_part(part: Option<&str>, full: &str) -> Result<u64, SchemaError> {
    let part = part.ok_or_else(|| {
        SchemaError::InvalidEntry(format!(
            "invalid SemVer `{full}`: expected major.minor.patch"
        ))
    })?;
    if part.is_empty() || (part.len() > 1 && part.starts_with('0')) {
        return Err(SchemaError::InvalidEntry(format!(
            "invalid SemVer numeric component `{part}` in `{full}`"
        )));
    }
    part.parse::<u64>().map_err(|_| {
        SchemaError::InvalidEntry(format!(
            "invalid SemVer numeric component `{part}` in `{full}`"
        ))
    })
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| {
                compare_pre_release(self.pre_release.as_deref(), other.pre_release.as_deref())
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre_release(left: Option<&str>, right: Option<&str>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(l), Some(r)) => {
            let mut l_parts = l.split('.');
            let mut r_parts = r.split('.');
            loop {
                match (l_parts.next(), r_parts.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(lp), Some(rp)) => {
                        let ord = match (lp.parse::<u64>(), rp.parse::<u64>()) {
                            (Ok(ln), Ok(rn)) => ln.cmp(&rn),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => lp.cmp(rp),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                }
            }
        }
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre_release {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionConstraintSource {
    SkerYaml,
    SkerVersionFile,
    BothStricter,
}

impl fmt::Display for VersionConstraintSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SkerYaml => f.write_str(".sker.yaml (min_version)"),
            Self::SkerVersionFile => f.write_str(".sker-version"),
            Self::BothStricter => f.write_str(".sker.yaml (min_version) and .sker-version"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VersionConstraint {
    pub required_version: String,
    pub source: VersionConstraintSource,
}

/// Resolves the effective minimum-version constraint from `.sker.yaml` (`min_version`)
/// and `.sker-version`. When both are present and differ, the higher (stricter)
/// SemVer wins and a warning naming both sources is returned.
pub fn resolve_version_constraint(
    yaml_min_version: Option<&str>,
    sker_version_file: Option<&str>,
) -> Result<(Option<VersionConstraint>, Option<String>), CompileError> {
    let yaml_parsed = yaml_min_version
        .map(|raw| {
            SemVer::parse(raw).map_err(|error| CompileError::InvalidEntry {
                rule_id: None,
                detail: format!("invalid min_version in .sker.yaml: {error}"),
            })
        })
        .transpose()?;

    let file_parsed = sker_version_file
        .map(|raw| {
            SemVer::parse(raw).map_err(|error| CompileError::InvalidEntry {
                rule_id: None,
                detail: format!("invalid .sker-version: {error}"),
            })
        })
        .transpose()?;

    match (yaml_parsed, file_parsed) {
        (None, None) => Ok((None, None)),
        (Some(v), None) => Ok((
            Some(VersionConstraint {
                required_version: v.to_string(),
                source: VersionConstraintSource::SkerYaml,
            }),
            None,
        )),
        (None, Some(v)) => Ok((
            Some(VersionConstraint {
                required_version: v.to_string(),
                source: VersionConstraintSource::SkerVersionFile,
            }),
            None,
        )),
        (Some(yv), Some(fv)) => {
            if yv == fv {
                Ok((
                    Some(VersionConstraint {
                        required_version: yv.to_string(),
                        source: VersionConstraintSource::BothStricter,
                    }),
                    None,
                ))
            } else {
                let stricter = if yv > fv { &yv } else { &fv };
                let warning = format!(
                    "conflicting min_version in .sker.yaml ({yv}) and .sker-version ({fv}); enforcing stricter version {stricter}"
                );
                Ok((
                    Some(VersionConstraint {
                        required_version: stricter.to_string(),
                        source: VersionConstraintSource::BothStricter,
                    }),
                    Some(warning),
                ))
            }
        }
    }
}

/// Checks whether `current_cli_version` satisfies `constraint`.
pub fn check_cli_version(
    constraint: &VersionConstraint,
    current_cli_version: &str,
) -> Result<(), CompileError> {
    let required = SemVer::parse(&constraint.required_version).map_err(|error| {
        CompileError::InvalidEntry {
            rule_id: None,
            detail: format!("invalid required version: {error}"),
        }
    })?;
    let current =
        SemVer::parse(current_cli_version).map_err(|error| CompileError::InvalidEntry {
            rule_id: None,
            detail: format!("invalid current CLI version: {error}"),
        })?;

    if current < required {
        return Err(CompileError::VersionMismatch {
            required: required.to_string(),
            current: current.to_string(),
            declared_in: constraint.source.to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_ordering() {
        let v021 = SemVer::parse("0.2.1").unwrap();
        let v030_alpha = SemVer::parse("v0.3.0-alpha.1").unwrap();
        let v030_beta = SemVer::parse("0.3.0-beta").unwrap();
        let v030 = SemVer::parse("0.3.0+build.42").unwrap();
        let v100 = SemVer::parse("1.0.0").unwrap();

        assert!(v021 < v030_alpha);
        assert!(v030_alpha < v030_beta);
        assert!(v030_beta < v030);
        assert!(v030 < v100);
        assert_eq!(v030.to_string(), "0.3.0");
    }

    #[test]
    fn resolve_conflict_picks_stricter_and_warns() {
        let (constraint, warning) =
            resolve_version_constraint(Some("0.2.1"), Some("0.3.0")).unwrap();
        let constraint = constraint.unwrap();
        assert_eq!(constraint.required_version, "0.3.0");
        assert_eq!(constraint.source, VersionConstraintSource::BothStricter);
        assert!(warning.is_some());
    }

    #[test]
    fn check_cli_version_blocks_older_cli() {
        let constraint = VersionConstraint {
            required_version: "0.3.0".into(),
            source: VersionConstraintSource::SkerYaml,
        };
        assert!(check_cli_version(&constraint, "0.2.1").is_err());
        assert!(check_cli_version(&constraint, "0.3.0").is_ok());
        assert!(check_cli_version(&constraint, "0.3.1").is_ok());
    }
}
