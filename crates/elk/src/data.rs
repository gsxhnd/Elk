//! Live data for the shell: the workspaces of `workspaces.toml`, the
//! repository snapshots the scan pool returns, the detail data the pages read
//! on demand, and the task queue behind every git operation.
//!
//! The engine runs on worker threads (see `elk_core::scan` / `elk_core::task`);
//! their events are bridged into [`Data::drain`], which the app calls after
//! every wake. [`Data::sample`] builds the same shape from the sample dataset
//! so the screenshot tool and the interaction tests render the shell without
//! touching the disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use cpui::{Color, IconName, Waker};
use elk_core::cli::{GitCli, GitCommand};
use elk_core::config::{ConfigStore, WorkspacesFile, expand_path, normalize_path};
use elk_core::error::CacheError;
use elk_core::model::{
    ChangeCounts, ChangeKind, CommitDetail, CommitEntry, CommitSummary, FileChange, HeadState,
    RefSnapshot, RepoSnapshot, RepoState, RepoStatus, SubTask, TagInfo, Task, TaskKind, TaskState,
    Workspace as CoreWorkspace,
};
use elk_core::scan::{ScanEvent, ScanLevel, Scanner};
use elk_core::task::{TaskEvent, TaskQueue};
use elk_core::{discover, read};

use crate::i18n::Lang;
use crate::ui::mock;

/// One file's change in a commit: its path, additions and deletions.
pub type FileStat = (PathBuf, usize, usize);

/// Where a diff comes from, matching the three file lists of [`RepoStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Staged,
    Unstaged,
    Untracked,
}

/// One workspace of the sidebar tree: a name, a look, and its repositories.
#[derive(Clone)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    pub icon: IconName,
    pub color: Color,
    pub repos: Vec<PathBuf>,
}

/// A message from the engine threads, forwarded into the UI thread.
enum Event {
    Scan(ScanEvent),
    Task(TaskEvent),
    Discovered {
        workspace: u64,
        repos: Vec<PathBuf>,
    },
    CommitBranches {
        repo: PathBuf,
        oid: String,
        branches: Vec<String>,
    },
}

/// Something the pages should surface as a toast.
pub enum Notice {
    /// This many repositories were added by a directory scan.
    AddedRepos(usize),
    /// The git engine could not start.
    EngineError(String),
}

impl Notice {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Notice::AddedRepos(n) => lang.text(
                format_args!("已添加 {n} 个仓库"),
                format_args!("{n} repositories added"),
            ),
            Notice::EngineError(err) => err.clone(),
        }
    }

    pub fn error(&self) -> bool {
        matches!(self, Notice::EngineError(_))
    }
}

/// Everything the shell renders, and the engine handles behind it.
pub struct Data {
    pub workspaces: Vec<Workspace>,
    pub snapshots: HashMap<PathBuf, RepoSnapshot>,
    pub scan_errors: HashMap<PathBuf, String>,
    pub statuses: HashMap<PathBuf, RepoStatus>,
    pub status_errors: HashMap<PathBuf, String>,
    pub history: HashMap<PathBuf, Vec<CommitEntry>>,
    pub refs: HashMap<PathBuf, RefSnapshot>,
    pub diffs: HashMap<(PathBuf, String, Side), read::FileDiff>,
    /// Commit details by (repo, oid), and their per-file diffs by
    /// (repo, oid, path), filled on demand for the history page.
    pub commit_details: HashMap<(PathBuf, String), CommitDetail>,
    pub commit_diffs: HashMap<(PathBuf, String, String), read::FileDiff>,
    /// Per-file additions / deletions and the branches containing a commit,
    /// by (repo, oid); the commit detail's file tree and meta rows.
    pub commit_stats: HashMap<(PathBuf, String), Vec<FileStat>>,
    pub commit_branches: HashMap<(PathBuf, String), Vec<String>>,
    /// Cached top-level directories, for the sidebar tree.
    pub dirs: HashMap<PathBuf, Vec<String>>,
    /// Repositories pinned to the top of the dashboard.
    pub pinned: HashSet<PathBuf>,
    /// Running and finished tasks, in submission order.
    pub tasks: Vec<Task>,
    pub notices: Vec<Notice>,
    pub last_refresh: Option<SystemTime>,
    pub git_version: String,
    /// Command templates from `config.toml` [external].
    pub editor: String,
    pub terminal: String,
    /// True when this is the built-in sample dataset (no engine, no disk).
    pub sample: bool,
    store: Option<ConfigStore>,
    scanner: Option<Scanner>,
    queue: Option<TaskQueue>,
    events: Arc<Mutex<Vec<Event>>>,
    waker: Option<Waker>,
    /// The running branch reachability lookup and whether its refs are still current.
    branch_lookup: Option<(PathBuf, bool)>,
    next_id: u64,
    full_scanned: HashSet<PathBuf>,
}

const CATEGORY_COLORS: [Color; 8] = [
    Color::hex(0x2563eb),
    Color::hex(0x7c3aed),
    Color::hex(0x16a34a),
    Color::hex(0xea580c),
    Color::hex(0xdc2626),
    Color::hex(0x0891b2),
    Color::hex(0xdb2777),
    Color::hex(0x64748b),
];

