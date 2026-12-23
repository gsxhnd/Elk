//! Pure data structures. No I/O, no git, no UI.
//!
//! All snapshot structures are `Clone + PartialEq` so views can skip redraws
//! when nothing changed (see docs/plan/02-architecture.md).

use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// Where HEAD points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeadState {
    /// Empty repository: no commit yet (unborn branch).
    Unborn,
    /// Detached HEAD at the given commit oid (hex).
    Detached(String),
    /// On a branch; `upstream` is the remote tracking branch name, if set.
    Branch {
        name: String,
        upstream: Option<String>,
    },
}

impl HeadState {
    /// Short label for compact display: branch name, short oid, or empty.
    pub fn label(&self) -> String {
        match self {
            HeadState::Unborn => "(no commits)".to_string(),
            HeadState::Detached(oid) => oid.chars().take(7).collect(),
            HeadState::Branch { name, .. } => name.clone(),
        }
    }
}

/// In-progress repository state (merge / rebase / ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepoState {
    Clean,
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
    ApplyMailbox,
}

impl RepoState {
    /// Stable marker shown in the dashboard status column (MERGE, REBASE, ...).
    pub fn marker(&self) -> Option<&'static str> {
        match self {
            RepoState::Clean => None,
            RepoState::Merge => Some("MERGE"),
            RepoState::Rebase => Some("REBASE"),
            RepoState::CherryPick => Some("CHERRY-PICK"),
            RepoState::Revert => Some("REVERT"),
            RepoState::Bisect => Some("BISECT"),
            RepoState::ApplyMailbox => Some("AM"),
        }
    }
}

/// Per-repo change counters for the dashboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeCounts {
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub conflicted: usize,
}

impl ChangeCounts {
    pub fn total(&self) -> usize {
        self.staged + self.unstaged + self.untracked + self.conflicted
    }

    pub fn is_dirty(&self) -> bool {
        self.total() > 0
    }
}

/// Summary of the commit HEAD points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSummary {
    pub oid: String,
    pub summary: String,
    pub author: String,
    pub time: SystemTime,
}

/// Repository capability / shape flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFlags {
    pub bare: bool,
    pub shallow: bool,
    pub linked_worktree: bool,
    pub has_submodules: bool,
    pub lfs: bool,
}

/// Cheap dashboard-level snapshot (light scan).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoSnapshot {
    pub head: HeadState,
    pub state: RepoState,
    pub counts: ChangeCounts,
    /// Commits ahead of upstream; `None` when there is no upstream.
    pub ahead: Option<usize>,
    /// Commits behind upstream; `None` when there is no upstream.
    pub behind: Option<usize>,
    pub last_commit: Option<CommitSummary>,
    /// Number of worktrees including the main one.
    pub worktrees: u8,
    pub remotes: Vec<String>,
    pub last_fetched: Option<SystemTime>,
    pub flags: RepoFlags,
    pub scanned_at: SystemTime,
    pub scan_ms: u32,
}

impl RepoSnapshot {
    /// Placeholder shown before the first real scan finishes.
    pub fn placeholder() -> Self {
        RepoSnapshot {
            head: HeadState::Unborn,
            state: RepoState::Clean,
            counts: ChangeCounts::default(),
            ahead: None,
            behind: None,
            last_commit: None,
            worktrees: 1,
            remotes: Vec::new(),
            last_fetched: None,
            flags: RepoFlags::default(),
            scanned_at: SystemTime::UNIX_EPOCH,
            scan_ms: 0,
        }
    }
}

/// What happened to a file in the index or worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Typechange,
    Conflicted,
    Untracked,
}

impl ChangeKind {
    /// Status letter shown in file lists (A/M/D/R/C/T/U).
    pub fn letter(&self) -> char {
        match self {
            ChangeKind::Added => 'A',
            ChangeKind::Modified => 'M',
            ChangeKind::Deleted => 'D',
            ChangeKind::Renamed => 'R',
            ChangeKind::Copied => 'C',
            ChangeKind::Typechange => 'T',
            ChangeKind::Conflicted => 'U',
            ChangeKind::Untracked => '?',
        }
    }
}

/// One commit row in the history graph (docs/plan/03 "阶段 4：提交图谱").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitEntry {
    pub oid: String,
    pub summary: String,
    pub author: String,
    pub time: SystemTime,
    /// Parent oids (first parent first).
    pub parents: Vec<String>,
    /// Decorations: branch / tag names pointing at this commit.
    pub refs: Vec<String>,
}

