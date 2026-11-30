use gix::bstr::{BString, ByteSlice};
use gix_imara_diff::{Algorithm, Diff, InternedInput};
use sker_schema::{AnalysisError, DiffEntry, DiffStatus, normalize_repo_path};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::Path,
};

pub const EMPTY_TREE_SHA: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug, Clone)]
pub struct DiffResult {
    pub entries: Vec<DiffEntry>,
    pub base_revision: String,
    pub head_revision: String,
}

type BlobEntry = (Vec<u8>, u32);

pub fn is_sker_internal_path(path: &str) -> bool {
    let Ok(path) = normalize_repo_path(path) else {
        return false;
    };
    let p = path.as_str();
    p.starts_with(".sker/bundle.")
        || p == ".sker/baseline.json"
        || p == ".sker/credential.json"
        || p.starts_with(".sker/cache/")
        || p.starts_with(".sker/tmp/")
        || p.starts_with(".sker/report.")
        || p.ends_with(".sarif")
        || p == "sker-report.json"
}

/// Compute incremental diff range following Sker's strict governance rules:
/// - Explicit `--base <rev>`: diff `<rev>..HEAD` (overlays working tree in local mode); errors on invalid rev.
/// - Local `sker check` (no `--ci`, no `--base`):
///   1) Detect workspace staged + unstaged + untracked non-ignored files (skipping internal sker artifacts).
///   2) If workspace has local changes, diff HEAD (or empty-tree if unborn) against working tree.
///   3) If workspace is clean, fall back to `parent..HEAD` (or empty-tree if root commit).
/// - CI mode (`--ci`, no `--base`): diff `parent..HEAD`; falls back safely to empty tree if root or shallow.
pub fn compute_diff(root: &str, base: Option<&str>, ci: bool) -> Result<DiffResult, AnalysisError> {
    let repo = open_repository(root)?;
    let head = head_commit(&repo)?;
    let head_revision = head
        .as_ref()
        .map(|commit| commit.id().to_string())
        .unwrap_or_else(|| "HEAD".into());

    if let Some(rev) = base {
        let resolved_base = resolve_commit(&repo, rev)?;
        if ci {
            if head.is_none() {
                return Err(diff_unavailable("HEAD does not resolve to a commit"));
            }
            let entries = extract_diff_with_repository(&repo, &resolved_base, "HEAD")?;
            return Ok(DiffResult {
                entries,
                base_revision: rev.into(),
                head_revision: "HEAD".into(),
            });
        }

        let mut tree_entries = if head.is_some() {
            extract_diff_with_repository(&repo, &resolved_base, "HEAD")?
        } else {
            Vec::new()
        };
        let dirty_files = workspace_changed_files(&repo)?;
        if dirty_files.is_empty() {
            return Ok(DiffResult {
                entries: tree_entries,
                base_revision: rev.into(),
                head_revision,
            });
        }
        overlay_worktree(&repo, &resolved_base, dirty_files, &mut tree_entries)?;
        return Ok(DiffResult {
            entries: tree_entries,
            base_revision: rev.into(),
            head_revision: "working-tree".into(),
        });
    }

    if !ci {
        let dirty_files = workspace_changed_files(&repo)?;
        if !dirty_files.is_empty() {
            let base_revision = if head.is_some() { "HEAD" } else { "empty-tree" };
            let entries = worktree_diff(&repo, base_revision, dirty_files)?;
            return Ok(DiffResult {
                entries,
                base_revision: if head.is_some() {
                    "HEAD".into()
                } else {
                    "empty-tree".into()
                },
                head_revision: "working-tree".into(),
            });
        }
    }

    if head.is_none() {
        return Ok(DiffResult {
            entries: Vec::new(),
            base_revision: "empty-tree".into(),
            head_revision: "HEAD".into(),
        });
    }

    let base_revision = head
        .as_ref()
        .and_then(|commit| commit.parent_ids().next())
        .and_then(|parent| repo.find_commit(parent).ok())
        .map(|parent| parent.id().to_string())
        .unwrap_or_else(|| "empty-tree".into());
    let entries = extract_diff_with_repository(&repo, &base_revision, "HEAD")?;
    Ok(DiffResult {
        entries,
        base_revision,
        head_revision: "HEAD".into(),
    })
}

