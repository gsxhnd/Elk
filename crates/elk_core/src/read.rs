//! libgit2 read-only engine: light snapshots, full status and per-file diffs
//! (docs/plan/03-git-engine.md "libgit2 读清单").
//!
//! `git2::Repository` is not `Send`: every call opens its own repository and
//! drops it before returning, so results can cross threads freely.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use git2::{Delta, DiffOptions, Repository, Status, StatusOptions};

use crate::error::RepoError;
use crate::model::{
    BranchInfo, ChangeCounts, ChangeKind, CommitDetail, CommitEntry, CommitSummary, CompareInfo,
    ConflictFile, DiffHunk, FileChange, HeadState, HunkSet, RefSnapshot, RemoteInfo, RepoFlags,
    RepoSnapshot, RepoState, RepoStatus, StashInfo, SubmoduleInfo, TagInfo, WorktreeInfo,
};

/// Open a repository rooted at `path`.
pub fn open_repo(path: &Path) -> Result<Repository, RepoError> {
    if !path.exists() {
        return Err(RepoError::MissingPath {
            path: path.to_path_buf(),
        });
    }
    Repository::open(path).map_err(|_| RepoError::NotARepo {
        path: path.to_path_buf(),
    })
}

/// Cheap dashboard snapshot: HEAD, upstream divergence, change counts (no
/// rename detection), last commit, repo state and flags.
pub fn light_snapshot(path: &Path) -> Result<RepoSnapshot, RepoError> {
    let started = Instant::now();
    let repo = open_repo(path)?;
    let head = head_state(&repo, path)?;
    let (ahead, behind) = divergence(&repo, path, &head)?;
    let counts = change_counts(&repo, path)?;
    let last_commit = last_commit(&repo, path)?;
    let worktrees = worktree_count(&repo, path)?;
    let remotes = remote_names(&repo, path)?;
    let last_fetched = last_fetched(&repo);
    let flags = repo_flags(&repo, path)?;
    let state = repo_state(&repo);
    Ok(RepoSnapshot {
        head,
        state,
        counts,
        ahead,
        behind,
        last_commit,
        worktrees,
        remotes,
        last_fetched,
        flags,
        scanned_at: SystemTime::now(),
        scan_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32,
    })
}

/// Full status with rename detection: the three file lists plus conflicts.
pub fn full_status(path: &Path) -> Result<RepoStatus, RepoError> {
    let repo = open_repo(path)?;
    if repo.is_bare() {
        return Ok(RepoStatus::default());
    }
    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true)
        .renames_index_to_workdir(true);
    let statuses = repo
        .statuses(Some(&mut opts))
        .map_err(|e| RepoError::git(path, e))?;
    let workdir = repo.workdir().map(|w| w.to_path_buf());

    let mut status = RepoStatus::default();
    for entry in statuses.iter() {
        let s = entry.status();
        let fallback = entry
            .path()
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("?"));

        if s.contains(Status::CONFLICTED) {
            status.conflicted.push(fallback);
            continue;
        }

        if let Some(delta) = entry.head_to_index() {
            // For renames entry.path() reports the old path; prefer the delta.
            let rel = delta_path(&delta).unwrap_or_else(|| fallback.clone());
            let binary = is_binary(workdir.as_deref(), &rel);
            status.staged.push(FileChange {
                path: rel,
                old_path: rename_source(&delta),
                status: delta_kind(delta.status()),
                binary,
            });
        }
        if s.contains(Status::WT_NEW) {
            let binary = is_binary(workdir.as_deref(), &fallback);
            status.untracked.push(FileChange {
                path: fallback.clone(),
                old_path: None,
                status: ChangeKind::Untracked,
                binary,
            });
        } else if let Some(delta) = entry.index_to_workdir() {
            let rel = delta_path(&delta).unwrap_or_else(|| fallback.clone());
            let binary = is_binary(workdir.as_deref(), &rel);
            status.unstaged.push(FileChange {
                path: rel,
                old_path: rename_source(&delta),
                status: delta_kind(delta.status()),
                binary,
            });
        }
    }
    // Stable, user-facing order (docs/plan/04 file lists).
    status.staged.sort_by(|a, b| a.path.cmp(&b.path));
    status.unstaged.sort_by(|a, b| a.path.cmp(&b.path));
    status.untracked.sort_by(|a, b| a.path.cmp(&b.path));
    status.conflicted.sort();
    Ok(status)
}

/// Representative path of a delta (new path, falling back to the old one).
fn delta_path(delta: &git2::DiffDelta<'_>) -> Option<PathBuf> {
    delta
        .new_file()
        .path()
        .or_else(|| delta.old_file().path())
        .map(|p| p.to_path_buf())
}

/// Which side of the working copy a diff is computed against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSide {
    /// HEAD vs index (staged changes).
    Staged,
    /// Index vs worktree (unstaged changes).
    Unstaged,
    /// Untracked file shown as an all-added patch.
    Untracked,
}

/// Per-file patch text plus line stats (docs/plan/03: diffs are generated on
/// demand for the selected file only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub text: String,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
    /// Set when the file is larger than the automatic diff threshold.
    pub too_large: bool,
}

impl FileDiff {
    fn empty() -> Self {
        FileDiff {
            text: String::new(),
            additions: 0,
            deletions: 0,
            binary: false,
            too_large: false,
        }
    }
}

