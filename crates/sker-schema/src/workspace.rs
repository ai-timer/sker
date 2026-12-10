use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedConfigLayer {
    pub root_dir: PathBuf,
    pub config_path: PathBuf,
    pub is_ancestor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonorepoScope {
    pub git_root: Option<PathBuf>,
    pub active_root: PathBuf,
    pub config_chain: Vec<ScopedConfigLayer>,
    pub source_roots: Vec<PathBuf>,
}

pub type WorkspaceHierarchy = MonorepoScope;

impl MonorepoScope {
    pub fn bundle_dir(&self) -> PathBuf {
        self.active_root.join(".sker")
    }

    pub fn active_config_path(&self) -> Option<&Path> {
        self.config_chain
            .iter()
            .rfind(|layer| !layer.is_ancestor)
            .or_else(|| self.config_chain.last())
            .map(|layer| layer.config_path.as_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monorepo_scope_helpers_work() {
        let scope = MonorepoScope {
            git_root: Some(PathBuf::from("/repo")),
            active_root: PathBuf::from("/repo/apps/web"),
            config_chain: vec![
                ScopedConfigLayer {
                    root_dir: PathBuf::from("/repo"),
                    config_path: PathBuf::from("/repo/.sker.yaml"),
                    is_ancestor: true,
                },
                ScopedConfigLayer {
                    root_dir: PathBuf::from("/repo/apps/web"),
                    config_path: PathBuf::from("/repo/apps/web/.sker.yaml"),
                    is_ancestor: false,
                },
            ],
            source_roots: vec![PathBuf::from("/repo"), PathBuf::from("/repo/apps/web")],
        };

        assert_eq!(scope.bundle_dir(), PathBuf::from("/repo/apps/web/.sker"));
        assert_eq!(
            scope.active_config_path(),
            Some(Path::new("/repo/apps/web/.sker.yaml"))
        );
    }
}
