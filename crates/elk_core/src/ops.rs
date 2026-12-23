//! Write-operation semantics through the git CLI
//! (docs/plan/03-git-engine.md "命令行写操作").
//!
//! Each function returns a fully-specified [`GitCommand`]; execution and
//! streaming happen in `cli::GitCli::run`. Paths always come after `--`.

use std::path::{Path, PathBuf};

use crate::cli::{GitCli, GitCommand};

/// Above this many paths we switch to `--pathspec-from-file=-` (NUL separated)
/// to avoid command line length limits (docs/plan/03).
const PATHSPEC_INLINE_LIMIT: usize = 50;

/// How a pre-flight check refused an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipReason {
    /// Stable i18n key, e.g. "skip.dirty".
    pub key: &'static str,
    /// Human-readable detail (file / state names).
    pub detail: String,
}

fn pathspec_args(cli: &GitCli, args: &mut Vec<String>, paths: &[PathBuf]) -> Option<String> {
    if paths.len() > PATHSPEC_INLINE_LIMIT && cli.version.supports_pathspec_from_file() {
        args.push("--pathspec-from-file=-".to_string());
        args.push("--pathspec-file-nul".to_string());
        let mut data = String::new();
        for path in paths {
            data.push_str(":(literal)");
            data.push_str(&path.to_string_lossy());
            data.push('\0');
        }
        Some(data)
    } else {
        args.push("--".to_string());
        for path in paths {
            args.push(format!(":(literal){}", path.to_string_lossy()));
        }
        None
    }
}

fn build(repo: &Path, args: Vec<String>, stdin: Option<String>) -> GitCommand {
    GitCommand {
        args,
        cwd: repo.to_path_buf(),
        stdin_data: stdin,
        read_only: false,
    }
}

/// `git add -- <paths>` (or `git add -A` when `paths` is empty).
pub fn stage(cli: &GitCli, repo: &Path, paths: &[PathBuf]) -> GitCommand {
    if paths.is_empty() {
        return stage_all(repo);
    }
    let mut args = vec!["add".to_string()];
    let stdin = pathspec_args(cli, &mut args, paths);
    build(repo, args, stdin)
}

/// `git add -A`
pub fn stage_all(repo: &Path) -> GitCommand {
    build(repo, vec!["add".to_string(), "-A".to_string()], None)
}

/// `git restore --staged -- <paths>`; empty paths unstage everything
/// (root pathspec `:/`).
pub fn unstage(cli: &GitCli, repo: &Path, paths: &[PathBuf]) -> GitCommand {
    if paths.is_empty() {
        return build(
            repo,
            vec![
                "restore".to_string(),
                "--staged".to_string(),
                "--".to_string(),
                ":/".to_string(),
            ],
            None,
        );
    }
    let mut args = vec!["restore".to_string(), "--staged".to_string()];
    let stdin = pathspec_args(cli, &mut args, paths);
    build(repo, args, stdin)
}

/// `git restore --worktree -- <paths>` for tracked files.
pub fn discard_tracked(cli: &GitCli, repo: &Path, paths: &[PathBuf]) -> GitCommand {
    let mut args = vec!["restore".to_string(), "--worktree".to_string()];
    let stdin = pathspec_args(cli, &mut args, paths);
    build(repo, args, stdin)
}

/// `git clean -f -- <paths>` for untracked files (caller must confirm).
pub fn discard_untracked(cli: &GitCli, repo: &Path, paths: &[PathBuf]) -> GitCommand {
    let mut args = vec!["clean".to_string(), "-f".to_string()];
    let stdin = pathspec_args(cli, &mut args, paths);
    build(repo, args, stdin)
}