impl Data {
    /// The workspaces of `workspaces.toml`, without the engine yet. [`Self::start`]
    /// attaches the scan pool and the task queue once the app can wake.
    pub fn load(store: &ConfigStore) -> Self {
        let file: WorkspacesFile = store.load_workspaces().unwrap_or_default();
        let mut next_id = 1_u64;
        let workspaces = file
            .workspaces
            .iter()
            .enumerate()
            .map(|(index, workspace)| {
                let id = next_id;
                next_id += 1;
                Workspace {
                    id,
                    name: workspace.name.clone(),
                    icon: workspace_icon(index),
                    color: CATEGORY_COLORS[index % CATEGORY_COLORS.len()],
                    repos: workspace
                        .repos
                        .iter()
                        .map(|repo| expand_path(&repo.to_string_lossy()))
                        .collect(),
                }
            })
            .collect();
        Data {
            workspaces,
            pinned: store.load_ui_state().pinned_repos.into_iter().collect(),
            next_id,
            store: Some(ConfigStore::new(store.dir.clone())),
            ..Data::empty()
        }
    }

    fn empty() -> Self {
        Data {
            workspaces: Vec::new(),
            snapshots: HashMap::new(),
            scan_errors: HashMap::new(),
            statuses: HashMap::new(),
            status_errors: HashMap::new(),
            history: HashMap::new(),
            refs: HashMap::new(),
            diffs: HashMap::new(),
            commit_details: HashMap::new(),
            commit_diffs: HashMap::new(),
            commit_stats: HashMap::new(),
            commit_branches: HashMap::new(),
            dirs: HashMap::new(),
            pinned: HashSet::new(),
            tasks: Vec::new(),
            notices: Vec::new(),
            last_refresh: None,
            git_version: String::new(),
            editor: String::new(),
            terminal: String::new(),
            sample: false,
            store: None,
            scanner: None,
            queue: None,
            events: Arc::new(Mutex::new(Vec::new())),
            waker: None,
            branch_lookup: None,
            next_id: 1,
            full_scanned: HashSet::new(),
        }
    }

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

    /// Spawns the scan pool and the task queue. No-op when already running.
    pub fn start(
        &mut self,
        waker: Waker,
        scan_concurrency: usize,
        task_concurrency: usize,
        git: &str,
    ) {
        if self.scanner.is_some() {
            return;
        }
        let (scan_tx, scan_rx) = mpsc::channel::<ScanEvent>();
        let (task_tx, task_rx) = mpsc::channel::<TaskEvent>();
        let events = Arc::clone(&self.events);
        spawn_bridge(scan_rx, events.clone(), waker.clone(), Event::Scan);
        spawn_bridge(task_rx, events.clone(), waker.clone(), Event::Task);
        self.waker = Some(waker);
        self.scanner = Some(Scanner::new(scan_concurrency, scan_tx));
        match GitCli::detect(git) {
            Ok(cli) => {
                self.git_version = capture_version(&cli);
                self.queue = Some(TaskQueue::new(cli, task_concurrency, task_tx));
            }
            Err(err) => {
                self.git_version = "git ?".to_owned();
                self.notices
                    .push(Notice::EngineError(format!("git: {err}")));
            }
        }
        self.refresh_all();
    }

    /// Requests a light scan of every known repository.
    pub fn refresh_all(&mut self) {
        self.last_refresh = Some(SystemTime::now());
        for repo in self.repo_paths() {
            self.request_light(&repo);
        }
    }

    fn request_light(&self, repo: &Path) {
        if let Some(scanner) = &self.scanner {
            scanner.request(repo.to_path_buf(), ScanLevel::Light, false);
        }
    }

    /// Refreshes a repository's sidebar, summary and any already loaded detail.
    pub fn refresh_repo(&mut self, repo: &Path) {
        if self.sample {
            return;
        }
        self.invalidate_repo(repo);
        if let Some(scanner) = &self.scanner {
            let level = if self.full_scanned.contains(repo) {
                ScanLevel::Full
            } else {
                ScanLevel::Light
            };
            scanner.request(repo.to_path_buf(), level, true);
        }
    }

    /// Changes the dashboard pin, preserving the rest of the saved UI state.
    pub fn toggle_pin(&mut self, repo: &Path) -> Result<(), CacheError> {
        let pin = !self.pinned.contains(repo);
        if let Some(store) = &self.store {
            let mut state = store.load_ui_state();
            state.pinned_repos = self
                .pinned
                .iter()
                .filter(|path| *path != repo)
                .cloned()
                .collect();
            if pin {
                state.pinned_repos.push(repo.to_path_buf());
            }
            state.pinned_repos.sort();
            store.save_ui_state(&state)?;
        }
        if pin {
            self.pinned.insert(repo.to_path_buf());
        } else {
            self.pinned.remove(repo);
        }
        Ok(())
    }

    /// Requests the full file lists of `repo` (the detail view). The scan is
    /// single-flight: later changes request it again through [`Self::rescan`].
    pub fn request_full(&mut self, repo: &Path) {
        if self.sample || self.full_scanned.contains(repo) {
            return;
        }
        self.full_scanned.insert(repo.to_path_buf());
        if let Some(scanner) = &self.scanner {
            scanner.request(repo.to_path_buf(), ScanLevel::Full, true);
        }
    }

    /// Every repository of every workspace, in sidebar order.
    pub fn repo_paths(&self) -> Vec<PathBuf> {
        self.workspaces
            .iter()
            .flat_map(|workspace| workspace.repos.iter().cloned())
            .collect()
    }

