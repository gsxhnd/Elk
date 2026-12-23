//! Built-in sample dataset for the screenshot binary and interaction tests.

use super::*;

impl Data {
    /// The built-in sample dataset, fully populated so every page renders
    /// without a git repository in sight.
    #[allow(
        dead_code,
        reason = "the screenshot binary and the tests use the sample dataset"
    )]
    pub fn sample() -> Self {
        let mut data = Data::empty();
        data.sample = true;
        data.git_version = "git 2.54.0".to_owned();
        data.last_refresh = Some(SystemTime::now());
        for (index, name) in mock::WORKSPACES.iter().enumerate() {
            let id = data.next_id;
            data.next_id += 1;
            data.workspaces.push(Workspace {
                id,
                name: (*name).to_owned(),
                icon: workspace_icon(index),
                color: CATEGORY_COLORS[index % CATEGORY_COLORS.len()],
                repos: mock::REPOS
                    .iter()
                    .filter(|repo| repo.workspace == *name)
                    .map(|repo| PathBuf::from(repo.path))
                    .collect(),
            });
        }
        for repo in mock::REPOS {
            let path = PathBuf::from(repo.path);
            data.snapshots.insert(path.clone(), sample_snapshot(repo));
            data.dirs.insert(
                path.clone(),
                repo.dirs.iter().map(|dir| (*dir).to_owned()).collect(),
            );
            if repo.pinned {
                data.pinned.insert(path.clone());
            }
            if matches!(repo.status, mock::Status::Missing) {
                data.scan_errors
                    .insert(path.clone(), "missing on disk".to_owned());
            }
            data.statuses.insert(path.clone(), sample_status());
            let history = sample_history();
            for commit in &history {
                let detail = sample_commit_detail(commit);
                let mut stats = Vec::new();
                for (index, change) in mock::CHANGES.iter().enumerate() {
                    let rel = if change.dir.is_empty() {
                        change.name.to_owned()
                    } else {
                        format!("{}{}", change.dir, change.name)
                    };
                    let Some(file) = detail
                        .files
                        .iter()
                        .find(|file| file.path == Path::new(&rel))
                    else {
                        continue;
                    };
                    stats.push((
                        PathBuf::from(&rel),
                        SAMPLE_ADDS[index % SAMPLE_ADDS.len()],
                        SAMPLE_DELS[index % SAMPLE_DELS.len()],
                    ));
                    let mut diff = sample_diff();
                    diff.binary = file.binary;
                    data.commit_diffs
                        .insert((path.clone(), commit.oid.clone(), rel), diff);
                }
                data.commit_details
                    .insert((path.clone(), commit.oid.clone()), detail);
                data.commit_stats
                    .insert((path.clone(), commit.oid.clone()), stats);
                data.commit_branches.insert(
                    (path.clone(), commit.oid.clone()),
                    vec!["main".to_owned(), "origin/main".to_owned()],
                );
            }
            data.history.insert(path.clone(), history);
            data.refs.insert(path.clone(), sample_refs());
            for change in mock::CHANGES {
                let rel = if change.dir.is_empty() {
                    change.name.to_owned()
                } else {
                    format!("{}{}", change.dir, change.name)
                };
                let side = if change.staged {
                    Side::Staged
                } else if change.kind == mock::ChangeKind::Untracked {
                    Side::Untracked
                } else {
                    Side::Unstaged
                };
                data.diffs.insert((path.clone(), rel, side), sample_diff());
            }
        }
        data.tasks = vec![sample_task(1), sample_task(2)];
        data
    }
}

// ---- sample dataset, shaped like real engine data ----

#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
fn sample_snapshot(repo: &mock::Repo) -> RepoSnapshot {
    let head = match repo.branch {
        mock::Branch::Named(name) => HeadState::Branch {
            name: name.to_owned(),
            upstream: Some(format!("origin/{name}")),
        },
        mock::Branch::Detached(oid) => HeadState::Detached(oid.to_owned()),
    };
    let state = match repo.status {
        mock::Status::Merging => RepoState::Merge,
        mock::Status::Rebasing => RepoState::Rebase,
        mock::Status::CherryPicking => RepoState::CherryPick,
        mock::Status::Bisecting => RepoState::Bisect,
        _ => RepoState::Clean,
    };
    let worktrees = match repo.status {
        mock::Status::Worktrees(n) => n,
        _ => 1,
    };
    RepoSnapshot {
        head,
        state,
        counts: ChangeCounts {
            staged: repo.staged.into(),
            unstaged: repo.unstaged.into(),
            untracked: repo.untracked.into(),
            conflicted: repo.conflicts.into(),
        },
        ahead: repo.ahead.map(Into::into),
        behind: repo.behind.map(Into::into),
        last_commit: Some(CommitSummary {
            oid: "0000000000000000000000000000000000000000".to_owned(),
            summary: repo.commit.summary.to_owned(),
            author: repo.commit.author.to_owned(),
            time: SystemTime::now() - Duration::from_secs(60 * 60 * 2),
        }),
        worktrees,
        remotes: vec!["origin".to_owned()],
        last_fetched: None,
        flags: Default::default(),
        scanned_at: SystemTime::now(),
        scan_ms: 1,
    }
}