/// Move untracked paths to the system trash. Returns the first error.
pub fn trash_untracked(repo: &Path, paths: &[PathBuf]) -> Result<(), String> {
    let repository = crate::read::open_repo(repo).map_err(|err| err.to_string())?;
    let workdir = repository
        .workdir()
        .ok_or_else(|| "repository has no worktree".to_owned())?;
    for path in paths {
        if !path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
            || repository.status_file(path).ok() != Some(git2::Status::WT_NEW)
        {
            return Err(format!("{} is no longer an untracked file", path.display()));
        }
        let abs = workdir.join(path);
        crate::trash::move_to_trash(&abs).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    Ok(())
}

/// True when the worktree file still contains conflict markers.
pub fn has_conflict_markers(repo: &Path, rel: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(repo.join(rel)) else {
        return false;
    };
    text.lines().any(|line| {
        line.starts_with("<<<<<<<")
            || line.starts_with(">>>>>>>")
            || line.starts_with("|||||||")
            || line == "======="
    })
}

/// `git commit -F -` (message via stdin, hooks run normally).
/// With `amend` and an empty message: `--amend --no-edit`.
pub fn commit(repo: &Path, message: &str, amend: bool) -> GitCommand {
    commit_with(repo, message, amend, false)
}

/// Commit, optionally amending and adding a Signed-off-by trailer.
pub fn commit_with(repo: &Path, message: &str, amend: bool, signoff: bool) -> GitCommand {
    let message = message.trim();
    if amend && message.is_empty() {
        let mut args = vec![
            "commit".to_string(),
            "--amend".to_string(),
            "--no-edit".to_string(),
        ];
        if signoff {
            args.push("--signoff".to_string());
        }
        return build(repo, args, None);
    }
    let mut args = vec!["commit".to_string()];
    if amend {
        args.push("--amend".to_string());
    }
    if signoff {
        args.push("--signoff".to_string());
    }
    args.push("-F".to_string());
    args.push("-".to_string());
    build(repo, args, Some(format!("{message}\n")))
}

/// `git push` / `git push --set-upstream origin <branch>`.
pub fn push(repo: &Path, set_upstream_branch: Option<&str>) -> GitCommand {
    match set_upstream_branch {
        Some(branch) => build(
            repo,
            vec![
                "push".to_string(),
                "--set-upstream".to_string(),
                "origin".to_string(),
                branch.to_string(),
            ],
            None,
        ),
        None => build(repo, vec!["push".to_string()], None),
    }
}

/// `git fetch --all --prune --progress`
pub fn fetch_all(repo: &Path) -> GitCommand {
    build(
        repo,
        vec![
            "fetch".to_string(),
            "--all".to_string(),
            "--prune".to_string(),
            "--progress".to_string(),
        ],
        None,
    )
}

/// `git pull --ff-only` (the only batch-safe pull, docs/plan/03).
pub fn pull_ff_only(repo: &Path) -> GitCommand {
    build(
        repo,
        vec!["pull".to_string(), "--ff-only".to_string()],
        None,
    )
}

// ---- reference operations (docs/plan/03 "命令行写操作", 阶段 4) ----

/// `git switch <name>` (checkout an existing branch).
pub fn checkout(repo: &Path, name: &str) -> GitCommand {
    build(repo, vec!["switch".to_string(), name.to_string()], None)
}

/// `git switch -c <name> [<start>]` (create and checkout).
pub fn create_branch(repo: &Path, name: &str, start: Option<&str>) -> GitCommand {
    let mut args = vec!["switch".to_string(), "-c".to_string(), name.to_string()];
    if let Some(start) = start
        && !start.is_empty()
    {
        args.push(start.to_string());
    }
    build(repo, args, None)
}

/// `git branch -m <old> <new>` (rename; empty old = current branch).
pub fn rename_branch(repo: &Path, old: &str, new: &str) -> GitCommand {
    let mut args = vec!["branch".to_string(), "-m".to_string()];
    if !old.is_empty() {
        args.push(old.to_string());
    }
    args.push(new.to_string());
    build(repo, args, None)
}

/// `git branch -d|-D <name>`.
pub fn delete_branch(repo: &Path, name: &str, force: bool) -> GitCommand {
    build(
        repo,
        vec![
            "branch".to_string(),
            if force { "-D" } else { "-d" }.to_string(),
            name.to_string(),
        ],
        None,
    )
}

/// `git merge <branch>`.
pub fn merge(repo: &Path, branch: &str) -> GitCommand {
    build(repo, vec!["merge".to_string(), branch.to_string()], None)
}

/// `git rebase <upstream>`.
pub fn rebase(repo: &Path, upstream: &str) -> GitCommand {
    build(repo, vec!["rebase".to_string(), upstream.to_string()], None)
}

/// `git branch --set-upstream-to=<upstream> <branch>`.
pub fn set_upstream(repo: &Path, branch: &str, upstream: &str) -> GitCommand {
    build(
        repo,
        vec![
            "branch".to_string(),
            format!("--set-upstream-to={upstream}"),
            branch.to_string(),
        ],
        None,
    )
}

/// `git tag -a <name> -m <msg> [<target>]` (annotated) or
/// `git tag <name> [<target>]` (lightweight).
pub fn create_tag(
    repo: &Path,
    name: &str,
    message: Option<&str>,
    target: Option<&str>,
) -> GitCommand {
    let mut args = vec!["tag".to_string()];
    if let Some(message) = message {
        args.push("-a".to_string());
        args.push(name.to_string());
        args.push("-m".to_string());
        args.push(message.to_string());
    } else {
        args.push(name.to_string());
    }
    if let Some(target) = target
        && !target.is_empty()
    {
        args.push(target.to_string());
    }
    build(repo, args, None)
}

/// `git tag -d <name>`.
pub fn delete_tag(repo: &Path, name: &str) -> GitCommand {
    build(
        repo,
        vec!["tag".to_string(), "-d".to_string(), name.to_string()],
        None,
    )
}

/// `git stash push [-m <msg>]`.
pub fn stash_push(repo: &Path, message: Option<&str>) -> GitCommand {
    let mut args = vec!["stash".to_string(), "push".to_string()];
    if let Some(message) = message
        && !message.is_empty()
    {
        args.push("-m".to_string());
        args.push(message.to_string());
    }
    build(repo, args, None)
}

/// `git stash pop [stash@{n}]`.
pub fn stash_pop(repo: &Path, index: usize) -> GitCommand {
    let mut args = vec!["stash".to_string(), "pop".to_string()];
    if index > 0 {
        args.push(format!("stash@{{{index}}}"));
    }
    build(repo, args, None)
}

/// `git stash drop stash@{n}`.
pub fn stash_drop(repo: &Path, index: usize) -> GitCommand {
    build(
        repo,
        vec![
            "stash".to_string(),
            "drop".to_string(),
            format!("stash@{{{index}}}"),
        ],
        None,
    )
}

/// `git remote add <name> <url>`.
pub fn remote_add(repo: &Path, name: &str, url: &str) -> GitCommand {
    build(
        repo,
        vec![
            "remote".to_string(),
            "add".to_string(),
            name.to_string(),
            url.to_string(),
        ],
        None,
    )
}

/// `git remote remove <name>`.
pub fn remote_remove(repo: &Path, name: &str) -> GitCommand {
    build(
        repo,
        vec!["remote".to_string(), "remove".to_string(), name.to_string()],
        None,
    )
}

/// Pre-flight before merge / rebase (docs/plan/03 "前置检查" spirit): refuse
/// dirty worktrees and mid-operation states instead of forcing the operation.
pub fn ref_op_precheck(counts_dirty: bool, state_marker: Option<&str>) -> Result<(), SkipReason> {
    if let Some(marker) = state_marker {
        return Err(SkipReason {
            key: "skip.state",
            detail: marker.to_string(),
        });
    }
    if counts_dirty {
        return Err(SkipReason {
            key: "skip.dirty",
            detail: String::new(),
        });
    }
    Ok(())
}

// ---- conflict resolution & stage-5 operations (docs/plan/05) ----

/// `git checkout --ours -- <paths>` (first half of "use ours"; the caller
/// follows up with [`mark_resolved`] since a checkout alone leaves the
/// conflict stages in place).
pub fn checkout_side(repo: &Path, side: OursOrTheirs, paths: &[PathBuf]) -> GitCommand {
    let mut args = vec![
        "checkout".to_string(),
        match side {
            OursOrTheirs::Ours => "--ours",
            OursOrTheirs::Theirs => "--theirs",
        }
        .to_string(),
        "--".to_string(),
    ];
    for path in paths {
        args.push(format!(":(literal){}", path.to_string_lossy()));
    }
    build(repo, args, None)
}

/// Which side to take when resolving a conflict file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OursOrTheirs {
    Ours,
    Theirs,
}