    /// Runs `kind` on every repository in `repos` as one batch task. The UI
    /// surfaces the toast; this only queues.
    pub fn submit(&mut self, kind: TaskKind, repos: Vec<PathBuf>) -> Option<u64> {
        if repos.is_empty() {
            return None;
        }
        self.queue.as_ref().map(|queue| queue.submit(kind, repos))
    }

    /// Runs `kind` on one repository.
    pub fn submit_one(&mut self, kind: TaskKind, repo: &Path) -> Option<u64> {
        self.submit(kind, vec![repo.to_path_buf()])
    }

    /// Cancels one repository's subtask, or the whole task when `repo` is None.
    pub fn cancel(&self, task_id: u64, repo: Option<&Path>) {
        if let Some(queue) = &self.queue {
            queue.cancel(task_id, repo);
        }
    }

    /// Re-queues the failed / canceled subtasks of a finished task.
    pub fn retry_failed(&self, task_id: u64) -> Option<u64> {
        self.queue.as_ref()?.retry_failed(task_id)
    }

    /// Drops the finished tasks from the panel.
    pub fn clear_finished(&mut self) {
        self.tasks.retain(|task| !task.state().is_finished());
    }

    /// Consumes the engine events collected since the last call.
    pub fn drain(&mut self) {
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        for event in events {
            match event {
                Event::Scan(ScanEvent::Snapshot { path, result }) => match result {
                    Ok(snapshot) => {
                        self.snapshots.insert(path.clone(), snapshot);
                        self.scan_errors.remove(&path);
                    }
                    Err(err) => {
                        self.scan_errors.insert(path, err);
                    }
                },
                Event::Scan(ScanEvent::Status { path, result }) => match result {
                    Ok(status) => {
                        self.statuses.insert(path.clone(), status);
                        self.status_errors.remove(&path);
                        self.invalidate_diffs(&path);
                    }
                    Err(err) => {
                        self.status_errors.insert(path, err);
                    }
                },
                Event::Task(TaskEvent::SubState { repo, state, .. }) => {
                    if state.is_finished() {
                        self.invalidate_repo(&repo);
                        self.request_light(&repo);
                        if self.statuses.contains_key(&repo) {
                            self.full_scanned.remove(&repo);
                            self.request_full(&repo);
                        }
                    }
                }
                Event::Task(TaskEvent::Finished { .. }) => {}
                Event::Task(TaskEvent::Created(_) | TaskEvent::Log { .. }) => {}
                Event::Discovered { workspace, repos } => {
                    self.add_repos_to(workspace, repos);
                }
                Event::CommitBranches {
                    repo,
                    oid,
                    branches,
                } => {
                    if self
                        .branch_lookup
                        .take()
                        .is_some_and(|(_, current)| current)
                    {
                        self.commit_branches.insert((repo, oid), branches);
                    }
                }
            }
        }
        if let Some(queue) = &self.queue {
            self.tasks = queue.tasks_snapshot();
            self.tasks.sort_by_key(|task| task.id);
        }
    }

    /// Scans `root` for repositories on a worker thread and adds what it finds
    /// to the workspace `workspace`.
    pub fn discover_into(&self, workspace: u64, root: PathBuf) {
        if self.sample {
            return;
        }
        let events = Arc::clone(&self.events);
        let waker = self.waker.clone();
        std::thread::Builder::new()
            .name("elk-discover".to_owned())
            .spawn(move || {
                let repos = discover::scan_for_repos(&root, 3);
                if let Ok(mut queue) = events.lock() {
                    queue.push(Event::Discovered { workspace, repos });
                }
                if let Some(waker) = waker {
                    waker.wake();
                }
            })
            .ok();
    }

    /// Adds repositories to a workspace, skipping ones already known anywhere.
    pub fn add_repos_to(&mut self, workspace: u64, repos: Vec<PathBuf>) {
        let known: HashSet<PathBuf> = self
            .repo_paths()
            .iter()
            .map(|repo| normalize_path(repo))
            .collect();
        let Some(target) = self
            .workspaces
            .iter_mut()
            .find(|entry| entry.id == workspace)
        else {
            return;
        };
        let mut added = 0;
        for repo in repos {
            let repo = expand_path(&repo.to_string_lossy());
            if !known.contains(&normalize_path(&repo)) && !target.repos.contains(&repo) {
                target.repos.push(repo);
                added += 1;
            }
        }
        if added > 0 {
            self.save();
            self.refresh_all();
            self.notices.push(Notice::AddedRepos(added));
        }
    }