/// Files larger than this are not diffed until the user asks.
pub const DIFF_SIZE_LIMIT: u64 = 1_048_576;

/// Generate the unified diff for one file.
pub fn diff_file(path: &Path, rel_path: &Path, side: DiffSide) -> Result<FileDiff, RepoError> {
    diff_file_limited(path, rel_path, side, false)
}

/// Like [`diff_file`], but `force` skips the 1 MB size gate (still capped at 8 MB).
pub fn diff_file_limited(
    path: &Path,
    rel_path: &Path,
    side: DiffSide,
    force: bool,
) -> Result<FileDiff, RepoError> {
    let abs = path.join(rel_path);
    if let Ok(meta) = std::fs::symlink_metadata(&abs) {
        let limit = if force {
            8 * 1_048_576
        } else {
            DIFF_SIZE_LIMIT
        };
        if meta.is_file() && meta.len() > limit {
            return Ok(FileDiff {
                too_large: true,
                ..FileDiff::empty()
            });
        }
    }
    if side == DiffSide::Untracked {
        return untracked_diff(path, rel_path, force);
    }
    let repo = open_repo(path)?;
    let mut opts = DiffOptions::new();
    opts.pathspec(rel_path);
    let diff = match side {
        DiffSide::Staged => {
            let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
            repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut opts))
        }
        DiffSide::Unstaged => repo.diff_index_to_workdir(None, Some(&mut opts)),
        DiffSide::Untracked => unreachable!(),
    }
    .map_err(|e| RepoError::git(path, e))?;

    patch_for_path(&diff, rel_path, path)
}

/// Locate `rel_path` in a diff and render its unified patch.
fn patch_for_path(
    diff: &git2::Diff<'_>,
    rel_path: &Path,
    path: &Path,
) -> Result<FileDiff, RepoError> {
    let mut idx = None;
    for (i, delta) in diff.deltas().enumerate() {
        let new_path = delta.new_file().path();
        let old_path = delta.old_file().path();
        if new_path == Some(rel_path) || old_path == Some(rel_path) {
            idx = Some(i);
            break;
        }
    }
    let Some(idx) = idx else {
        return Ok(FileDiff::empty());
    };

    let binary = diff
        .get_delta(idx)
        .map(|d| d.flags().is_binary())
        .unwrap_or(false);
    if binary {
        return Ok(FileDiff {
            binary: true,
            ..FileDiff::empty()
        });
    }

    let mut patch = git2::Patch::from_diff(diff, idx)
        .map_err(|e| RepoError::git(path, e))?
        .ok_or_else(|| RepoError::Git {
            path: path.to_path_buf(),
            source: Box::new(git2::Error::from_str("no patch for delta")),
        })?;
    let (_, additions, deletions) = patch.line_stats().map_err(|e| RepoError::git(path, e))?;
    let buf = patch.to_buf().map_err(|e| RepoError::git(path, e))?;
    if buf.len() > 8 * DIFF_SIZE_LIMIT as usize {
        return Ok(FileDiff {
            too_large: true,
            ..FileDiff::empty()
        });
    }
    Ok(FileDiff {
        text: buf.as_str().unwrap_or("").to_string(),
        additions,
        deletions,
        binary: false,
        too_large: false,
    })
}

fn untracked_diff(root: &Path, rel_path: &Path, force: bool) -> Result<FileDiff, RepoError> {
    let abs = root.join(rel_path);
    let meta = std::fs::symlink_metadata(&abs).map_err(|source| RepoError::Io {
        path: abs.clone(),
        source,
    })?;
    let limit = if force {
        8 * 1_048_576
    } else {
        DIFF_SIZE_LIMIT
    };
    if meta.len() > limit {
        return Ok(FileDiff {
            too_large: true,
            ..FileDiff::empty()
        });
    }
    let mut bytes = Vec::new();
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(&abs).map_err(|source| RepoError::Io {
            path: abs.clone(),
            source,
        })?;
        bytes.extend_from_slice(target.as_os_str().as_encoded_bytes());
    } else if meta.is_file() {
        std::fs::File::open(&abs)
            .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
            .map_err(|source| RepoError::Io {
                path: abs.clone(),
                source,
            })?;
        if bytes.len() as u64 > limit {
            return Ok(FileDiff {
                too_large: true,
                ..FileDiff::empty()
            });
        }
    } else {
        return Ok(FileDiff {
            binary: true,
            ..FileDiff::empty()
        });
    }
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Ok(FileDiff {
            binary: true,
            ..FileDiff::empty()
        });
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut patch = format!(
        "diff --git a/{p} b/{p}\nnew file mode 100644\n--- /dev/null\n+++ b/{p}\n@@ -0,0 +1,{n} @@\n",
        p = rel_path.to_string_lossy(),
        n = text.lines().count()
    );
    for line in text.lines() {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    Ok(FileDiff {
        additions: text.lines().count(),
        text: patch,
        deletions: 0,
        binary: false,
        too_large: false,
    })
}

fn head_state(repo: &Repository, path: &Path) -> Result<HeadState, RepoError> {
    let head = match repo.head() {
        Ok(head) => head,
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => return Ok(HeadState::Unborn),
        Err(e) => return Err(RepoError::git(path, e)),
    };
    if repo.head_detached().unwrap_or(false) {
        let oid = head
            .peel_to_commit()
            .map(|c| c.id().to_string())
            .unwrap_or_default();
        return Ok(HeadState::Detached(oid));
    }
    let name = head.shorthand().unwrap_or("").to_string();
    let upstream = local_upstream_name(repo, &name);
    Ok(HeadState::Branch { name, upstream })
}