pub fn get_workspace_changed_files(root: &str) -> Result<Vec<String>, AnalysisError> {
    workspace_changed_files(&open_repository(root)?)
}

pub fn get_tracked_files(root: &str) -> Result<Vec<String>, AnalysisError> {
    let repo = open_repository(root)?;
    let index = repo.index_or_empty().map_err(gix_error)?;
    let mut paths = BTreeSet::new();
    for entry in index.entries() {
        let path = normalize_path(entry.path(&index).to_str_lossy().as_ref())?;
        paths.insert(path);
    }
    Ok(paths.into_iter().collect())
}

pub fn list_commits_in_range(
    root: &str,
    from: &str,
    to: &str,
) -> Result<Vec<String>, AnalysisError> {
    let repo = open_repository(root)?;
    let from_id = resolve_commit(&repo, from)?;
    let to_id = resolve_commit(&repo, to)?;
    let to_id = repo
        .rev_parse_single(to_id.as_str())
        .map_err(gix_error)?
        .detach();
    let from_id = repo
        .rev_parse_single(from_id.as_str())
        .map_err(gix_error)?
        .detach();
    let walk = repo
        .rev_walk([to_id])
        .with_hidden([from_id])
        .selected(|_| true)
        .map_err(gix_error)?;
    let mut commits = Vec::new();
    for info in walk {
        commits.push(info.map_err(gix_error)?.id.to_string());
    }
    Ok(commits)
}

pub fn get_blob_at_rev(
    root: &str,
    rev: &str,
    path: &str,
) -> Result<Option<BlobEntry>, AnalysisError> {
    let repo = open_repository(root)?;
    let path = normalize_path(path)?;
    blob_at_revision(&repo, rev, &path)
}

fn open_repository(root: &str) -> Result<gix::Repository, AnalysisError> {
    gix::open_opts(root, gix::open::Options::isolated())
        .or_else(|_| gix::discover(root))
        .map_err(|error| AnalysisError::RepositoryUnavailable {
            detail: error.to_string(),
        })
}

fn head_commit(repo: &gix::Repository) -> Result<Option<gix::Commit<'_>>, AnalysisError> {
    match repo.head_commit() {
        Ok(commit) => Ok(Some(commit)),
        Err(error) => {
            let head = repo.head().map_err(gix_error)?;
            if head.is_unborn() {
                Ok(None)
            } else {
                Err(diff_unavailable(format!("resolving HEAD: {error}")))
            }
        }
    }
}

fn resolve_commit(repo: &gix::Repository, rev: &str) -> Result<String, AnalysisError> {
    if is_empty_tree(rev) {
        return Ok("empty-tree".into());
    }
    let id = repo
        .rev_parse_single(rev)
        .and_then(|id| id.object())
        .map_err(|error| diff_unavailable(format!("resolving revision '{rev}': {error}")))?;
    let commit = id
        .peel_to_commit()
        .map_err(|error| diff_unavailable(format!("peeling revision '{rev}': {error}")))?;
    Ok(commit.id().detach().to_string())
}

fn workspace_changed_files(repo: &gix::Repository) -> Result<Vec<String>, AnalysisError> {
    let status = repo
        .status(gix::progress::Discard)
        .map_err(gix_error)?
        .untracked_files(gix::status::UntrackedFiles::Files)
        .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled);
    let iterator = status.into_iter(Vec::<BString>::new()).map_err(gix_error)?;
    let mut changed = BTreeSet::new();
    for item in iterator {
        let item = item.map_err(gix_error)?;
        insert_changed_path(&mut changed, item.location().to_str_lossy().as_ref())?;
    }
    Ok(changed.into_iter().collect())
}

fn insert_changed_path(paths: &mut BTreeSet<String>, path: &str) -> Result<(), AnalysisError> {
    let path = normalize_path(path)?;
    if !is_sker_internal_path(&path) {
        paths.insert(path);
    }
    Ok(())
}