    /// The workspace a new repository should land in: the one shown first, or
    /// a fresh default when the list is empty.
    pub fn default_workspace(&mut self) -> u64 {
        if let Some(workspace) = self.workspaces.first() {
            return workspace.id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.workspaces.push(Workspace {
            id,
            name: "工作区".to_owned(),
            icon: IconName::Home,
            color: CATEGORY_COLORS[0],
            repos: Vec::new(),
        });
        self.save();
        id
    }

    /// Persists the workspace list to `workspaces.toml`.
    pub fn save(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let file = WorkspacesFile {
            workspaces: self
                .workspaces
                .iter()
                .map(|workspace| CoreWorkspace {
                    name: workspace.name.clone(),
                    repos: workspace.repos.clone(),
                })
                .collect(),
        };
        if let Err(err) = store.save_workspaces(&file) {
            tracing::warn!("failed to save workspaces: {err}");
        }
    }

    // ---- workspace editing (the sidebar tree) ----

    pub fn workspace_index(&self, id: u64) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|workspace| workspace.id == id)
    }

    pub fn workspace_name(&self, id: u64) -> Option<&str> {
        self.workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .map(|workspace| workspace.name.as_str())
    }

    /// Moves the workspace `from` before or after `onto`.
    pub fn move_workspace(&mut self, from: u64, onto: u64, before: bool) {
        if from == onto {
            return;
        }
        let Some(from) = self.workspace_index(from) else {
            return;
        };
        let Some(mut to) = self.workspace_index(onto) else {
            return;
        };
        if !before {
            to += 1;
        }
        let workspace = self.workspaces.remove(from);
        if from < to {
            to -= 1;
        }
        self.workspaces.insert(to, workspace);
        self.save();
    }

    /// Places `repo` at `index` in the workspace `workspace`, taking it out of
    /// whichever workspace held it.
    pub fn place_repo(&mut self, repo: &Path, workspace: u64, index: usize) {
        let Some(to) = self.workspace_index(workspace) else {
            return;
        };
        let Some(from) = self
            .workspaces
            .iter()
            .position(|entry| entry.repos.iter().any(|id| id == repo))
        else {
            return;
        };
        let Some(from_pos) = self.workspaces[from].repos.iter().position(|id| id == repo) else {
            return;
        };
        let mut dest = index.min(self.workspaces[to].repos.len());
        if from == to {
            if from_pos < dest {
                dest -= 1;
            }
            if from_pos == dest {
                return;
            }
        }
        self.workspaces[from].repos.remove(from_pos);
        let dest = dest.min(self.workspaces[to].repos.len());
        self.workspaces[to].repos.insert(dest, repo.to_path_buf());
        self.save();
    }

    /// Adds a workspace named from `name`. Empty names are ignored; a name
    /// already in use gets a numeric suffix.
    pub fn add_workspace(&mut self, name: &str) -> Option<u64> {
        let name = unique_name(&self.workspaces, name, None)?;
        let at = self.workspaces.len();
        let id = self.next_id;
        self.next_id += 1;
        self.workspaces.push(Workspace {
            id,
            name,
            icon: workspace_icon(at),
            color: CATEGORY_COLORS[at % CATEGORY_COLORS.len()],
            repos: Vec::new(),
        });
        self.save();
        Some(id)
    }

    /// Renames a workspace, keeping its name unique among the others.
    pub fn rename_workspace(&mut self, id: u64, raw: &str) -> bool {
        let Some(at) = self.workspace_index(id) else {
            return false;
        };
        let Some(name) = unique_name(&self.workspaces, raw, Some(at)) else {
            return false;
        };
        self.workspaces[at].name = name;
        self.save();
        true
    }

    pub fn set_icon(&mut self, id: u64, icon: IconName) {
        if let Some(at) = self.workspace_index(id) {
            self.workspaces[at].icon = icon;
        }
    }

    pub fn set_color(&mut self, id: u64, color: Color) {
        if let Some(at) = self.workspace_index(id) {
            self.workspaces[at].color = color;
        }
    }

    pub fn color_of(&self, id: u64) -> Color {
        self.workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .map_or(CATEGORY_COLORS[0], |workspace| workspace.color)
    }

    /// The top-level directories of a repository, for the sidebar tree.
    pub fn repo_dirs(&mut self, repo: &Path) -> Vec<String> {
        if let Some(dirs) = self.dirs.get(repo) {
            return dirs.clone();
        }
        let mut dirs: Vec<String> = std::fs::read_dir(repo)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| name != ".git" && !name.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        dirs.truncate(12);
        self.dirs.insert(repo.to_path_buf(), dirs.clone());
        dirs
    }

    // ---- cached page data ----
    //
    // Each kind has a "load" step that fills the cache on first use (blocking,
    // once) and a borrow-only getter, so the pages read the data in place and
    // never clone it per frame. Failures cache an empty result instead of
    // retrying the disk every frame.

    /// Computes and caches the diff of one file.
    pub fn load_diff(&mut self, repo: &Path, rel: &str, side: Side) {
        let key = (repo.to_path_buf(), rel.to_owned(), side);
        if self.sample || self.diffs.contains_key(&key) {
            return;
        }
        let diff_side = match side {
            Side::Staged => read::DiffSide::Staged,
            Side::Unstaged => read::DiffSide::Unstaged,
            Side::Untracked => read::DiffSide::Untracked,
        };
        let diff = match read::diff_file(repo, Path::new(rel), diff_side) {
            Ok(diff) => diff,
            Err(err) => {
                tracing::warn!("diff {}: {err}", Path::new(rel).display());
                read::FileDiff {
                    text: String::new(),
                    additions: 0,
                    deletions: 0,
                    binary: false,
                }
            }
        };
        self.diffs.insert(key, diff);
    }

    /// The cached diff of one file, once the load step has run.
    pub fn diff(&self, repo: &Path, rel: &str, side: Side) -> Option<&read::FileDiff> {
        self.diffs.get(&(repo.to_path_buf(), rel.to_owned(), side))
    }

    /// Caches the first page of a repository's history.
    pub fn load_history(&mut self, repo: &Path) {
        if self.sample || self.history.contains_key(repo) {
            return;
        }
        let entries = match read::history_page(repo, 0, 300) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!("history {}: {err}", repo.display());
                Vec::new()
            }
        };
        self.history.insert(repo.to_path_buf(), entries);
    }

    /// The cached history, once the load step has run.
    pub fn history(&self, repo: &Path) -> &[CommitEntry] {
        self.history.get(repo).map_or(&[], Vec::as_slice)
    }

    /// Caches the branches / tags / remotes / stashes of a repository.
    pub fn load_refs(&mut self, repo: &Path) {
        if self.sample || self.refs.contains_key(repo) {
            return;
        }
        let snapshot = match read::refs_snapshot(repo) {
            Ok(snapshot) => snapshot,
            Err(err) => {
                tracing::warn!("refs {}: {err}", repo.display());
                RefSnapshot::default()
            }
        };
        self.refs.insert(repo.to_path_buf(), snapshot);
    }

    /// The cached references, once the load step has run.
    pub fn refs(&self, repo: &Path) -> Option<&RefSnapshot> {
        self.refs.get(repo)
    }

    /// Caches one commit's detail: message, parents and changed files.
    pub fn load_commit_detail(&mut self, repo: &Path, oid: &str) {
        let key = (repo.to_path_buf(), oid.to_owned());
        if self.sample || self.commit_details.contains_key(&key) {
            return;
        }
        let detail = match read::commit_detail(repo, oid) {
            Ok(detail) => detail,
            Err(err) => {
                tracing::warn!("commit {oid}: {err}");
                CommitDetail {
                    oid: oid.to_owned(),
                    summary: String::new(),
                    message: String::new(),
                    author: String::new(),
                    committer: String::new(),
                    time: SystemTime::UNIX_EPOCH,
                    parents: Vec::new(),
                    files: Vec::new(),
                }
            }
        };
        self.commit_details.insert(key, detail);
    }

    /// The cached commit detail, once the load step has run.
    pub fn commit_detail(&self, repo: &Path, oid: &str) -> Option<&CommitDetail> {
        self.commit_details
            .get(&(repo.to_path_buf(), oid.to_owned()))
    }

    /// Caches the diff of one file within one commit.
    pub fn load_commit_file_diff(&mut self, repo: &Path, oid: &str, rel: &str) {
        let key = (repo.to_path_buf(), oid.to_owned(), rel.to_owned());
        if self.sample || self.commit_diffs.contains_key(&key) {
            return;
        }
        let diff = match read::diff_commit_file(repo, oid, Path::new(rel)) {
            Ok(diff) => diff,
            Err(err) => {
                tracing::warn!("commit {oid} diff {}: {err}", Path::new(rel).display());
                read::FileDiff {
                    text: String::new(),
                    additions: 0,
                    deletions: 0,
                    binary: false,
                }
            }
        };
        self.commit_diffs.insert(key, diff);
    }

    /// The cached per-file diff of a commit, once the load step has run.
    pub fn commit_file_diff(&self, repo: &Path, oid: &str, rel: &str) -> Option<&read::FileDiff> {
        self.commit_diffs
            .get(&(repo.to_path_buf(), oid.to_owned(), rel.to_owned()))
    }

    /// Caches the per-file additions / deletions of one commit.
    pub fn load_commit_stats(&mut self, repo: &Path, oid: &str) {
        let key = (repo.to_path_buf(), oid.to_owned());
        if self.sample || self.commit_stats.contains_key(&key) {
            return;
        }
        let stats = match read::commit_file_stats(repo, oid) {
            Ok(stats) => stats,
            Err(err) => {
                tracing::warn!("commit {oid} stats: {err}");
                Vec::new()
            }
        };
        self.commit_stats.insert(key, stats);
    }

    /// The cached per-file stats, once the load step has run.
    pub fn commit_stats(&self, repo: &Path, oid: &str) -> &[FileStat] {
        self.commit_stats
            .get(&(repo.to_path_buf(), oid.to_owned()))
            .map_or(&[], Vec::as_slice)
    }

    /// Caches the branches containing one commit.
    pub fn load_commit_branches(&mut self, repo: &Path, oid: &str) {
        let key = (repo.to_path_buf(), oid.to_owned());
        if self.sample || self.branch_lookup.is_some() || self.commit_branches.contains_key(&key) {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let events = Arc::clone(&self.events);
        let (path, oid) = key;
        let repo = path.clone();
        // Walking ancestors of many branch tips can take longer than a UI frame.
        let job = std::thread::Builder::new()
            .name("elk-commit-branches".to_owned())
            .spawn(move || {
                let branches = read::branches_containing(&path, &oid).unwrap_or_else(|err| {
                    tracing::warn!("commit {oid} branches: {err}");
                    Vec::new()
                });
                if let Ok(mut queue) = events.lock() {
                    queue.push(Event::CommitBranches {
                        repo: path,
                        oid,
                        branches,
                    });
                }
                waker.wake();
            });
        match job {
            Ok(_) => self.branch_lookup = Some((repo, true)),
            Err(err) => tracing::warn!("could not start commit branch lookup: {err}"),
        }
    }

    /// The cached containing branches, once the load step has run.
    pub fn commit_branches(&self, repo: &Path, oid: &str) -> &[String] {
        self.commit_branches
            .get(&(repo.to_path_buf(), oid.to_owned()))
            .map_or(&[], Vec::as_slice)
    }
    fn invalidate_diffs(&mut self, repo: &Path) {
        self.diffs.retain(|(path, _, _), _| path != repo);
    }

    /// Drops the cached detail data of `repo` so the pages re-read it.
    fn invalidate_repo(&mut self, repo: &Path) {
        self.invalidate_diffs(repo);
        self.history.remove(repo);
        self.refs.remove(repo);
        self.dirs.remove(repo);
        self.commit_details.retain(|(path, _), _| path != repo);
        self.commit_diffs.retain(|(path, _, _), _| path != repo);
        self.commit_stats.retain(|(path, _), _| path != repo);
        self.commit_branches.retain(|(path, _), _| path != repo);
        if let Some((path, current)) = &mut self.branch_lookup
            && path == repo
        {
            *current = false;
        }
    }

    // ---- figures over the snapshots ----

    /// Counts over every repository, for the summary cards and the status bar.
    pub fn counts(&self) -> Counts {
        let mut counts = Counts {
            workspaces: self.workspaces.len(),
            ..Counts::default()
        };
        for path in self.repo_paths() {
            counts.repos += 1;
            if self.scan_errors.contains_key(&path) {
                counts.missing += 1;
                continue;
            }
            let Some(snapshot) = self.snapshots.get(&path) else {
                continue;
            };
            let changes = snapshot.counts;
            if changes.is_dirty() {
                counts.dirty += 1;
            }
            counts.edits += changes.staged + changes.unstaged + changes.untracked;
            if snapshot.ahead.is_some_and(|n| n > 0) || snapshot.behind.is_some_and(|n| n > 0) {
                counts.diverged += 1;
            }
            if snapshot.ahead.is_none() {
                counts.no_upstream += 1;
            }
            if changes.conflicted > 0 {
                counts.conflicts += 1;
                if counts.first_conflict.is_none() {
                    counts.first_conflict = Some(path.clone());
                }
            }
        }
        counts
    }

    /// Opens `repo` in the configured editor (config [external] editor).
    pub fn open_in_editor(&self, repo: &Path) -> bool {
        open_external(&self.editor, repo)
    }
}