fn local_upstream_name(repo: &Repository, branch: &str) -> Option<String> {
    repo.find_branch(branch, git2::BranchType::Local)
        .ok()?
        .upstream()
        .ok()?
        .name()
        .ok()
        .flatten()
        .map(str::to_string)
}

fn divergence(
    repo: &Repository,
    path: &Path,
    head: &HeadState,
) -> Result<(Option<usize>, Option<usize>), RepoError> {
    let HeadState::Branch { name, upstream } = head else {
        return Ok((None, None));
    };
    let Some(upstream) = upstream else {
        return Ok((None, None));
    };
    let local_oid = repo
        .find_branch(name, git2::BranchType::Local)
        .map_err(|e| RepoError::git(path, e))?
        .into_reference()
        .target();
    let upstream_ref = repo
        .find_reference(&format!("refs/remotes/{upstream}"))
        .map_err(|e| RepoError::git(path, e))?;
    let (Some(local_oid), Some(upstream_oid)) = (local_oid, upstream_ref.target()) else {
        return Ok((None, None));
    };
    let (ahead, behind) = repo
        .graph_ahead_behind(local_oid, upstream_oid)
        .map_err(|e| RepoError::git(path, e))?;
    Ok((Some(ahead), Some(behind)))
}

fn change_counts(repo: &Repository, path: &Path) -> Result<ChangeCounts, RepoError> {
    if repo.is_bare() {
        return Ok(ChangeCounts::default());
    }
    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(false)
        .renames_index_to_workdir(false);
    let statuses = repo
        .statuses(Some(&mut opts))
        .map_err(|e| RepoError::git(path, e))?;
    let mut counts = ChangeCounts::default();
    for entry in statuses.iter() {
        let s = entry.status();
        if s.contains(Status::CONFLICTED) {
            counts.conflicted += 1;
            continue;
        }
        let index_changed = s.intersects(
            Status::INDEX_NEW
                | Status::INDEX_MODIFIED
                | Status::INDEX_DELETED
                | Status::INDEX_RENAMED
                | Status::INDEX_TYPECHANGE,
        );
        if index_changed {
            counts.staged += 1;
        }
        if s.contains(Status::WT_NEW) {
            counts.untracked += 1;
        } else if s.intersects(
            Status::WT_MODIFIED | Status::WT_DELETED | Status::WT_TYPECHANGE | Status::WT_RENAMED,
        ) {
            counts.unstaged += 1;
        }
    }
    Ok(counts)
}

fn last_commit(repo: &Repository, path: &Path) -> Result<Option<CommitSummary>, RepoError> {
    let Ok(head) = repo.head() else {
        return Ok(None);
    };
    let Ok(commit) = head.peel_to_commit() else {
        return Ok(None);
    };
    let secs = commit.time().seconds().max(0) as u64;
    Ok(Some(CommitSummary {
        oid: commit.id().to_string(),
        summary: commit
            .summary()
            .map_err(|e| RepoError::git(path, e))?
            .unwrap_or("")
            .to_string(),
        author: commit.author().name().unwrap_or("").to_string(),
        time: SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
    }))
}

fn worktree_count(repo: &Repository, path: &Path) -> Result<u8, RepoError> {
    let names = repo.worktrees().map_err(|e| RepoError::git(path, e))?;
    Ok((names.len() + 1).min(u8::MAX as usize) as u8)
}

fn remote_names(repo: &Repository, path: &Path) -> Result<Vec<String>, RepoError> {
    let remotes = repo.remotes().map_err(|e| RepoError::git(path, e))?;
    // StringArray items are Result<Option<&str>, Error>.
    Ok(remotes
        .iter()
        .flatten()
        .flatten()
        .map(str::to_string)
        .collect())
}

fn last_fetched(repo: &Repository) -> Option<SystemTime> {
    std::fs::metadata(repo.commondir().join("FETCH_HEAD"))
        .and_then(|m| m.modified())
        .ok()
}

fn repo_state(repo: &Repository) -> RepoState {
    use git2::RepositoryState as S;
    match repo.state() {
        S::Clean => RepoState::Clean,
        S::Merge => RepoState::Merge,
        S::Revert | S::RevertSequence => RepoState::Revert,
        S::CherryPick | S::CherryPickSequence => RepoState::CherryPick,
        S::Bisect => RepoState::Bisect,
        S::Rebase | S::RebaseInteractive | S::RebaseMerge | S::ApplyMailboxOrRebase => {
            RepoState::Rebase
        }
        S::ApplyMailbox => RepoState::ApplyMailbox,
    }
}

fn repo_flags(repo: &Repository, path: &Path) -> Result<RepoFlags, RepoError> {
    let workdir = repo.workdir().map(|w| w.to_path_buf());
    let shallow = repo.commondir().join("shallow").exists();
    let has_submodules = workdir
        .as_ref()
        .map(|w| w.join(".gitmodules").exists())
        .unwrap_or(false);
    let lfs = workdir
        .as_ref()
        .map(|w| {
            std::fs::read(w.join(".gitattributes"))
                .map(|bytes| {
                    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(65536)]);
                    head.contains("filter=lfs")
                })
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let _ = path;
    Ok(RepoFlags {
        bare: repo.is_bare(),
        shallow,
        linked_worktree: repo.is_worktree(),
        has_submodules,
        lfs,
    })
}