/// `git add -- <paths>`: mark conflict files as resolved.
pub fn mark_resolved(cli: &GitCli, repo: &Path, paths: &[PathBuf]) -> GitCommand {
    if paths.is_empty() {
        return build(repo, vec!["add".to_string(), "-A".to_string()], None);
    }
    let mut args = vec!["add".to_string()];
    let stdin = pathspec_args(cli, &mut args, paths);
    build(repo, args, stdin)
}

/// `git merge|rebase|cherry-pick|revert --continue` for the current state.
pub fn conflict_continue(repo: &Path, state_marker: &str) -> Option<GitCommand> {
    let sub = match state_marker {
        "MERGE" => "merge",
        "REBASE" => "rebase",
        "CHERRY-PICK" => "cherry-pick",
        "REVERT" => "revert",
        _ => return None,
    };
    Some(build(
        repo,
        vec![sub.to_string(), "--continue".to_string()],
        None,
    ))
}

/// `git merge|rebase|cherry-pick|revert --abort` for the current state.
pub fn conflict_abort(repo: &Path, state_marker: &str) -> Option<GitCommand> {
    let sub = match state_marker {
        "MERGE" => "merge",
        "REBASE" => "rebase",
        "CHERRY-PICK" => "cherry-pick",
        "REVERT" => "revert",
        _ => return None,
    };
    Some(build(
        repo,
        vec![sub.to_string(), "--abort".to_string()],
        None,
    ))
}