/// Figures over the repositories, for the summary cards and the status bar.
#[derive(Default)]
pub struct Counts {
    pub repos: usize,
    pub workspaces: usize,
    pub dirty: usize,
    pub edits: usize,
    pub diverged: usize,
    pub no_upstream: usize,
    pub conflicts: usize,
    pub missing: usize,
    /// The first repository with a conflict, if any.
    pub first_conflict: Option<PathBuf>,
}

/// A trimmed name, or that name with ` 2`, ` 3`, … when it is taken.
fn unique_name(workspaces: &[Workspace], raw: &str, except: Option<usize>) -> Option<String> {
    let base = raw.trim();
    if base.is_empty() {
        return None;
    }
    let taken = |name: &str| {
        workspaces
            .iter()
            .enumerate()
            .any(|(at, workspace)| Some(at) != except && workspace.name == name)
    };
    if !taken(base) {
        return Some(base.to_owned());
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base} {n}");
        if !taken(&candidate) {
            return Some(candidate);
        }
        n += 1;
    }
}

fn workspace_icon(index: usize) -> IconName {
    if index == 0 {
        IconName::Home
    } else {
        IconName::Building
    }
}

/// Forwards engine events into the shared queue and wakes the app.
fn spawn_bridge<T: Send + 'static>(
    rx: mpsc::Receiver<T>,
    events: Arc<Mutex<Vec<Event>>>,
    waker: Waker,
    map: fn(T) -> Event,
) {
    std::thread::Builder::new()
        .name("elk-events".to_owned())
        .spawn(move || {
            while let Ok(event) = rx.recv() {
                if let Ok(mut queue) = events.lock() {
                    queue.push(map(event));
                }
                waker.wake();
            }
        })
        .ok();
}