fn delta_kind(delta: Delta) -> ChangeKind {
    match delta {
        Delta::Added => ChangeKind::Added,
        Delta::Deleted => ChangeKind::Deleted,
        Delta::Modified => ChangeKind::Modified,
        Delta::Renamed => ChangeKind::Renamed,
        Delta::Copied => ChangeKind::Copied,
        Delta::Typechange => ChangeKind::Typechange,
        _ => ChangeKind::Modified,
    }
}

fn rename_source(delta: &git2::DiffDelta<'_>) -> Option<PathBuf> {
    let old = delta.old_file().path()?.to_path_buf();
    let new = delta.new_file().path()?;
    (old != new).then_some(old)
}

// ---- history & references (docs/plan/03 "阶段 4：提交图谱", 阶段 4 refs) ----

/// One page of history, newest first, topological + time order.
/// `skip` pages already consumed * `limit` entries are skipped (docs/plan/03:
/// "按页拉取（每页 500）").
pub fn history_page(path: &Path, skip: usize, limit: usize) -> Result<Vec<CommitEntry>, RepoError> {
    let repo = open_repo(path)?;
    let decorations = decoration_map(&repo, path)?;
    let mut walk = repo.revwalk().map_err(|e| RepoError::git(path, e))?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)
        .map_err(|e| RepoError::git(path, e))?;
    // Walk every tip (HEAD plus branch / tag refs) so unmerged branches
    // appear in the graph; the decoration map labels them.
    if walk.push_head().is_err() {
        // Unborn HEAD: fall back to any refs that exist.
    }
    if let Ok(branches) = repo.branches(None) {
        for branch in branches.flatten() {
            if let Some(oid) = branch.0.get().target() {
                let _ = walk.push(oid);
            }
        }
    }

    let mut entries = Vec::with_capacity(limit);
    for oid in walk.skip(skip).take(limit).flatten() {
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let time = commit.time();
        let refs = decorations
            .get(&oid.to_string())
            .cloned()
            .unwrap_or_default();
        entries.push(CommitEntry {
            oid: oid.to_string(),
            summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
            author: commit.author().name().unwrap_or("").to_string(),
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(time.seconds().max(0) as u64),
            parents: commit.parent_ids().map(|p| p.to_string()).collect(),
            refs,
        });
    }
    Ok(entries)
}

/// Map commit oid -> decoration labels (branch / tag names).
fn decoration_map(
    repo: &Repository,
    path: &Path,
) -> Result<std::collections::HashMap<String, Vec<String>>, RepoError> {
    let mut map: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    if let Ok(branches) = repo.branches(None) {
        for branch in branches.flatten() {
            let Ok(name) = branch.0.name() else {
                continue;
            };
            let Some(name) = name else { continue };
            if let Some(oid) = branch.0.get().target() {
                let label = if branch.1 == git2::BranchType::Remote {
                    format!("remotes:{name}")
                } else {
                    format!("heads:{name}")
                };
                map.entry(oid.to_string()).or_default().push(label);
            }
        }
    }
    if let Ok(names) = repo.tag_names(None) {
        for name in names.iter().flatten().flatten() {
            let Ok(reference) = repo.find_reference(&format!("refs/tags/{name}")) else {
                continue;
            };
            if let Ok(commit) = reference.peel_to_commit() {
                map.entry(commit.id().to_string())
                    .or_default()
                    .push(format!("tag:{name}"));
            }
        }
    }
    let _ = path;
    Ok(map)
}

/// Full detail for one commit plus its changed files (first-parent diff).
pub fn commit_detail(path: &Path, oid: &str) -> Result<CommitDetail, RepoError> {
    let repo = open_repo(path)?;
    let oid = git2::Oid::from_str(oid).map_err(|e| RepoError::git(path, e))?;
    let commit = repo.find_commit(oid).map_err(|e| RepoError::git(path, e))?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let tree = commit.tree().map_err(|e| RepoError::git(path, e))?;
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None)
        .map_err(|e| RepoError::git(path, e))?;
    let files = diff_files(&diff);
    Ok(CommitDetail {
        oid: oid.to_string(),
        summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
        message: commit.message().unwrap_or("").to_string(),
        author: format!(
            "{} <{}>",
            commit.author().name().unwrap_or(""),
            commit.author().email().unwrap_or("")
        ),
        committer: format!(
            "{} <{}>",
            commit.committer().name().unwrap_or(""),
            commit.committer().email().unwrap_or("")
        ),
        time: SystemTime::UNIX_EPOCH + Duration::from_secs(commit.time().seconds().max(0) as u64),
        parents: commit.parent_ids().map(|p| p.to_string()).collect(),
        files,
    })
}