/// `git rebase --skip`.
pub fn conflict_skip(repo: &Path) -> GitCommand {
    build(repo, vec!["rebase".to_string(), "--skip".to_string()], None)
}

/// `git apply --cached [-R]` with the selected-hunk patch on stdin.
pub fn apply_hunks(repo: &Path, patch: &str, reverse: bool) -> GitCommand {
    let mut args = vec!["apply".to_string(), "--cached".to_string()];
    if reverse {
        args.push("-R".to_string());
    }
    build(repo, args, Some(patch.to_string()))
}

/// `git worktree add [-b <branch>] <path>`.
pub fn worktree_add(repo: &Path, path: &Path, branch: Option<&str>) -> GitCommand {
    let mut args = vec!["worktree".to_string(), "add".to_string()];
    if let Some(branch) = branch
        && !branch.is_empty()
    {
        args.push("-b".to_string());
        args.push(branch.to_string());
    }
    args.push(path.to_string_lossy().to_string());
    build(repo, args, None)
}

/// `git worktree remove <path>`.
pub fn worktree_remove(repo: &Path, path: &Path) -> GitCommand {
    build(
        repo,
        vec![
            "worktree".to_string(),
            "remove".to_string(),
            path.to_string_lossy().to_string(),
        ],
        None,
    )
}

/// `git worktree prune`.
pub fn worktree_prune(repo: &Path) -> GitCommand {
    build(
        repo,
        vec!["worktree".to_string(), "prune".to_string()],
        None,
    )
}

/// `git submodule update --init --recursive`.
pub fn submodule_update(repo: &Path) -> GitCommand {
    build(
        repo,
        vec![
            "submodule".to_string(),
            "update".to_string(),
            "--init".to_string(),
            "--recursive".to_string(),
        ],
        None,
    )
}

/// `git cherry-pick <oid>`.
pub fn cherry_pick(repo: &Path, oid: &str) -> GitCommand {
    build(repo, vec!["cherry-pick".to_string(), oid.to_string()], None)
}

/// `git revert --no-edit <oid>`.
pub fn revert_commit(repo: &Path, oid: &str) -> GitCommand {
    build(
        repo,
        vec![
            "revert".to_string(),
            "--no-edit".to_string(),
            oid.to_string(),
        ],
        None,
    )
}

/// `git clone <url> <dest>`. `cwd` is the destination's parent.
pub fn clone_repo(url: &str, dest: &Path) -> GitCommand {
    let cwd = dest
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    GitCommand {
        args: vec![
            "clone".to_string(),
            "--".to_string(),
            url.to_string(),
            dest.file_name()
                .unwrap_or(dest.as_os_str())
                .to_string_lossy()
                .into_owned(),
        ],
        cwd,
        stdin_data: None,
        read_only: false,
    }
}

/// `git init`.
pub fn init_repo(repo: &Path) -> GitCommand {
    build(repo, vec!["init".to_string()], None)
}

/// `git reset --soft|--mixed|--hard <oid>`.
pub fn reset(repo: &Path, oid: &str, mode: &str) -> GitCommand {
    let flag = match mode {
        "soft" => "--soft",
        "hard" => "--hard",
        _ => "--mixed",
    };
    build(
        repo,
        vec!["reset".to_string(), flag.to_string(), oid.to_string()],
        None,
    )
}

/// Local branch name for a remote-tracking ref: `origin/feature/login` →
/// `feature/login`.
pub fn local_name_from_remote(remote_branch: &str) -> String {
    remote_branch
        .split_once('/')
        .map(|(_, rest)| rest.to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| remote_branch.to_string())
}