/// Commit detail for the side pane (docs/plan/04: 提交详情).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitDetail {
    pub oid: String,
    pub summary: String,
    pub message: String,
    pub author: String,
    pub committer: String,
    pub time: SystemTime,
    pub parents: Vec<String>,
    pub files: Vec<FileChange>,
}

/// A local or remote branch (docs/plan/04: 分支管理).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    pub name: String,
    pub upstream: Option<String>,
    pub is_head: bool,
    pub oid: String,
    /// Tip commit summary.
    pub summary: String,
    /// True for remote-tracking branches.
    pub is_remote: bool,
}

/// A tag (lightweight or annotated).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagInfo {
    pub name: String,
    pub target: String,
    pub annotated: bool,
    pub message: Option<String>,
}

/// A configured remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfo {
    pub name: String,
    pub url: Option<String>,
    pub push_url: Option<String>,
}

/// One stash entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashInfo {
    pub index: usize,
    pub message: String,
    pub oid: String,
}

/// Everything the references view needs (docs/plan/04: 分支/标签/远端/贮藏).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RefSnapshot {
    pub local_branches: Vec<BranchInfo>,
    pub remote_branches: Vec<BranchInfo>,
    pub tags: Vec<TagInfo>,
    pub remotes: Vec<RemoteInfo>,
    pub stashes: Vec<StashInfo>,
}
/// One file with an in-progress conflict (docs/plan/05 冲突解决视图).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFile {
    pub path: PathBuf,
    /// Stage 1 blob (merge base), when present.
    pub base: Option<Vec<u8>>,
    /// Stage 2 blob ("ours").
    pub ours: Option<Vec<u8>>,
    /// Stage 3 blob ("theirs").
    pub theirs: Option<Vec<u8>>,
}

/// One parsed conflict block from worktree markers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictBlock {
    pub ours_label: String,
    pub theirs_label: String,
    pub ours: Vec<String>,
    pub base: Vec<String>,
    pub theirs: Vec<String>,
}

/// Comparison between two refs (docs/plan/04 分支比较).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareInfo {
    pub base: String,
    pub head: String,
    /// Commits on `head` that `base` lacks.
    pub ahead: usize,
    /// Commits on `base` that `head` lacks.
    pub behind: usize,
    pub files: Vec<FileChange>,
}

/// One diff hunk (docs/plan/05 hunk 级暂存).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// The `@@ -a,b +c,d @@` header line.
    pub header: String,
    /// Body lines including their `+` / `-` / ` ` prefix.
    pub lines: Vec<String>,
}

impl DiffHunk {
    /// Patch text for this hunk (header + body).
    pub fn text(&self) -> String {
        let mut out = self.header.clone();
        out.push('\n');
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

/// File header + hunks of one file's patch, ready for partial application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HunkSet {
    /// `diff --git` / `---` / `+++` header lines.
    pub file_header: String,
    pub hunks: Vec<DiffHunk>,
}

impl HunkSet {
    /// Full patch text (all hunks).
    pub fn full_text(&self) -> String {
        self.patch_of(self.hunks.iter())
    }

    /// Patch text containing only the selected hunks.
    pub fn patch_of<'a>(&self, hunks: impl IntoIterator<Item = &'a DiffHunk>) -> String {
        let mut out = self.file_header.clone();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        for hunk in hunks {
            out.push_str(&hunk.text());
        }
        out
    }
}

/// One worktree (docs/plan/05 worktree 管理).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub branch: Option<String>,
    pub head: String,
}

/// One submodule (docs/plan/05 子模块状态与更新).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmoduleInfo {
    pub name: String,
    pub path: PathBuf,
    pub url: Option<String>,
    /// ok | uninitialized | modified | conflicted
    pub status: String,
}
/// One changed file (full scan / detail view).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: PathBuf,
    /// Previous path for renames / copies.
    pub old_path: Option<PathBuf>,
    pub status: ChangeKind,
    pub binary: bool,
}

/// Detail-view status: three file lists plus conflicts (docs/plan/03).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStatus {
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub untracked: Vec<FileChange>,
    pub conflicted: Vec<PathBuf>,
}

impl RepoStatus {
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty()
            && self.unstaged.is_empty()
            && self.untracked.is_empty()
            && self.conflicted.is_empty()
    }
}

/// A workspace groups repositories in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub repos: Vec<PathBuf>,
    /// Persisted category icon name; empty keeps the default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Persisted category color as `#RRGGBB`; empty keeps the default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