/// Unified diff of one file within one commit (first-parent diff).
pub fn diff_commit_file(path: &Path, oid: &str, rel_path: &Path) -> Result<FileDiff, RepoError> {
    let repo = open_repo(path)?;
    let oid = git2::Oid::from_str(oid).map_err(|e| RepoError::git(path, e))?;
    let commit = repo.find_commit(oid).map_err(|e| RepoError::git(path, e))?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let tree = commit.tree().map_err(|e| RepoError::git(path, e))?;
    if let Ok(entry) = tree.get_path(rel_path)
        && let Ok(blob) = repo.find_blob(entry.id())
        && blob.size() as u64 > DIFF_SIZE_LIMIT
    {
        return Ok(FileDiff {
            too_large: true,
            ..FileDiff::empty()
        });
    }
    let mut opts = DiffOptions::new();
    opts.pathspec(rel_path);
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts))
        .map_err(|e| RepoError::git(path, e))?;
    patch_for_path(&diff, rel_path, path)
}

/// File list of a tree-to-tree diff (used by commit detail).
fn diff_files(diff: &git2::Diff<'_>) -> Vec<FileChange> {
    let mut files = Vec::new();
    for delta in diff.deltas() {
        let rel = delta_path(&delta).unwrap_or_else(|| PathBuf::from("?"));
        files.push(FileChange {
            path: rel,
            old_path: rename_source(&delta),
            status: delta_kind(delta.status()),
            binary: delta.flags().is_binary(),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// Everything the references view shows (branches / tags / remotes / stashes).
pub fn refs_snapshot(path: &Path) -> Result<RefSnapshot, RepoError> {
    let mut repo = open_repo(path)?;
    let mut snapshot = RefSnapshot::default();

    if let Ok(branches) = repo.branches(Some(git2::BranchType::Local)) {
        for branch in branches.flatten() {
            let (b, _) = branch;
            let Ok(name) = b.name() else {
                continue;
            };
            let Some(name) = name else { continue };
            let oid = b.get().target().map(|o| o.to_string()).unwrap_or_default();
            let summary = b
                .get()
                .peel_to_commit()
                .ok()
                .and_then(|c| c.summary().ok().flatten().map(str::to_string))
                .unwrap_or_default();
            let upstream = b
                .upstream()
                .ok()
                .and_then(|u| u.name().ok().flatten().map(str::to_string));
            snapshot.local_branches.push(BranchInfo {
                name: name.to_string(),
                upstream,
                is_head: b.is_head(),
                oid,
                summary,
                is_remote: false,
            });
        }
    }
    snapshot.local_branches.sort_by(|a, b| a.name.cmp(&b.name));

    if let Ok(branches) = repo.branches(Some(git2::BranchType::Remote)) {
        for branch in branches.flatten() {
            let (b, _) = branch;
            let Ok(name) = b.name() else {
                continue;
            };
            let Some(name) = name else { continue };
            let oid = b.get().target().map(|o| o.to_string()).unwrap_or_default();
            let summary = b
                .get()
                .peel_to_commit()
                .ok()
                .and_then(|c| c.summary().ok().flatten().map(str::to_string))
                .unwrap_or_default();
            snapshot.remote_branches.push(BranchInfo {
                name: name.to_string(),
                upstream: None,
                is_head: false,
                oid,
                summary,
                is_remote: true,
            });
        }
    }
    snapshot.remote_branches.sort_by(|a, b| a.name.cmp(&b.name));

    if let Ok(names) = repo.tag_names(None) {
        for name in names.iter().flatten().flatten() {
            let Ok(reference) = repo.find_reference(&format!("refs/tags/{name}")) else {
                continue;
            };
            let target = reference
                .peel_to_commit()
                .map(|c| c.id().to_string())
                .unwrap_or_default();
            let annotated = reference.peel_to_tag().is_ok();
            let message = reference
                .peel_to_tag()
                .ok()
                .and_then(|t| t.message().ok().flatten().map(str::to_string));
            snapshot.tags.push(TagInfo {
                name: name.to_string(),
                target,
                annotated,
                message,
            });
        }
    }
    snapshot.tags.sort_by(|a, b| a.name.cmp(&b.name));

    if let Ok(remotes) = repo.remotes() {
        for name in remotes.iter().flatten().flatten() {
            if let Ok(remote) = repo.find_remote(name) {
                snapshot.remotes.push(RemoteInfo {
                    name: name.to_string(),
                    url: remote.url().ok().map(str::to_string),
                    push_url: remote.pushurl().ok().flatten().map(str::to_string),
                });
            }
        }
    }
    snapshot.remotes.sort_by(|a, b| a.name.cmp(&b.name));

    let mut stashes = Vec::new();
    let mut cb = |index: usize, message: &str, oid: &git2::Oid| {
        stashes.push(StashInfo {
            index,
            message: message.to_string(),
            oid: oid.to_string(),
        });
        true
    };
    if repo.stash_foreach(&mut cb).is_err() {
        // No stash support / no stash: leave empty.
    }
    snapshot.stashes = stashes;

    Ok(snapshot)
}

// ---- conflicts / hunks / worktrees / submodules (docs/plan/05 阶段 5) ----

/// Conflict files with their base / ours / theirs blob contents, read from the
/// index conflict stages (1 = base, 2 = ours, 3 = theirs).
pub fn conflict_files(path: &Path) -> Result<Vec<ConflictFile>, RepoError> {
    let repo = open_repo(path)?;
    let index = repo.index().map_err(|e| RepoError::git(path, e))?;
    let mut staged: Vec<(u32, PathBuf, git2::Oid)> = Vec::new();
    for entry in index.iter() {
        let stage = ((entry.flags >> 12) & 0x7) as u32;
        if (1..=3).contains(&stage) {
            let rel = PathBuf::from(String::from_utf8_lossy(&entry.path).to_string());
            staged.push((stage, rel, entry.id));
        }
    }
    let mut by_path: std::collections::BTreeMap<PathBuf, ConflictFile> =
        std::collections::BTreeMap::new();
    let read_blob = |oid: git2::Oid| -> Option<Vec<u8>> {
        if oid.is_zero() {
            return None;
        }
        repo.find_blob(oid).ok().map(|b| b.content().to_vec())
    };
    for (stage, rel, oid) in staged {
        let content = read_blob(oid);
        let entry = by_path.entry(rel).or_insert_with(|| ConflictFile {
            path: PathBuf::new(),
            base: None,
            ours: None,
            theirs: None,
        });
        match stage {
            1 => entry.base = content,
            2 => entry.ours = content,
            _ => entry.theirs = content,
        }
    }
    let mut out: Vec<ConflictFile> = Vec::new();
    for (rel, mut file) in by_path {
        file.path = rel;
        out.push(file);
    }
    Ok(out)
}

/// Compare two refs: ahead / behind counts and the differing files
/// (docs/plan/04 分支比较).
pub fn compare_summary(path: &Path, base: &str, head: &str) -> Result<CompareInfo, RepoError> {
    let repo = open_repo(path)?;
    let base_commit = repo
        .revparse_single(base)
        .and_then(|o| o.peel_to_commit())
        .map_err(|e| RepoError::git(path, e))?;
    let head_commit = repo
        .revparse_single(head)
        .and_then(|o| o.peel_to_commit())
        .map_err(|e| RepoError::git(path, e))?;
    let (ahead, behind) = repo
        .graph_ahead_behind(head_commit.id(), base_commit.id())
        .map_err(|e| RepoError::git(path, e))?;
    let base_tree = base_commit.tree().map_err(|e| RepoError::git(path, e))?;
    let head_tree = head_commit.tree().map_err(|e| RepoError::git(path, e))?;
    let diff = repo
        .diff_tree_to_tree(Some(&base_tree), Some(&head_tree), None)
        .map_err(|e| RepoError::git(path, e))?;
    Ok(CompareInfo {
        base: base.to_string(),
        head: head.to_string(),
        ahead,
        behind,
        files: diff_files(&diff),
    })
}

/// Unified diff of one file between two refs.
pub fn diff_compare_file(
    path: &Path,
    base: &str,
    head: &str,
    rel_path: &Path,
) -> Result<FileDiff, RepoError> {
    let repo = open_repo(path)?;
    let base_commit = repo
        .revparse_single(base)
        .and_then(|o| o.peel_to_commit())
        .map_err(|e| RepoError::git(path, e))?;
    let head_commit = repo
        .revparse_single(head)
        .and_then(|o| o.peel_to_commit())
        .map_err(|e| RepoError::git(path, e))?;
    let base_tree = base_commit.tree().map_err(|e| RepoError::git(path, e))?;
    let head_tree = head_commit.tree().map_err(|e| RepoError::git(path, e))?;
    let mut opts = DiffOptions::new();
    opts.pathspec(rel_path);
    let diff = repo
        .diff_tree_to_tree(Some(&base_tree), Some(&head_tree), Some(&mut opts))
        .map_err(|e| RepoError::git(path, e))?;
    patch_for_path(&diff, rel_path, path)
}
/// Per-file additions / deletions within one commit (first-parent diff), in
/// the same order as [`commit_detail`]'s file list.
pub fn commit_file_stats(
    path: &Path,
    oid: &str,
) -> Result<Vec<(PathBuf, usize, usize)>, RepoError> {
    let repo = open_repo(path)?;
    let oid = git2::Oid::from_str(oid).map_err(|e| RepoError::git(path, e))?;
    let commit = repo.find_commit(oid).map_err(|e| RepoError::git(path, e))?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let tree = commit.tree().map_err(|e| RepoError::git(path, e))?;
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None)
        .map_err(|e| RepoError::git(path, e))?;
    let mut out = Vec::new();
    for (index, delta) in diff.deltas().enumerate() {
        let rel = delta_path(&delta).unwrap_or_else(|| PathBuf::from("?"));
        let (additions, deletions) = match git2::Patch::from_diff(&diff, index) {
            Ok(Some(patch)) => {
                let (_, additions, deletions) =
                    patch.line_stats().map_err(|e| RepoError::git(path, e))?;
                (additions, deletions)
            }
            _ => (0, 0),
        };
        out.push((rel, additions, deletions));
    }
    Ok(out)
}

/// Local and remote branch names whose tip contains the commit (the commit is
/// on the branch), ordered local first, each group sorted by name.
pub fn branches_containing(path: &Path, oid: &str) -> Result<Vec<String>, RepoError> {
    let repo = open_repo(path)?;
    let oid = git2::Oid::from_str(oid).map_err(|e| RepoError::git(path, e))?;
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for (kind, out) in [
        (git2::BranchType::Local, &mut local),
        (git2::BranchType::Remote, &mut remote),
    ] {
        let Ok(branches) = repo.branches(Some(kind)) else {
            continue;
        };
        for branch in branches.flatten() {
            let Ok(name) = branch.0.name() else {
                continue;
            };
            let Some(name) = name else { continue };
            let Some(tip) = branch.0.get().target() else {
                continue;
            };
            if tip == oid || repo.graph_descendant_of(tip, oid).unwrap_or(false) {
                out.push(name.to_string());
            }
        }
        out.sort();
    }
    local.extend(remote);
    Ok(local)
}

/// Split a unified patch into a file header and hunks (hunk-level staging).
pub fn split_patch(text: &str) -> HunkSet {
    let mut file_header = String::new();
    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut current: Option<DiffHunk> = None;
    for line in text.lines() {
        if line.starts_with("@@") {
            if let Some(hunk) = current.take() {
                hunks.push(hunk);
            }
            current = Some(DiffHunk {
                header: line.to_string(),
                lines: Vec::new(),
            });
        } else if let Some(hunk) = current.as_mut() {
            hunk.lines.push(line.to_string());
        } else {
            file_header.push_str(line);
            file_header.push('\n');
        }
    }
    if let Some(hunk) = current.take() {
        hunks.push(hunk);
    }
    HunkSet { file_header, hunks }
}

/// Patch split into hunks for one file (worktree / index / commit sides).
pub fn diff_hunks(path: &Path, rel_path: &Path, side: DiffSide) -> Result<HunkSet, RepoError> {
    let diff = diff_file(path, rel_path, side)?;
    Ok(split_patch(&diff.text))
}

/// Worktrees of a repository (main first, docs/plan/05 worktree 管理).
pub fn worktrees_snapshot(path: &Path) -> Result<Vec<WorktreeInfo>, RepoError> {
    let repo = open_repo(path)?;
    let mut out = Vec::new();
    // Main worktree.
    let main_path = repo
        .workdir()
        .map(|w| w.to_path_buf())
        .unwrap_or_else(|| repo.path().parent().unwrap_or(Path::new("/")).to_path_buf());
    out.push(WorktreeInfo {
        path: main_path,
        is_main: true,
        locked: false,
        prunable: false,
        branch: head_branch_name(&repo),
        head: head_oid(&repo),
    });
    if let Ok(names) = repo.worktrees() {
        for name in names.iter().flatten().flatten() {
            let Ok(worktree) = repo.find_worktree(name) else {
                continue;
            };
            let wt_path = worktree.path().to_path_buf();
            let locked = matches!(
                worktree.is_locked(),
                Ok(git2::WorktreeLockStatus::Locked(_))
            );
            let prunable = worktree.is_prunable(None).unwrap_or(false);
            // Read the worktree's HEAD via its own repository handle.
            let (branch, head) = match Repository::open(&wt_path) {
                Ok(wt_repo) => (head_branch_name(&wt_repo), head_oid(&wt_repo)),
                Err(_) => (None, String::new()),
            };
            out.push(WorktreeInfo {
                path: wt_path,
                is_main: false,
                locked,
                prunable,
                branch,
                head,
            });
        }
    }
    Ok(out)
}

/// Submodules with a simple status label.
pub fn submodules_snapshot(path: &Path) -> Result<Vec<SubmoduleInfo>, RepoError> {
    let repo = open_repo(path)?;
    let mut out = Vec::new();
    if let Ok(submodules) = repo.submodules() {
        for sub in submodules {
            let name = sub.name().unwrap_or("").to_string();
            let sub_path = sub.path().to_path_buf();
            let url = sub.url().ok().flatten().map(str::to_string);
            let abs = repo.workdir().map(|w| w.join(&sub_path));
            let status = match abs {
                Some(abs) if !abs.join(".git").exists() && !abs.exists() => "uninitialized",
                Some(abs) if !abs.join(".git").exists() => "uninitialized",
                Some(abs) => {
                    // Dirty check: any changes in the submodule worktree.
                    match full_status(&abs) {
                        Ok(status) if status.is_clean() => "ok",
                        Ok(_) => "modified",
                        Err(_) => "unknown",
                    }
                }
                None => "unknown",
            };
            out.push(SubmoduleInfo {
                name,
                path: sub_path,
                url,
                status: status.to_string(),
            });
        }
    }
    Ok(out)
}

fn head_branch_name(repo: &Repository) -> Option<String> {
    let head = repo.head().ok()?;
    if repo.head_detached().unwrap_or(false) {
        return None;
    }
    head.shorthand().ok().map(str::to_string)
}

fn head_oid(repo: &Repository) -> String {
    repo.head()
        .ok()
        .and_then(|h| h.peel_to_commit().ok())
        .map(|c| c.id().to_string())
        .unwrap_or_default()
}
/// Cheap binary detection: a NUL byte in the first 8 KiB of the worktree file.
fn is_binary(workdir: Option<&Path>, rel: &Path) -> bool {
    let Some(workdir) = workdir else {
        return false;
    };
    let path = workdir.join(rel);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return false;
    }
    if !meta.is_file() {
        return true;
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return false;
    };
    let mut buf = [0u8; 8192];
    let n = file.read(&mut buf).unwrap_or(0);
    buf[..n].contains(&0)
}

/// Full message of HEAD, for filling the amend editor.
pub fn last_commit_message(path: &Path) -> Result<String, RepoError> {
    let repo = open_repo(path)?;
    let commit = repo
        .head()
        .and_then(|head| head.peel_to_commit())
        .map_err(|e| RepoError::git(path, e))?;
    Ok(commit.message().unwrap_or("").to_string())
}

/// `user.name <user.email>` from the repository config, if set.
pub fn identity(path: &Path) -> Result<String, RepoError> {
    let repo = open_repo(path)?;
    let config = repo.config().map_err(|e| RepoError::git(path, e))?;
    let name = config.get_string("user.name").unwrap_or_default();
    let email = config.get_string("user.email").unwrap_or_default();
    if name.is_empty() && email.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!("{name} <{email}>"))
    }
}