fn normalize_path(path: &str) -> Result<String, AnalysisError> {
    normalize_repo_path(path).map_err(|error| AnalysisError::DiffUnavailable {
        detail: error.to_string(),
    })
}

fn worktree_diff(
    repo: &gix::Repository,
    base_revision: &str,
    paths: Vec<String>,
) -> Result<Vec<DiffEntry>, AnalysisError> {
    let mut entries = Vec::new();
    overlay_worktree(repo, base_revision, paths, &mut entries)?;
    Ok(entries)
}

fn overlay_worktree(
    repo: &gix::Repository,
    base_revision: &str,
    paths: Vec<String>,
    entries: &mut Vec<DiffEntry>,
) -> Result<(), AnalysisError> {
    let mut entry_map: BTreeMap<String, DiffEntry> = entries
        .drain(..)
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    let (mut filter_pipeline, index) = repo.filter_pipeline(None).map_err(gix_error)?;
    for path in paths {
        let old = blob_at_revision(repo, base_revision, &path)?;
        let new = worktree_blob(repo, &path, &mut filter_pipeline, &index)?;
        if old == new {
            entry_map.remove(&path);
            continue;
        }
        let status = match (&old, &new) {
            (None, Some(_)) => DiffStatus::Added,
            (Some(_), None) => DiffStatus::Deleted,
            (Some(_), Some(_)) => DiffStatus::Modified,
            (None, None) => continue,
        };
        let old_mode = old.as_ref().map(|entry| entry.1);
        let new_mode = new.as_ref().map(|entry| entry.1);
        let old_blob = old.map(|entry| entry.0).unwrap_or_default();
        let new_blob = new.map(|entry| entry.0).unwrap_or_default();
        let (added_lines, modified_lines) = line_changes(&old_blob, &new_blob);
        entry_map.insert(
            path.clone(),
            DiffEntry {
                path,
                status,
                old_mode,
                new_mode,
                old_blob,
                new_blob,
                added_lines,
                modified_lines,
            },
        );
    }
    *entries = entry_map.into_values().collect();
    Ok(())
}

fn blob_at_revision(
    repo: &gix::Repository,
    rev: &str,
    path: &str,
) -> Result<Option<BlobEntry>, AnalysisError> {
    if is_empty_tree(rev) {
        return Ok(None);
    }
    let id = repo.rev_parse_single(rev).map_err(gix_error)?;
    let commit = id
        .object()
        .and_then(|object| object.peel_to_commit())
        .map_err(gix_error)?;
    let mut tree = commit.tree().map_err(gix_error)?;
    let Some(entry) = tree.peel_to_entry_by_path(path).map_err(gix_error)? else {
        return Ok(None);
    };
    let mode = entry.mode().value() as u32;
    if !is_blob_mode(mode) {
        return Ok(None);
    }
    let blob = repo.find_blob(entry.id()).map_err(gix_error)?;
    Ok(Some((blob.data.clone(), mode)))
}