/// Kind of write operation run through the git CLI. The same kind can be
/// applied to many repositories (batch) or just one (detail view).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskKind {
    Fetch,
    Pull,
    Push {
        set_upstream: bool,
    },
    PushCommit {
        reference: String,
        oid: String,
    },
    /// Stage the given paths (empty = stage everything).
    Stage {
        paths: Vec<PathBuf>,
    },
    Unstage {
        paths: Vec<PathBuf>,
    },
    /// Discard worktree changes (tracked) and remove untracked files.
    Discard {
        tracked: Vec<PathBuf>,
        untracked: Vec<PathBuf>,
    },
    Commit {
        message: String,
        amend: bool,
        /// Push right after a successful commit (one subtask, ordered).
        push: bool,
        #[serde(default)]
        signoff: bool,
        #[serde(default)]
        branch: Option<String>,
    },
    /// Checkout `name`; when `create_from` is set, create it from that start
    /// point (empty = HEAD) if it does not exist yet (batch "same branch
    /// everywhere", docs/plan/04 跨仓库批处理).
    SwitchBranch {
        name: String,
        create_from: Option<String>,
    },
    /// Create `name` from `start` (empty = HEAD) and check it out. Fails when
    /// the branch already exists.
    CreateBranch {
        name: String,
        start: String,
    },
    RenameBranch {
        old: String,
        new: String,
    },
    DeleteBranch {
        name: String,
        force: bool,
    },
    Merge {
        branch: String,
    },
    Rebase {
        upstream: String,
    },
    SetUpstream {
        branch: String,
        upstream: String,
    },
    CreateTag {
        name: String,
        message: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    DeleteTag {
        name: String,
    },
    StashPush {
        message: Option<String>,
    },
    StashPop {
        index: usize,
    },
    StashDrop {
        index: usize,
    },
    RemoteAdd {
        name: String,
        url: String,
    },
    RemoteRemove {
        name: String,
    },
    /// `git checkout --ours` + `git add` for the given conflict files.
    ResolveOurs {
        paths: Vec<PathBuf>,
    },
    /// `git checkout --theirs` + `git add` for the given conflict files.
    ResolveTheirs {
        paths: Vec<PathBuf>,
    },
    /// `git add` conflict files without choosing a side (manual resolution).
    MarkResolved {
        paths: Vec<PathBuf>,
    },
    /// `git merge|rebase|cherry-pick|revert --continue` depending on state.
    ConflictContinue,
    /// `... --abort` depending on state.
    ConflictAbort,
    /// `git rebase --skip` (only meaningful mid-rebase).
    ConflictSkip,
    /// Apply selected hunks to the index via `git apply --cached [-R]`.
    StageHunks {
        patch: String,
        reverse: bool,
    },
    WorktreeAdd {
        path: PathBuf,
        branch: Option<String>,
    },
    WorktreeRemove {
        path: PathBuf,
    },
    WorktreePrune,
    SubmoduleUpdate,
    CherryPick {
        oid: String,
    },
    Revert {
        oid: String,
    },
    /// Clone `url` into `dest`. The subtask path is `dest`.
    Clone {
        url: String,
        dest: PathBuf,
    },
    /// `git init` in the subtask path.
    InitRepo,
    Reset {
        oid: String,
        /// `soft` | `mixed` | `hard`
        mode: String,
    },
}

impl TaskKind {
    /// Stable key for i18n lookup.
    pub fn key(&self) -> &'static str {
        match self {
            TaskKind::Fetch => "task.fetch",
            TaskKind::Pull => "task.pull",
            TaskKind::Push { .. } | TaskKind::PushCommit { .. } => "task.push",
            TaskKind::Stage { .. } => "task.stage",
            TaskKind::Unstage { .. } => "task.unstage",
            TaskKind::Discard { .. } => "task.discard",
            TaskKind::Commit { .. } => "task.commit",
            TaskKind::SwitchBranch { .. } => "task.switch_branch",
            TaskKind::CreateBranch { .. } => "task.create_branch",
            TaskKind::RenameBranch { .. } => "task.rename_branch",
            TaskKind::DeleteBranch { .. } => "task.delete_branch",
            TaskKind::Merge { .. } => "task.merge",
            TaskKind::Rebase { .. } => "task.rebase",
            TaskKind::SetUpstream { .. } => "task.set_upstream",
            TaskKind::CreateTag { .. } => "task.create_tag",
            TaskKind::DeleteTag { .. } => "task.delete_tag",
            TaskKind::StashPush { .. } => "task.stash_push",
            TaskKind::StashPop { .. } => "task.stash_pop",
            TaskKind::StashDrop { .. } => "task.stash_drop",
            TaskKind::RemoteAdd { .. } => "task.remote_add",
            TaskKind::RemoteRemove { .. } => "task.remote_remove",
            TaskKind::ResolveOurs { .. } => "task.resolve_ours",
            TaskKind::ResolveTheirs { .. } => "task.resolve_theirs",
            TaskKind::MarkResolved { .. } => "task.mark_resolved",
            TaskKind::ConflictContinue => "task.conflict_continue",
            TaskKind::ConflictAbort => "task.conflict_abort",
            TaskKind::ConflictSkip => "task.conflict_skip",
            TaskKind::StageHunks { .. } => "task.stage_hunks",
            TaskKind::WorktreeAdd { .. } => "task.worktree_add",
            TaskKind::WorktreeRemove { .. } => "task.worktree_remove",
            TaskKind::WorktreePrune => "task.worktree_prune",
            TaskKind::SubmoduleUpdate => "task.submodule_update",
            TaskKind::CherryPick { .. } => "task.cherry_pick",
            TaskKind::Revert { .. } => "task.revert",
            TaskKind::Clone { .. } => "task.clone",
            TaskKind::InitRepo => "task.init",
            TaskKind::Reset { .. } => "task.reset",
        }
    }
}