/// One page of history starting at `tip` (a branch, tag or oid). Empty `tip`
/// walks every ref, matching [`history_page`].
pub fn history_from(
    path: &Path,
    tip: &str,
    skip: usize,
    limit: usize,
) -> Result<Vec<CommitEntry>, RepoError> {
    if tip.trim().is_empty() {
        return history_page(path, skip, limit);
    }
    let repo = open_repo(path)?;
    let decorations = decoration_map(&repo, path)?;
    let mut walk = repo.revwalk().map_err(|e| RepoError::git(path, e))?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)
        .map_err(|e| RepoError::git(path, e))?;
    let object = repo
        .revparse_single(tip)
        .map_err(|e| RepoError::git(path, e))?;
    walk.push(object.id())
        .map_err(|e| RepoError::git(path, e))?;
    let mut entries = Vec::with_capacity(limit);
    for oid in walk.skip(skip).take(limit).flatten() {
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let time = commit.time();
        let refs = decorations
            .get(&oid.to_string())
            .cloned()
            .unwrap_or_default();
        entries.push(CommitEntry {
            oid: oid.to_string(),
            summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
            author: commit.author().name().unwrap_or("").to_string(),
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(time.seconds().max(0) as u64),
            parents: commit.parent_ids().map(|p| p.to_string()).collect(),
            refs,
        });
    }
    Ok(entries)
}

