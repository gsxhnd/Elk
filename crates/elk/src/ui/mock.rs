//! Sample data for the shell.
//!
//! The screenshot binary and the interaction tests render this fixed sample of
//! the shape real repository data has; [`crate::data::Data::sample`] converts it
//! into the same structures the scan pool returns.

/// A repository on the dashboard.
pub struct Repo {
    pub name: &'static str,
    pub path: &'static str,
    /// The directories of the repository, as the sidebar tree lists them.
    pub dirs: &'static [&'static str],
    pub workspace: &'static str,
    /// Pinned to the top of the dashboard.
    pub pinned: bool,
    pub branch: Branch,
    /// Staged, unstaged, untracked and conflicted file counts.
    pub staged: u8,
    pub unstaged: u8,
    pub untracked: u8,
    pub conflicts: u8,
    /// Commits ahead of and behind the upstream; `None` when there is no upstream.
    pub ahead: Option<u8>,
    pub behind: Option<u8>,
    pub commit: Commit,
    pub status: Status,
}

/// The checked-out branch.
pub enum Branch {
    Named(&'static str),
    /// A detached HEAD, at this short object id.
    Detached(&'static str),
}

/// The last commit of a repository.
pub struct Commit {
    pub when: &'static str,
    pub summary: &'static str,
    pub author: &'static str,
}

/// What the repository is doing besides holding commits.
pub enum Status {
    Clean,
    Merging,
    Rebasing,
    CherryPicking,
    Bisecting,
    /// Linked worktrees, on top of the main one.
    Worktrees(u8),
    /// The path no longer exists.
    Missing,
}

/// The repositories of the dashboard.
pub const REPOS: &[Repo] = &[
    Repo {
        name: "api-gateway",
        path: "~/demo/api-gateway",
        dirs: &["src", "crates", "docs", "scripts"],
        workspace: "公司",
        pinned: false,
        branch: Branch::Named("feature/payments"),
        staged: 1,
        unstaged: 1,
        untracked: 1,
        conflicts: 1,
        ahead: Some(2),
        behind: Some(0),
        commit: Commit {
            when: "2 小时前",
            summary: "Polish api-gateway retry policy",
            author: "Lin",
        },
        status: Status::Merging,
    },
    Repo {
        name: "dotfiles",
        path: "~/demo/dotfiles",
        dirs: &["zsh", "nvim", "git"],
        workspace: "个人",
        pinned: false,
        branch: Branch::Named("main"),
        staged: 0,
        unstaged: 0,
        untracked: 0,
        conflicts: 0,
        ahead: Some(0),
        behind: Some(0),
        commit: Commit {
            when: "昨天",
            summary: "Switch prompt to starship",
            author: "Lin",
        },
        status: Status::Clean,
    },
    Repo {
        name: "elk-ui",
        path: "~/demo/elk-ui",
        dirs: &["src", "docs", "assets"],
        workspace: "个人",
        pinned: true,
        branch: Branch::Named("feature/polish-ui"),
        staged: 1,
        unstaged: 2,
        untracked: 1,
        conflicts: 0,
        ahead: Some(2),
        behind: Some(0),
        commit: Commit {
            when: "3 小时前",
            summary: "Restyle the dashboard table",
            author: "Lin",
        },
        status: Status::Worktrees(2),
    },
    Repo {
        name: "gpui",
        path: "~/demo/gpui",
        dirs: &["src", "crates", "examples"],
        workspace: "公司",
        pinned: false,
        branch: Branch::Detached("4f2a9c1"),
        staged: 1,
        unstaged: 1,
        untracked: 1,
        conflicts: 0,
        ahead: None,
        behind: None,
        commit: Commit {
            when: "5 小时前",
            summary: "Pin the vendored renderer",
            author: "Chen",
        },
        status: Status::Clean,
    },
    Repo {
        name: "mobile-app",
        path: "~/demo/mobile-app",
        dirs: &["app", "ios", "android"],
        workspace: "公司",
        pinned: false,
        branch: Branch::Named("main"),
        staged: 0,
        unstaged: 1,
        untracked: 0,
        conflicts: 0,
        ahead: Some(0),
        behind: Some(5),
        commit: Commit {
            when: "2 小时前",
            summary: "Bump the crash reporter",
            author: "Zhao",
        },
        status: Status::CherryPicking,
    },
    Repo {
        name: "notes",
        path: "~/demo/notes",
        dirs: &["docs", "assets"],
        workspace: "个人",
        pinned: false,
        branch: Branch::Named("feature/polish-ui"),
        staged: 1,
        unstaged: 2,
        untracked: 1,
        conflicts: 0,
        ahead: Some(0),
        behind: Some(0),
        commit: Commit {
            when: "2 小时前",
            summary: "Add the release checklist",
            author: "Lin",
        },
        status: Status::Clean,
    },
    Repo {
        name: "ripgrep",
        path: "~/demo/ripgrep",
        dirs: &["crates", "tests", "benchsuite"],
        workspace: "个人",
        pinned: false,
        branch: Branch::Detached("9c0e7b3"),
        staged: 1,
        unstaged: 1,
        untracked: 1,
        conflicts: 0,
        ahead: None,
        behind: None,
        commit: Commit {
            when: "3 天前",
            summary: "Vendor the regex crate",
            author: "Chen",
        },
        status: Status::Bisecting,
    },
    Repo {
        name: "web-console",
        path: "~/demo/web-console",
        dirs: &["src", "public", "tests"],
        workspace: "公司",
        pinned: false,
        branch: Branch::Named("main"),
        staged: 0,
        unstaged: 1,
        untracked: 0,
        conflicts: 0,
        ahead: Some(0),
        behind: Some(5),
        commit: Commit {
            when: "2 小时前",
            summary: "Tighten the session cookie flags",
            author: "Zhao",
        },
        status: Status::Rebasing,
    },
    Repo {
        name: "legacy-tools",
        path: "~/demo/legacy-tools",
        dirs: &["bin", "scripts"],
        workspace: "公司",
        pinned: false,
        branch: Branch::Named("master"),
        staged: 0,
        unstaged: 0,
        untracked: 0,
        conflicts: 0,
        ahead: None,
        behind: None,
        commit: Commit {
            when: "3 周前",
            summary: "Archive the build scripts",
            author: "Zhao",
        },
        status: Status::Missing,
    },
];

/// How a file differs from HEAD.
#[derive(Clone, Copy, PartialEq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

/// A changed file of the repository view.
pub struct Change {
    pub kind: ChangeKind,
    pub dir: &'static str,
    pub name: &'static str,
    /// Whether the file is staged.
    pub staged: bool,
    pub binary: bool,
}

/// The changed files of the repository view, staged first.
pub const CHANGES: &[Change] = &[
    Change {
        kind: ChangeKind::Modified,
        dir: "src/",
        name: "main.rs",
        staged: true,
        binary: false,
    },
    Change {
        kind: ChangeKind::Added,
        dir: "src/",
        name: "theme.rs",
        staged: true,
        binary: false,
    },
    Change {
        kind: ChangeKind::Modified,
        dir: "",
        name: "Cargo.toml",
        staged: true,
        binary: false,
    },
    Change {
        kind: ChangeKind::Modified,
        dir: "",
        name: "README.md",
        staged: false,
        binary: false,
    },
    Change {
        kind: ChangeKind::Deleted,
        dir: "docs/",
        name: "old-plan.md",
        staged: false,
        binary: false,
    },
    Change {
        kind: ChangeKind::Renamed,
        dir: "src/",
        name: "theme_v2.rs",
        staged: false,
        binary: false,
    },
    Change {
        kind: ChangeKind::Modified,
        dir: "assets/",
        name: "logo.png",
        staged: false,
        binary: true,
    },
    Change {
        kind: ChangeKind::Conflicted,
        dir: "src/",
        name: "config.yaml",
        staged: false,
        binary: false,
    },
    Change {
        kind: ChangeKind::Untracked,
        dir: "",
        name: "notes.txt",
        staged: false,
        binary: false,
    },
];

/// Lines added and removed in the file the diff panel shows.
pub const DIFF_STAT: (u8, u8) = (12, 3);

/// A line of a diff.
pub struct DiffLine {
    pub kind: DiffKind,
    pub old: Option<u16>,
    pub new: Option<u16>,
    pub text: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
pub enum DiffKind {
    Hunk,
    Context,
    Added,
    Removed,
}

/// The diff shown in the repository view.
pub const DIFF: &[DiffLine] = &[
    DiffLine {
        kind: DiffKind::Hunk,
        old: None,
        new: None,
        text: "@@ -10,7 +10,9 @@ fn main() {",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(10),
        new: Some(10),
        text: "fn main() -> Result<()> {",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(11),
        new: Some(11),
        text: "    let store = ConfigStore::default_store();",
    },
    DiffLine {
        kind: DiffKind::Removed,
        old: Some(12),
        new: None,
        text: "    let config = store.load_config()?;",
    },
    DiffLine {
        kind: DiffKind::Added,
        old: None,
        new: Some(12),
        text: "    let config = store.load_config().unwrap_or_default();",
    },
    DiffLine {
        kind: DiffKind::Added,
        old: None,
        new: Some(13),
        text: "    logging::init(&store.logs_dir())?;",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(13),
        new: Some(14),
        text: "",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(14),
        new: Some(15),
        text: "    let options = Options::new(\"Elk\")",
    },
    DiffLine {
        kind: DiffKind::Removed,
        old: Some(15),
        new: None,
        text: "        .size(1100, 720);",
    },
    DiffLine {
        kind: DiffKind::Added,
        old: None,
        new: Some(16),
        text: "        .size(1100, 720)",
    },
    DiffLine {
        kind: DiffKind::Added,
        old: None,
        new: Some(17),
        text: "        .themes(theme::light(), theme::dark());",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(16),
        new: Some(18),
        text: "",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(17),
        new: Some(19),
        text: "    cpui::run(options, ElkApp::new(store, config))?;",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(18),
        new: Some(20),
        text: "    Ok(())",
    },
    DiffLine {
        kind: DiffKind::Context,
        old: Some(19),
        new: Some(21),
        text: "}",
    },
];

/// The workspaces of [`REPOS`], in the order the sidebar lists them.
pub const WORKSPACES: &[&str] = &["个人", "公司"];

/// A commit of the history, with the parents the graph draws its lanes from.
pub struct GraphCommit {
    pub oid: &'static str,
    /// The parents, nearest first; empty for the root commit.
    pub parents: &'static [&'static str],
    pub summary: &'static str,
    pub author: &'static str,
    pub when: &'static str,
    /// The branches and tags pointing at the commit.
    pub refs: &'static [&'static str],
}

/// The history of the repository view, newest first.
pub const COMMITS: &[GraphCommit] = &[
    GraphCommit {
        oid: "a41f9c2",
        parents: &["7d3e0b1"],
        summary: "Restyle the dashboard table",
        author: "Lin",
        when: "3 小时前",
        refs: &["HEAD", "feature/polish-ui"],
    },
    GraphCommit {
        oid: "7d3e0b1",
        parents: &["c92b4a7", "5f1d8e3"],
        summary: "Merge branch 'main' into feature/polish-ui",
        author: "Lin",
        when: "5 小时前",
        refs: &[],
    },
    GraphCommit {
        oid: "5f1d8e3",
        parents: &["e0a7c45"],
        summary: "Tighten the session cookie flags",
        author: "Zhao",
        when: "昨天",
        refs: &["origin/main"],
    },
    GraphCommit {
        oid: "c92b4a7",
        parents: &["e0a7c45"],
        summary: "Move the settings into a window of its own",
        author: "Lin",
        when: "昨天",
        refs: &[],
    },
    GraphCommit {
        oid: "e0a7c45",
        parents: &["3b6f2d9"],
        summary: "Drop the logo from the title bar",
        author: "Chen",
        when: "2 天前",
        refs: &["main"],
    },
    GraphCommit {
        oid: "3b6f2d9",
        parents: &["9a4c1e8", "2d7b5f0"],
        summary: "Merge branch 'release/0.4' into main",
        author: "Chen",
        when: "3 天前",
        refs: &[],
    },
    GraphCommit {
        oid: "2d7b5f0",
        parents: &["8f3a6c1"],
        summary: "Bump the renderer to 0.4",
        author: "Zhao",
        when: "3 天前",
        refs: &["tag v0.4.0"],
    },
    GraphCommit {
        oid: "9a4c1e8",
        parents: &["8f3a6c1"],
        summary: "Keep the sidebar state between launches",
        author: "Lin",
        when: "4 天前",
        refs: &[],
    },
    GraphCommit {
        oid: "8f3a6c1",
        parents: &["1c5e9a4"],
        summary: "Read the repository list from the scan cache",
        author: "Lin",
        when: "上周",
        refs: &[],
    },
    GraphCommit {
        oid: "1c5e9a4",
        parents: &["6b0d4f2"],
        summary: "Show the changed files of a repository",
        author: "Chen",
        when: "上周",
        refs: &[],
    },
    GraphCommit {
        oid: "6b0d4f2",
        parents: &["0e8a3b7", "4d2c9e1"],
        summary: "Merge branch 'feature/watch' into main",
        author: "Chen",
        when: "2 周前",
        refs: &[],
    },
    GraphCommit {
        oid: "4d2c9e1",
        parents: &["5a7f1c3"],
        summary: "Watch the working tree for changes",
        author: "Zhao",
        when: "2 周前",
        refs: &[],
    },
    GraphCommit {
        oid: "0e8a3b7",
        parents: &["5a7f1c3"],
        summary: "Add the task queue",
        author: "Lin",
        when: "3 周前",
        refs: &[],
    },
    GraphCommit {
        oid: "5a7f1c3",
        parents: &[],
        summary: "First commit",
        author: "Lin",
        when: "1 个月前",
        refs: &[],
    },
];