/// Lifecycle of one task / subtask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskState {
    Queued,
    Running,
    /// Cancel requested; the git process has not exited yet.
    Canceling,
    Success,
    Failed(String),
    /// Skipped by a pre-flight check, with the reason.
    Skipped(String),
    Canceled,
}

impl TaskState {
    pub fn is_finished(&self) -> bool {
        !matches!(
            self,
            TaskState::Queued | TaskState::Running | TaskState::Canceling
        )
    }
}

/// One independently retryable step of a composite operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStep {
    pub key: String,
    pub state: TaskState,
    pub detail: String,
}

/// One subtask: an operation on a single repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubTask {
    pub repo: PathBuf,
    pub state: TaskState,
    /// Captured command output lines for the expandable log view.
    pub log: Vec<String>,
    /// Steps of a composite operation (commit then push). Empty for simple tasks.
    #[serde(default)]
    pub steps: Vec<TaskStep>,
}

/// A (batch) task: one operation applied to a list of repositories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub kind: TaskKind,
    pub subtasks: Vec<SubTask>,
    pub started_at: Option<SystemTime>,
    pub finished_at: Option<SystemTime>,
}

impl Task {
    pub fn state(&self) -> TaskState {
        let mut failed = 0usize;
        let mut skipped = 0usize;
        let mut canceled = 0usize;
        let mut running = 0usize;
        let mut queued = 0usize;
        let mut canceling = 0usize;
        let mut success = 0usize;
        for sub in &self.subtasks {
            match &sub.state {
                TaskState::Queued => queued += 1,
                TaskState::Running => running += 1,
                TaskState::Canceling => canceling += 1,
                TaskState::Success => success += 1,
                TaskState::Failed(_) => failed += 1,
                TaskState::Skipped(_) => skipped += 1,
                TaskState::Canceled => canceled += 1,
            }
        }
        if running > 0 || canceling > 0 || queued > 0 {
            return if running > 0 || canceling > 0 {
                TaskState::Running
            } else {
                TaskState::Queued
            };
        }
        if canceled == self.subtasks.len() {
            return TaskState::Canceled;
        }
        if failed > 0 {
            return TaskState::Failed(format!("{failed} failed"));
        }
        if canceled > 0 && success + skipped < self.subtasks.len() {
            return TaskState::Canceled;
        }
        if canceled > 0 {
            return TaskState::Failed(format!("{canceled} canceled"));
        }
        if skipped == self.subtasks.len() {
            return TaskState::Skipped("all skipped".to_string());
        }
        TaskState::Success
    }

    pub fn counts(&self) -> TaskCounts {
        let mut counts = TaskCounts::default();
        for sub in &self.subtasks {
            match &sub.state {
                TaskState::Queued => counts.queued += 1,
                TaskState::Running | TaskState::Canceling => counts.running += 1,
                TaskState::Success => counts.success += 1,
                TaskState::Failed(_) => counts.failed += 1,
                TaskState::Skipped(_) => counts.skipped += 1,
                TaskState::Canceled => counts.canceled += 1,
            }
        }
        counts
    }
}

/// Aggregated subtask counts for the task panel summary line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TaskCounts {
    pub queued: usize,
    pub running: usize,
    pub success: usize,
    pub failed: usize,
    pub skipped: usize,
    pub canceled: usize,
}