/// Reflog entries for HEAD, newest first.
pub fn reflog(path: &Path, limit: usize) -> Result<Vec<CommitEntry>, RepoError> {
    let repo = open_repo(path)?;
    let log = repo.reflog("HEAD").map_err(|e| RepoError::git(path, e))?;
    let mut entries = Vec::new();
    for (index, entry) in log.iter().enumerate() {
        if index >= limit {
            break;
        }
        let oid = entry.id_new();
        let summary = entry.message().ok().flatten().unwrap_or("").to_string();
        let author = entry.committer().name().unwrap_or("").to_string();
        let time = entry.committer().when();
        entries.push(CommitEntry {
            oid: oid.to_string(),
            summary,
            author,
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(time.seconds().max(0) as u64),
            parents: Vec::new(),
            refs: vec![format!("HEAD@{{{index}}}")],
        });
    }
    Ok(entries)
}

/// Commits that touched `rel`, newest first.
pub fn file_history(path: &Path, rel: &Path, limit: usize) -> Result<Vec<CommitEntry>, RepoError> {
    file_history_page(path, "", rel, 0, limit)
}

pub fn file_history_page(
    path: &Path,
    tip: &str,
    rel: &Path,
    mut skip: usize,
    limit: usize,
) -> Result<Vec<CommitEntry>, RepoError> {
    let repo = open_repo(path)?;
    let decorations = decoration_map(&repo, path)?;
    let mut walk = repo.revwalk().map_err(|e| RepoError::git(path, e))?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)
        .map_err(|e| RepoError::git(path, e))?;
    if tip.is_empty() {
        if walk.push_head().is_err() {
            return Ok(Vec::new());
        }
    } else {
        let commit = repo
            .revparse_single(tip)
            .and_then(|object| object.peel_to_commit())
            .map_err(|err| RepoError::git(path, err))?;
        walk.push(commit.id())
            .map_err(|err| RepoError::git(path, err))?;
    }
    let mut entries = Vec::new();
    for oid in walk.flatten() {
        if entries.len() >= limit {
            break;
        }
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
        let Ok(tree) = commit.tree() else {
            continue;
        };
        let mut opts = DiffOptions::new();
        opts.disable_pathspec_match(true).pathspec(rel);
        let Ok(diff) = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts))
        else {
            continue;
        };
        if diff.deltas().len() == 0 {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let time = commit.time();
        entries.push(CommitEntry {
            oid: oid.to_string(),
            summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
            author: commit.author().name().unwrap_or("").to_string(),
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(time.seconds().max(0) as u64),
            parents: commit.parent_ids().map(|p| p.to_string()).collect(),
            refs: decorations
                .get(&oid.to_string())
                .cloned()
                .unwrap_or_default(),
        });
    }
    Ok(entries)
}

/// One blamed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub oid: String,
    pub author: String,
    pub line: String,
}

/// Blame `rel` at HEAD.
pub fn blame_file(path: &Path, rel: &Path) -> Result<Vec<BlameLine>, RepoError> {
    let repo = open_repo(path)?;
    let blame = repo
        .blame_file(rel, None)
        .map_err(|e| RepoError::git(path, e))?;
    let workdir = repo.workdir().unwrap_or(path);
    let text = std::fs::read_to_string(workdir.join(rel)).unwrap_or_default();
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let hunk = blame.get_line(index + 1);
        let (oid, author) = hunk
            .map(|hunk| {
                (
                    hunk.final_commit_id().to_string(),
                    hunk.final_signature()
                        .and_then(|sig| sig.name().ok().map(str::to_string))
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        lines.push(BlameLine {
            oid,
            author,
            line: line.to_string(),
        });
    }
    Ok(lines)
}