/// `git rebase -i <onto>` command text handed to the terminal.
pub fn interactive_rebase_command(onto: &str) -> String {
    format!("git rebase -i {onto}")
}

/// Generate the interactive-rebase todo list for `commits` (newest first),
/// to be handed to the sequence editor (docs/plan/05 交互式 rebase 移交).
pub fn interactive_rebase_todo(commits: &[crate::model::CommitEntry]) -> String {
    let mut out = String::new();
    for commit in commits {
        out.push_str("pick ");
        out.push_str(&commit.oid.chars().take(7).collect::<String>());
        out.push(' ');
        out.push_str(&commit.summary);
        out.push('\n');
    }
    out.push_str("\n# Rebase above commits onto the chosen base.\n");
    out
}

/// Append patterns to the repository's `.gitignore` (docs/plan/05 快速添加).
pub fn gitignore_add(repo: &Path, pattern: &str) -> std::io::Result<()> {
    use std::io::Write;
    let file = repo.join(".gitignore");
    let mut suffix = match std::fs::read(&file) {
        Ok(bytes) if !bytes.is_empty() && !bytes.ends_with(b"\n") => String::from("\n"),
        Ok(_) => String::new(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    suffix.push_str(pattern);
    suffix.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?
        .write_all(suffix.as_bytes())
}
/// Pre-flight before a batch pull (docs/plan/03 "前置检查"): refuse dirty
/// worktrees and mid-operation states instead of forcing the pull through.
pub fn pull_precheck(counts_dirty: bool, state_marker: Option<&str>) -> Result<(), SkipReason> {
    if let Some(marker) = state_marker {
        return Err(SkipReason {
            key: "skip.state",
            detail: marker.to_string(),
        });
    }
    if counts_dirty {
        return Err(SkipReason {
            key: "skip.dirty",
            detail: String::new(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::GitVersion;

    fn cli() -> GitCli {
        GitCli {
            path: PathBuf::from("/usr/bin/git"),
            version: GitVersion {
                major: 2,
                minor: 54,
                patch: 0,
            },
        }
    }

    #[test]
    fn stage_uses_inline_paths_when_few() {
        let cmd = stage(&cli(), Path::new("/r"), &[PathBuf::from("a.txt")]);
        assert_eq!(cmd.args, vec!["add", "--", ":(literal)a.txt"]);
        assert!(cmd.stdin_data.is_none());
    }

    #[test]
    fn stage_uses_pathspec_file_when_many() {
        let paths: Vec<PathBuf> = (0..60).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let cmd = stage(&cli(), Path::new("/r"), &paths);
        assert_eq!(
            cmd.args,
            vec!["add", "--pathspec-from-file=-", "--pathspec-file-nul"]
        );
        let data = cmd.stdin_data.unwrap();
        assert_eq!(data.matches('\0').count(), 60);
    }

    #[test]
    fn falls_back_to_inline_without_version_support() {
        let mut old = cli();
        old.version = GitVersion {
            major: 2,
            minor: 20,
            patch: 0,
        };
        let paths: Vec<PathBuf> = (0..60).map(|i| PathBuf::from(format!("f{i}"))).collect();
        let cmd = stage(&old, Path::new("/r"), &paths);
        assert_eq!(cmd.args.len(), 2 + 60);
    }

    #[test]
    fn commit_message_goes_via_stdin() {
        let cmd = commit(Path::new("/r"), "hello", false);
        assert_eq!(cmd.args, vec!["commit", "-F", "-"]);
        assert_eq!(cmd.stdin_data.as_deref(), Some("hello\n"));
    }

    #[test]
    fn amend_without_message_keeps_parent() {
        let cmd = commit(Path::new("/r"), "", true);
        assert_eq!(cmd.args, vec!["commit", "--amend", "--no-edit"]);
    }

    #[test]
    fn push_set_upstream() {
        let cmd = push(Path::new("/r"), Some("feature"));
        assert_eq!(
            cmd.args,
            vec!["push", "--set-upstream", "origin", "feature"]
        );
    }

    #[test]
    fn pull_precheck_skips_dirty_and_mid_state() {
        assert!(pull_precheck(false, None).is_ok());
        let dirty = pull_precheck(true, None).unwrap_err();
        assert_eq!(dirty.key, "skip.dirty");
        let mid = pull_precheck(false, Some("REBASE")).unwrap_err();
        assert_eq!(mid.key, "skip.state");
        assert_eq!(mid.detail, "REBASE");
    }
}
