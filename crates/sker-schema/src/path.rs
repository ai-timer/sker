use std::fmt;
use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid repository path {path}: {reason}")]
pub struct RepoPathError {
    pub path: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, JsonSchema)]
#[serde(try_from = "String", into = "String")]
pub struct RepoPath(String);

impl RepoPath {
    pub fn new(path: impl AsRef<Path>) -> Result<Self, RepoPathError> {
        let path = path.as_ref().to_str().ok_or_else(|| RepoPathError {
            path: path.as_ref().display().to_string(),
            reason: "path must be valid UTF-8",
        })?;
        normalize_repo_path(path).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    pub fn into_path_buf(self) -> PathBuf {
        self.0.into()
    }
}

pub fn normalize_repo_path(path: &str) -> Result<String, RepoPathError> {
    let invalid = |reason| RepoPathError {
        path: path.to_owned(),
        reason,
    };
    if path.contains('\0') {
        return Err(invalid("path contains a NUL byte"));
    }
    let slash_path = path.replace('\\', "/");
    if slash_path.starts_with("//") {
        return Err(invalid("UNC paths are not repository-relative"));
    }
    if slash_path.starts_with('/') || slash_path.starts_with('\\') {
        return Err(invalid("absolute path prefixes are forbidden"));
    }
    let without_prefix = slash_path.trim_start_matches("./");
    if without_prefix.is_empty() {
        return Err(invalid("path is empty"));
    }
    let first = without_prefix.split('/').next().unwrap_or_default();
    if first.len() == 2 && first.as_bytes()[0].is_ascii_alphabetic() && first.ends_with(':') {
        return Err(invalid("drive-qualified paths are not repository-relative"));
    }
    let mut segments = Vec::new();
    for component in Path::new(without_prefix).components() {
        match component {
            Component::Normal(segment) => segments.push(segment.to_string_lossy()),
            Component::CurDir => {}
            Component::ParentDir => return Err(invalid("parent traversal is forbidden")),
            Component::RootDir | Component::Prefix(_) => {
                return Err(invalid("absolute path prefixes are forbidden"));
            }
        }
    }
    if segments.is_empty() {
        return Err(invalid("path is empty"));
    }
    Ok(segments.join("/"))
}

/// Parses a `file://` URL into a local filesystem path, supporting both Unix
/// (`file:///tmp/foo`) and Windows (`file:///D:/a/foo`, `file://D:\a\foo`,
/// `file://localhost/D:/a/foo`) forms.
pub fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if let Some(trimmed) = rest.strip_prefix('/')
        && trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        return Some(PathBuf::from(trimmed));
    }
    Some(PathBuf::from(rest))
}

/// Formats a filesystem path as a cross-platform `file://` URL with forward slashes.
pub fn path_to_file_url(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if normalized.starts_with('/') {
        format!("file://{normalized}")
    } else {
        format!("file:///{normalized}")
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for RepoPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RepoPath {
    type Error = RepoPathError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<RepoPath> for String {
    fn from(value: RepoPath) -> Self {
        value.0
    }
}

impl Serialize for RepoPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for RepoPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)
            .and_then(|value| RepoPath::new(value).map_err(de::Error::custom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_repository_paths() {
        assert_eq!(
            normalize_repo_path("././src//lib.rs").unwrap(),
            "src/lib.rs"
        );
        assert_eq!(RepoPath::new("src/lib.rs").unwrap().as_str(), "src/lib.rs");
    }

    #[test]
    fn rejects_parent_and_drive_paths() {
        for path in [
            "../secret",
            "src/../../secret",
            "C:\\secret",
            "\\\\server\\share",
            "/src/lib.rs",
            "\\src\\lib.rs",
            "//server/share",
        ] {
            assert!(RepoPath::new(path).is_err(), "accepted {path}");
        }
    }

    #[test]
    fn serde_validates_paths() {
        let path: RepoPath = serde_json::from_value(serde_json::json!("./src\\lib.rs")).unwrap();
        assert_eq!(path.as_str(), "src/lib.rs");
        assert!(serde_json::from_value::<RepoPath>(serde_json::json!("../secret")).is_err());
    }

    #[test]
    fn converts_file_urls_cross_platform() {
        assert_eq!(
            file_url_to_path("file:///tmp/archive.tar.gz"),
            Some(PathBuf::from("/tmp/archive.tar.gz"))
        );
        assert_eq!(
            file_url_to_path("file:///D:/a/sker/archive.tar.gz"),
            Some(PathBuf::from("D:/a/sker/archive.tar.gz"))
        );
        assert_eq!(
            file_url_to_path("file://localhost/C:/repo/model.safetensors"),
            Some(PathBuf::from("C:/repo/model.safetensors"))
        );
        assert_eq!(
            file_url_to_path("file://D:\\a\\archive.tar.gz"),
            Some(PathBuf::from("D:\\a\\archive.tar.gz"))
        );
        assert_eq!(file_url_to_path("https://example.com/a.tar.gz"), None);

        assert_eq!(
            path_to_file_url(Path::new("/tmp/a.tar.gz")),
            "file:///tmp/a.tar.gz"
        );
        assert_eq!(
            path_to_file_url(Path::new("D:\\a\\b.tar.gz")),
            "file:///D:/a/b.tar.gz"
        );
    }
}