/// `git --version`'s first line, or a placeholder.
fn capture_version(cli: &GitCli) -> String {
    let cmd = GitCommand::new(".", &["--version"]);
    match cli.run_capture(&cmd) {
        Ok(result) => result
            .stdout
            .lines()
            .next()
            .unwrap_or("git")
            .trim()
            .to_owned(),
        Err(_) => "git ?".to_owned(),
    }
}

/// Runs a command template with `{path}` replaced by `path` (or appended),
/// detached from the app. Returns false when nothing is configured.
fn open_external(template: &str, path: &Path) -> bool {
    let template = template.trim();
    if template.is_empty() {
        return false;
    }
    let command = if template.contains("{path}") {
        template.replace("{path}", &path.display().to_string())
    } else {
        format!("{} '{}'", template, path.display())
    };
    let spawned = std::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(path)
        .spawn();
    if let Err(err) = spawned {
        tracing::warn!("open external: {err}");
        return false;
    }
    true
}

/// Opens a directory using the platform's file manager without a command shell.
pub fn open_folder(path: &Path) -> std::io::Result<()> {
    if !path.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "directory not found",
        ));
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program).arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// When `time` was, as an absolute stamp: "今天 18:10" / "昨天 23:36" within
/// a day, "12-18 18:10" within the year, the full date before that.
pub fn when_abs(time: SystemTime, lang: Lang) -> String {
    let secs = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |age| age.as_secs() as i64);
    let (year, month, day, hour, minute) = elk_core::clock::local_date_time(secs);
    let today = cpui::Date::today();
    let yesterday = today.add_days(-1);
    let same_day = |date: cpui::Date| (year, month, day) == (date.year(), date.month(), date.day());
    let date = if same_day(today) {
        lang.pick("今天", "Today").to_owned()
    } else if same_day(yesterday) {
        lang.pick("昨天", "Yesterday").to_owned()
    } else if year == today.year() {
        if lang == Lang::Zh {
            format!("{month}-{day:02}")
        } else {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            format!("{} {day}", MONTHS[(month as usize - 1) % 12])
        }
    } else {
        format!("{year}-{month:02}-{day:02}")
    };
    format!("{date} {hour:02}:{minute:02}")
}