fn worktree_blob(
    repo: &gix::Repository,
    path: &str,
    filter_pipeline: &mut gix::filter::Pipeline<'_>,
    index: &gix::worktree::IndexPersistedOrInMemory,
) -> Result<Option<BlobEntry>, AnalysisError> {
    let worktree = repo
        .workdir()
        .ok_or_else(|| diff_unavailable("repository has no working tree"))?;
    let relative_path = Path::new(path);
    let mut parent_path = worktree.to_path_buf();
    for component in relative_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        parent_path.push(component.as_os_str());
        let metadata = match fs::symlink_metadata(&parent_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(diff_unavailable(format!(
                    "reading worktree parent {}: {error}",
                    parent_path.display()
                )));
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Ok(None);
        }
    }
    let canonical_worktree = fs::canonicalize(worktree)
        .map_err(|error| diff_unavailable(format!("canonicalizing worktree: {error}")))?;
    let canonical_parent = fs::canonicalize(&parent_path)
        .map_err(|error| diff_unavailable(format!("canonicalizing worktree parent: {error}")))?;
    if !canonical_parent.starts_with(&canonical_worktree) {
        return Ok(None);
    }

    let full_path = worktree.join(relative_path);
    let metadata = match fs::symlink_metadata(&full_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(diff_unavailable(format!("reading {full_path:?}: {error}"))),
    };
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(&full_path)
            .map_err(|error| diff_unavailable(format!("reading link {full_path:?}: {error}")))?;
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::ffi::OsStrExt;
            target.as_os_str().as_bytes().to_vec()
        };
        #[cfg(not(unix))]
        let bytes = target.to_string_lossy().into_owned().into_bytes();
        return Ok(Some((bytes, 0o120000)));
    }
    if !metadata.is_file() {
        return Ok(None);
    }

    let file = File::open(&full_path)
        .map_err(|error| diff_unavailable(format!("reading {full_path:?}: {error}")))?;
    let index_state = match index {
        gix::worktree::IndexPersistedOrInMemory::Persisted(index) => index,
        gix::worktree::IndexPersistedOrInMemory::InMemory(index) => index,
    };
    let converted = filter_pipeline
        .convert_to_git(file, relative_path, index_state)
        .map_err(gix_error)?;
    let data = read_stream_to_vec(converted, metadata.len() as usize)
        .map_err(|error| diff_unavailable(format!("converting {full_path:?}: {error}")))?;
    let mode = worktree_file_mode(&metadata);
    Ok(Some((data, mode)))
}

