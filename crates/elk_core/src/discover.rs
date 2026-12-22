//! Directory scanning, repository identification, dedup and worktree grouping
//! (docs/plan/03-git-engine.md "仓库发现与身份").

use std::path::{Path, PathBuf};

use crate::config::normalize_path;

/// True when `dir` is a git repository root (contains a `.git` dir or file).
pub fn is_repo_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join(".git").exists()
}

/// Scan `root` for repository roots up to `max_depth` levels below it.
///
/// Uses the `ignore` walker (respects .gitignore), treats any directory with a
/// `.git` entry (dir or file) as a repository, and never returns a nested
/// repository whose ancestor is also a repository (submodules are not
/// auto-added; see docs/plan/03).
pub fn scan_for_repos(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .max_depth(Some(max_depth))
        .build();
    for entry in walker.flatten() {
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            let path = entry.path();
            if is_repo_dir(path) {
                found.push(path.to_path_buf());
            }
        }
    }
    filter_nested(found)
}

/// Drop entries that live inside another found repository.
fn filter_nested(mut found: Vec<PathBuf>) -> Vec<PathBuf> {
    found.sort();
    let mut kept: Vec<PathBuf> = Vec::new();
    for candidate in found {
        let nested = kept
            .iter()
            .any(|root| candidate.starts_with(root) && &candidate != root);
        if !nested {
            kept.push(candidate);
        }
    }
    kept
}

/// A repository with its linked worktrees (docs/plan/03: worktrees are grouped
/// by `common_dir`; the dashboard shows the primary worktree).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoGroup {
    /// Main worktree (or the first one found when the main worktree is absent).
    pub primary: PathBuf,
    /// Other worktrees in the group, excluding `primary`.
    pub worktrees: Vec<PathBuf>,
}

/// Group repository paths that share a git common dir (linked worktrees).
/// Paths that cannot be opened stay as independent groups.
pub fn group_worktrees(paths: Vec<PathBuf>) -> Vec<RepoGroup> {
    // key: normalized common dir
    let mut groups: Vec<(Option<PathBuf>, RepoGroup)> = Vec::new();
    for path in paths {
        let normalized = normalize_path(&path);
        let (key, is_main) = repo_identity(&path);
        let placed = groups.iter_mut().find(|(k, _)| key.is_some() && *k == key);
        match placed {
            Some((_, group)) => {
                if is_main {
                    // Main worktree always becomes the primary of its group.
                    if group.primary != normalized {
                        group
                            .worktrees
                            .push(std::mem::replace(&mut group.primary, normalized));
                    }
                } else {
                    group.worktrees.push(normalized);
                }
            }
            None => groups.push((
                key,
                RepoGroup {
                    primary: normalized,
                    worktrees: Vec::new(),
                },
            )),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

/// Identity of a repository for grouping: normalized common git dir and
/// whether this path is the main worktree (its git dir *is* the common dir).
/// Returns `(None, false)` when the repository cannot be opened.
fn repo_identity(path: &Path) -> (Option<PathBuf>, bool) {
    let Ok(repo) = git2::Repository::open(path) else {
        return (None, false);
    };
    let key = normalize_path(repo.commondir());
    let is_main = normalize_path(repo.path()) == key;
    (Some(key), is_main)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn scan_finds_repos_and_skips_nested() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, &["init", "-q", "repo-a"]);
        run(&root.join("repo-a"), &["config", "user.email", "t@t"]);
        run(&root.join("repo-a"), &["config", "user.name", "t"]);
        run(
            &root.join("repo-a"),
            &["commit", "-q", "--allow-empty", "-m", "init"],
        );
        // nested repo inside repo-a: must be filtered out
        run(&root.join("repo-a"), &["init", "-q", "vendor"]);
        // plain dir with a nested repo two levels down
        run(root, &["init", "-q", "group/repo-b"]);
        // non-repo dir
        std::fs::create_dir_all(root.join("group/notes")).unwrap();

        let found = scan_for_repos(root, 3);
        let names: Vec<String> = found
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            names,
            vec!["group/repo-b".to_string(), "repo-a".to_string()]
        );
    }

    #[test]
    fn is_repo_dir_detects_git_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("worktree")).unwrap();
        std::fs::write(tmp.path().join("worktree/.git"), "gitdir: /somewhere").unwrap();
        assert!(is_repo_dir(&tmp.path().join("worktree")));
        assert!(!is_repo_dir(tmp.path()));
    }

    #[test]
    fn groups_linked_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, &["init", "-q", "main"]);
        let main = root.join("main");
        run(&main, &["config", "user.email", "t@t"]);
        run(&main, &["config", "user.name", "t"]);
        run(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        run(
            &main,
            &["worktree", "add", "-q", "-b", "feature", "../feat"],
        );
        run(root, &["init", "-q", "other"]);

        let groups = group_worktrees(vec![
            root.join("feat"),
            root.join("main"),
            root.join("other"),
        ]);
        let mut summarized: Vec<(String, usize)> = groups
            .iter()
            .map(|g| {
                (
                    g.primary.file_name().unwrap().to_string_lossy().to_string(),
                    g.worktrees.len(),
                )
            })
            .collect();
        summarized.sort();
        assert_eq!(
            summarized,
            vec![("main".to_string(), 1), ("other".to_string(), 0)]
        );
    }
}