/// How long ago `time` was, in the interface's language.
pub fn when(time: SystemTime, lang: Lang) -> String {
    let elapsed = SystemTime::now()
        .duration_since(time)
        .unwrap_or(Duration::ZERO);
    let secs = elapsed.as_secs();
    let (zh, en) = match secs {
        0..=59 => return lang.pick("刚刚", "just now").to_owned(),
        60..=3599 => {
            let n = secs / 60;
            (format!("{n} 分钟前"), format!("{n} min ago"))
        }
        3600..=86_399 => {
            let n = secs / 3600;
            (format!("{n} 小时前"), format!("{n} h ago"))
        }
        86_400..=604_799 => {
            let n = secs / 86_400;
            (format!("{n} 天前"), format!("{n} d ago"))
        }
        _ => {
            let n = secs / 604_800;
            if n <= 52 {
                (format!("{n} 周前"), format!("{n} w ago"))
            } else {
                return lang.pick("很久以前", "long ago").to_owned();
            }
        }
    };
    lang.text(zh, en)
}

/// The repository name shown in tabs and headings.
pub fn repo_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The path as shown under the name: the home directory as `~`.
pub fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::home_dir()
        && let Ok(relative) = path.strip_prefix(&home)
    {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

/// The label of a task, from its kind.
pub fn task_label(kind: &TaskKind, lang: Lang) -> String {
    let (zh, en) = match kind {
        TaskKind::Fetch => ("获取", "Fetch"),
        TaskKind::Pull => ("拉取", "Pull"),
        TaskKind::Push { .. } => ("推送", "Push"),
        TaskKind::Stage { .. } => ("暂存", "Stage"),
        TaskKind::Unstage { .. } => ("取消暂存", "Unstage"),
        TaskKind::Discard { .. } => ("丢弃更改", "Discard"),
        TaskKind::Commit { push: true, .. } => ("提交并推送", "Commit and push"),
        TaskKind::Commit { .. } => ("提交", "Commit"),
        TaskKind::SwitchBranch { .. } => ("切换分支", "Switch branch"),
        TaskKind::RenameBranch { .. } => ("重命名分支", "Rename branch"),
        TaskKind::DeleteBranch { .. } => ("删除分支", "Delete branch"),
        TaskKind::Merge { .. } => ("合并", "Merge"),
        TaskKind::Rebase { .. } => ("变基", "Rebase"),
        TaskKind::SetUpstream { .. } => ("设置上游", "Set upstream"),
        TaskKind::CreateTag { .. } => ("创建标签", "Create tag"),
        TaskKind::DeleteTag { .. } => ("删除标签", "Delete tag"),
        TaskKind::StashPush { .. } => ("贮藏", "Stash"),
        TaskKind::StashPop { .. } => ("恢复贮藏", "Pop stash"),
        TaskKind::StashDrop { .. } => ("删除贮藏", "Drop stash"),
        TaskKind::RemoteAdd { .. } => ("添加远端", "Add remote"),
        TaskKind::RemoteRemove { .. } => ("删除远端", "Remove remote"),
        TaskKind::ResolveOurs { .. } => ("采用我方", "Use ours"),
        TaskKind::ResolveTheirs { .. } => ("采用对方", "Use theirs"),
        TaskKind::MarkResolved { .. } => ("标记已解决", "Mark resolved"),
        TaskKind::ConflictContinue => ("继续", "Continue"),
        TaskKind::ConflictAbort => ("中止", "Abort"),
        TaskKind::ConflictSkip => ("跳过", "Skip"),
        TaskKind::StageHunks { .. } => ("暂存块", "Stage hunks"),
        TaskKind::WorktreeAdd { .. } => ("添加工作树", "Add worktree"),
        TaskKind::WorktreeRemove { .. } => ("移除工作树", "Remove worktree"),
        TaskKind::WorktreePrune => ("清理工作树", "Prune worktrees"),
        TaskKind::SubmoduleUpdate => ("更新子模块", "Update submodules"),
    };
    lang.text(zh, en)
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
#[cfg(test)]
mod tests {
    use super::*;

    fn sample_data() -> Data {
        Data::sample()
    }

    fn names(data: &Data) -> Vec<&str> {
        data.workspaces
            .iter()
            .map(|workspace| workspace.name.as_str())
            .collect()
    }

    fn repo_names(data: &Data) -> Vec<Vec<String>> {
        data.workspaces
            .iter()
            .map(|workspace| workspace.repos.iter().map(|repo| repo_name(repo)).collect())
            .collect()
    }

    #[test]
    fn sample_lists_each_workspace_with_its_repositories() {
        let data = sample_data();
        assert_eq!(names(&data), ["个人", "公司"]);
        assert_eq!(
            repo_names(&data),
            [
                vec!["dotfiles", "elk-ui", "notes", "ripgrep"],
                vec![
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools"
                ]
            ]
        );
    }

    #[test]
    fn dashboard_pin_survives_reload_without_replacing_other_ui_state() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path());
        let path = dir.path().join("repository");
        let mut state = store.load_ui_state();
        state.active_tab = Some(path.clone());
        store.save_ui_state(&state).unwrap();

        Data::load(&store).toggle_pin(&path).unwrap();

        let mut reloaded = Data::load(&store);
        assert!(reloaded.pinned.contains(&path));
        assert_eq!(store.load_ui_state().active_tab, state.active_tab);
        reloaded.toggle_pin(&path).unwrap();
        assert!(Data::load(&store).pinned.is_empty());
    }

    #[test]
    fn moving_a_workspace_keeps_its_repositories_with_it() {
        let mut data = sample_data();
        let personal = data.workspaces[0].id;
        let company = data.workspaces[1].id;
        data.move_workspace(company, personal, true);
        assert_eq!(names(&data), ["公司", "个人"]);
        assert_eq!(
            repo_names(&data),
            [
                vec![
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools"
                ],
                vec!["dotfiles", "elk-ui", "notes", "ripgrep"]
            ]
        );
    }

    #[test]
    fn dropping_a_repository_on_another_workspace_moves_it_there() {
        let mut data = sample_data();
        let company = data.workspaces[1].id;
        let elk_ui = PathBuf::from("~/demo/elk-ui");
        data.place_repo(&elk_ui, company, 0);
        assert_eq!(
            repo_names(&data),
            [
                vec!["dotfiles", "notes", "ripgrep"],
                vec![
                    "elk-ui",
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools"
                ]
            ]
        );
    }

    #[test]
    fn dropping_a_repository_after_its_neighbour_reorders_the_workspace() {
        let mut data = sample_data();
        let personal = data.workspaces[0].id;
        let dotfiles = PathBuf::from("~/demo/dotfiles");
        // 个人 starts as [dotfiles, elk-ui, notes, ripgrep]; place dotfiles after elk-ui.
        data.place_repo(&dotfiles, personal, 2);
        assert_eq!(
            repo_names(&data),
            [
                vec!["elk-ui", "dotfiles", "notes", "ripgrep"],
                vec![
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools"
                ]
            ]
        );
    }

    #[test]
    fn a_taken_workspace_name_gets_the_next_free_suffix() {
        let mut data = sample_data();
        assert!(data.add_workspace("  个人  ").is_some());
        assert_eq!(names(&data), ["个人", "公司", "个人 2"]);
        assert!(data.workspaces[2].repos.is_empty());
        assert_eq!(data.add_workspace("   "), None);
        assert_eq!(data.workspaces.len(), 3);
    }

    #[test]
    fn renaming_a_workspace_keeps_its_id_and_repositories() {
        let mut data = sample_data();
        let personal = data.workspaces[0].id;
        assert!(data.rename_workspace(personal, "  我的项目  "));
        assert_eq!(names(&data), ["我的项目", "公司"]);
        assert_eq!(data.workspaces[0].id, personal);
        assert_eq!(
            repo_names(&data)[0],
            ["dotfiles", "elk-ui", "notes", "ripgrep"]
        );
        // Renaming to the same name is a no-op, not a duplicate.
        assert!(data.rename_workspace(personal, "我的项目"));
        assert!(data.rename_workspace(personal, "公司"));
        assert_eq!(names(&data), ["公司 2", "公司"]);
        assert!(!data.rename_workspace(personal, "   "));
    }

    #[test]
    fn adding_repositories_skips_ones_already_known() {
        let mut data = sample_data();
        let personal = data.workspaces[0].id;
        data.add_repos_to(
            personal,
            vec![
                PathBuf::from("~/demo/elk-ui"),
                PathBuf::from("~/demo/fresh"),
            ],
        );
        assert_eq!(
            repo_names(&data)[0],
            ["dotfiles", "elk-ui", "notes", "ripgrep", "fresh"]
        );
    }

    #[test]
    fn counts_summarize_the_snapshots() {
        let data = sample_data();
        let counts = data.counts();
        assert_eq!(counts.repos, 9);
        assert_eq!(counts.workspaces, 2);
        assert_eq!(counts.conflicts, 1);
        assert_eq!(
            counts.first_conflict,
            Some(PathBuf::from("~/demo/api-gateway"))
        );
        assert!(counts.dirty > 0);
        assert_eq!(counts.missing, 1);
    }

    /// Runs git in a directory, the way the fixtures do.
    fn git(dir: &Path, args: &[&str]) {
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
    fn commit_detail_reads_message_and_files_on_demand() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "t@t"]);
        git(&repo, &["config", "user.name", "Tester"]);
        std::fs::write(repo.join("hello.txt"), "hello\n").unwrap();
        git(&repo, &["add", "hello.txt"]);
        git(&repo, &["commit", "-q", "-m", "first commit"]);
        let oid = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();

        let store = ConfigStore::new(tmp.path().join("elk"));
        let mut data = Data::load(&store);
        data.load_commit_detail(&repo, &oid);
        let detail = data.commit_detail(&repo, &oid).unwrap();
        assert_eq!(detail.summary, "first commit");
        assert_eq!(detail.author, "Tester <t@t>");
        assert!(
            detail
                .files
                .iter()
                .any(|file| file.path.ends_with("hello.txt"))
        );

        data.load_commit_file_diff(&repo, &oid, "hello.txt");
        let diff = data.commit_file_diff(&repo, &oid, "hello.txt").unwrap();
        assert!(diff.text.contains("+hello"));
    }

    #[test]
    fn when_is_relative_to_now() {
        let now = SystemTime::now();
        assert_eq!(when(now, Lang::Zh), "刚刚");
        assert_eq!(
            when(now - Duration::from_secs(60 * 5), Lang::En),
            "5 min ago"
        );
        assert_eq!(
            when(now - Duration::from_secs(3600 * 3), Lang::Zh),
            "3 小时前"
        );
    }
}