fn read_stream_to_vec<R: std::io::Read>(
    mut reader: R,
    capacity: usize,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(capacity);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(read) => bytes.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn worktree_file_mode(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o111 != 0 {
        0o100755
    } else {
        0o100644
    }
}

#[cfg(not(unix))]
fn worktree_file_mode(_metadata: &fs::Metadata) -> u32 {
    0o100644
}

fn is_blob_mode(mode: u32) -> bool {
    matches!(mode & 0o170000, 0o100000 | 0o120000)
}

fn is_empty_tree(rev: &str) -> bool {
    rev == "empty-tree" || rev == EMPTY_TREE_SHA
}

fn gix_error(error: gix::Error) -> AnalysisError {
    diff_unavailable(error.to_string())
}

fn diff_unavailable(detail: impl Into<String>) -> AnalysisError {
    AnalysisError::DiffUnavailable {
        detail: detail.into(),
    }
}

/// Extract a deterministic tree-to-tree diff using gix's repository/object APIs.
pub fn extract_diff(root: &str, base: &str, head: &str) -> Result<Vec<DiffEntry>, AnalysisError> {
    extract_diff_with_repository(&open_repository(root)?, base, head)
}

fn extract_diff_with_repository(
    repo: &gix::Repository,
    base: &str,
    head: &str,
) -> Result<Vec<DiffEntry>, AnalysisError> {
    let old_tree = tree_at_revision(repo, base)?;
    let new_tree = tree_at_revision(repo, head)?;
    let mut platform = old_tree.changes().map_err(gix_error)?;
    platform.options(|options| {
        options.track_rewrites(None);
    });

    let mut entries = Vec::new();
    let mut failure = None;
    platform
        .for_each_to_obtain_tree(&new_tree, |change| {
            use gix::object::tree::diff::Change;
            let (path, status, old_mode, new_mode, old_id, new_id) = match change {
                Change::Addition {
                    location,
                    entry_mode,
                    id,
                    ..
                } => {
                    if entry_mode.is_tree() {
                        return Ok(std::ops::ControlFlow::Continue(()));
                    }
                    (
                        location,
                        DiffStatus::Added,
                        None,
                        Some(entry_mode.value() as u32),
                        None,
                        Some(id),
                    )
                }
                Change::Deletion {
                    location,
                    entry_mode,
                    id,
                    ..
                } => {
                    if entry_mode.is_tree() {
                        return Ok(std::ops::ControlFlow::Continue(()));
                    }
                    (
                        location,
                        DiffStatus::Deleted,
                        Some(entry_mode.value() as u32),
                        None,
                        Some(id),
                        None,
                    )
                }
                Change::Modification {
                    location,
                    previous_entry_mode,
                    previous_id,
                    entry_mode,
                    id,
                    ..
                } => {
                    if entry_mode.is_tree() || previous_entry_mode.is_tree() {
                        return Ok(std::ops::ControlFlow::Continue(()));
                    }
                    (
                        location,
                        DiffStatus::Modified,
                        Some(previous_entry_mode.value() as u32),
                        Some(entry_mode.value() as u32),
                        Some(previous_id),
                        Some(id),
                    )
                }
                Change::Rewrite { .. } => return Ok(std::ops::ControlFlow::Continue(())),
            };
            let path = match normalize_path(path.to_str_lossy().as_ref()) {
                Ok(path) => path,
                Err(error) => {
                    failure = Some(error);
                    return Ok(std::ops::ControlFlow::Break(()));
                }
            };
            if is_sker_internal_path(&path) {
                return Ok(std::ops::ControlFlow::Continue(()));
            }
            let old_blob = match read_tree_blob(repo, old_mode, old_id) {
                Ok(blob) => blob,
                Err(error) => {
                    failure = Some(error);
                    return Ok(std::ops::ControlFlow::Break(()));
                }
            };
            let new_blob = match read_tree_blob(repo, new_mode, new_id) {
                Ok(blob) => blob,
                Err(error) => {
                    failure = Some(error);
                    return Ok(std::ops::ControlFlow::Break(()));
                }
            };
            let (added_lines, modified_lines) = line_changes(&old_blob, &new_blob);
            entries.push(DiffEntry {
                path,
                status,
                old_mode,
                new_mode,
                old_blob,
                new_blob,
                added_lines,
                modified_lines,
            });
            Ok(std::ops::ControlFlow::Continue(()))
        })
        .map_err(gix_error)?;
    if let Some(error) = failure {
        return Err(error);
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn tree_at_revision<'repo>(
    repo: &'repo gix::Repository,
    rev: &str,
) -> Result<gix::Tree<'repo>, AnalysisError> {
    if is_empty_tree(rev) {
        return Ok(repo.empty_tree());
    }
    let id = repo.rev_parse_single(rev).map_err(gix_error)?;
    id.object()
        .and_then(|object| object.peel_to_commit())
        .map_err(gix_error)?
        .tree()
        .map_err(gix_error)
}

fn read_tree_blob(
    repo: &gix::Repository,
    mode: Option<u32>,
    id: Option<gix::Id<'_>>,
) -> Result<Vec<u8>, AnalysisError> {
    let Some(id) = id else {
        return Ok(Vec::new());
    };
    if !mode.is_some_and(is_blob_mode) {
        return Ok(Vec::new());
    }
    Ok(repo.find_blob(id).map_err(gix_error)?.data.clone())
}

fn line_changes(old: &[u8], new: &[u8]) -> (Vec<u32>, Vec<u32>) {
    let input = InternedInput::new(old, new);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    let mut added = Vec::new();
    let mut modified = Vec::new();
    for hunk in diff.hunks() {
        let after_start = hunk.after.start + 1;
        let after_end = hunk.after.end;
        added.extend(after_start..=after_end);
        if hunk.before.start != hunk.before.end {
            let replaced =
                (hunk.after.end - hunk.after.start).min(hunk.before.end - hunk.before.start);
            modified.extend(after_start..after_start + replaced);
        }
    }
    (added, modified)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_changes_excludes_unchanged_lines_between_edits() {
        let (added, modified) = line_changes(b"a\nb\nc\nd\ne\n", b"a\nB\nc\nD\ne\n");
        assert_eq!(added, vec![2, 4]);
        assert_eq!(modified, vec![2, 4]);
    }

    #[test]
    fn line_changes_distinguishes_insertions_and_deletions() {
        let (added, modified) = line_changes(b"a\nb\nc\n", b"a\nx\nb\nc\n");
        assert_eq!(added, vec![2]);
        assert!(modified.is_empty());

        let (added, modified) = line_changes(b"a\nb\nc\n", b"a\nc\n");
        assert!(added.is_empty());
        assert!(modified.is_empty());
    }
}