#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
fn sample_status() -> RepoStatus {
    let mut status = RepoStatus::default();
    for change in mock::CHANGES {
        let path = if change.dir.is_empty() {
            PathBuf::from(change.name)
        } else {
            PathBuf::from(format!("{}{}", change.dir, change.name))
        };
        let file = FileChange {
            path,
            old_path: (change.kind == mock::ChangeKind::Renamed)
                .then(|| PathBuf::from("src/theme.rs")),
            status: match change.kind {
                mock::ChangeKind::Added => ChangeKind::Added,
                mock::ChangeKind::Modified => ChangeKind::Modified,
                mock::ChangeKind::Deleted => ChangeKind::Deleted,
                mock::ChangeKind::Renamed => ChangeKind::Renamed,
                mock::ChangeKind::Untracked => ChangeKind::Untracked,
                mock::ChangeKind::Conflicted => ChangeKind::Conflicted,
            },
            binary: change.binary,
        };
        if change.kind == mock::ChangeKind::Conflicted {
            status.conflicted.push(file.path);
        } else if change.staged {
            status.staged.push(file);
        } else if change.kind == mock::ChangeKind::Untracked {
            status.untracked.push(file);
        } else {
            status.unstaged.push(file);
        }
    }
    status
}

/// The sample diff, rebuilt as a unified patch so the diff panel's parser
/// renders it the same way it renders a real one.
#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
fn sample_diff() -> read::FileDiff {
    let mut text = String::from(
        "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n",
    );
    for line in mock::DIFF {
        match line.kind {
            mock::DiffKind::Hunk => text.push_str(line.text),
            mock::DiffKind::Context => {
                text.push(' ');
                text.push_str(line.text);
            }
            mock::DiffKind::Added => {
                text.push('+');
                text.push_str(line.text);
            }
            mock::DiffKind::Removed => {
                text.push('-');
                text.push_str(line.text);
            }
        }
        text.push('\n');
    }
    read::FileDiff {
        text,
        additions: mock::DIFF_STAT.0.into(),
        deletions: mock::DIFF_STAT.1.into(),
        binary: false,
        too_large: false,
    }
}

#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
fn sample_history() -> Vec<CommitEntry> {
    mock::COMMITS
        .iter()
        .enumerate()
        .map(|(index, commit)| CommitEntry {
            oid: commit.oid.to_owned(),
            summary: commit.summary.to_owned(),
            author: commit.author.to_owned(),
            time: SystemTime::now() - Duration::from_secs(3600 * (2 + 3 * index as u64)),
            parents: commit.parents.iter().map(|p| (*p).to_owned()).collect(),
            refs: commit.refs.iter().map(|r| (*r).to_owned()).collect(),
        })
        .collect()
}

#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
/// Per-file additions / deletions of the sample commits, echoing the shape of
/// a real change set (some files only added, some heavily rewritten).
const SAMPLE_ADDS: [usize; 9] = [30, 145, 31, 9, 2, 6, 140, 18, 13];
const SAMPLE_DELS: [usize; 9] = [0, 0, 6, 0, 1, 0, 16, 156, 71];

/// The detail of one sample commit: its message and the sample file list.
fn sample_commit_detail(commit: &CommitEntry) -> CommitDetail {
    let status = sample_status();
    CommitDetail {
        oid: commit.oid.clone(),
        summary: commit.summary.clone(),
        message: commit.summary.clone(),
        author: format!("{} <{}@demo>", commit.author, commit.author.to_lowercase()),
        committer: format!("{} <{}@demo>", commit.author, commit.author.to_lowercase()),
        time: commit.time,
        parents: commit.parents.clone(),
        files: status
            .staged
            .into_iter()
            .chain(status.unstaged)
            .chain(status.untracked.into_iter().map(|mut file| {
                file.status = ChangeKind::Added;
                file
            }))
            .collect(),
    }
}

fn sample_refs() -> RefSnapshot {
    let mut snapshot = RefSnapshot::default();
    for (name, is_head) in [("feature/polish-ui", true), ("main", false)] {
        snapshot.local_branches.push(elk_core::model::BranchInfo {
            name: name.to_owned(),
            upstream: Some(format!("origin/{name}")),
            is_head,
            oid: "a41f9c2000000000000000000000000000000000".to_owned(),
            summary: "Restyle the dashboard table".to_owned(),
            is_remote: false,
        });
    }
    snapshot.remote_branches.push(elk_core::model::BranchInfo {
        name: "origin/main".to_owned(),
        upstream: None,
        is_head: false,
        oid: "5f1d8e3000000000000000000000000000000000".to_owned(),
        summary: "Tighten the session cookie flags".to_owned(),
        is_remote: true,
    });
    snapshot.tags.push(TagInfo {
        name: "v0.4.0".to_owned(),
        target: "2d7b5f0000000000000000000000000000000000".to_owned(),
        annotated: true,
        message: Some("Bump the renderer to 0.4".to_owned()),
    });
    snapshot.remotes.push(elk_core::model::RemoteInfo {
        name: "origin".to_owned(),
        url: Some("git@example.com:demo/elk-ui.git".to_owned()),
        push_url: None,
    });
    snapshot.stashes.push(elk_core::model::StashInfo {
        index: 0,
        message: "WIP on feature/polish-ui".to_owned(),
        oid: "0e8a3b7000000000000000000000000000000000".to_owned(),
    });
    snapshot
}

#[allow(
    dead_code,
    reason = "the screenshot binary and the tests build the sample dataset"
)]
fn sample_task(id: u64) -> Task {
    let (kind, total, done) = if id == 1 {
        (TaskKind::Fetch, 12, 12)
    } else {
        (TaskKind::Pull, 3, 2)
    };
    let subtasks = (0..total)
        .map(|index| SubTask {
            repo: PathBuf::from(format!("~/demo/repo-{index}")),
            state: if index < done {
                TaskState::Success
            } else {
                TaskState::Running
            },
            log: Vec::new(),
            steps: Vec::new(),
        })
        .collect();
    Task {
        id,
        kind,
        subtasks,
        started_at: Some(SystemTime::now() - Duration::from_secs(4)),
        finished_at: (id == 1).then(SystemTime::now),
    }
}
