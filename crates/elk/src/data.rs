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
use elk_core::cache::SnapshotCache;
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
use elk_core::watch::{DEBOUNCE, RepoWatcher};
use elk_core::{discover, read};

use crate::i18n::Lang;
use crate::ui::mock;

#[path = "data_sample.rs"]
mod sample_data;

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
    CommitBranches {
        repo: PathBuf,
        oid: String,
        branches: Vec<String>,
    },
    Watch(PathBuf),
    Read(ReadResult),
}

/// UI-facing load status so empty, loading and failure stay distinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState<T> {
    Idle,
    Loading,
    Ready(T),
    Empty,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryQuery {
    branch: String,
    file: String,
    reflog: bool,
}

enum ReadResult {
    Diff {
        repo: PathBuf,
        rel: String,
        side: Side,
        generation: u64,
        result: Result<read::FileDiff, String>,
    },
    History {
        repo: PathBuf,
        generation: u64,
        skip: usize,
        query: HistoryQuery,
        result: Result<Vec<CommitEntry>, String>,
    },
    Refs {
        repo: PathBuf,
        generation: u64,
        result: Result<RefSnapshot, String>,
    },
    CommitDetail {
        repo: PathBuf,
        oid: String,
        generation: u64,
        result: Result<CommitDetail, String>,
    },
    CommitDiff {
        repo: PathBuf,
        oid: String,
        rel: String,
        generation: u64,
        result: Result<read::FileDiff, String>,
    },
    CommitStats {
        repo: PathBuf,
        oid: String,
        generation: u64,
        result: Result<Vec<FileStat>, String>,
    },
    Identity {
        repo: PathBuf,
        generation: u64,
        result: String,
    },
    Worktrees {
        repo: PathBuf,
        generation: u64,
        result: Vec<elk_core::model::WorktreeInfo>,
    },
    ConflictText {
        repo: PathBuf,
        rel: String,
        generation: u64,
        result: String,
    },
    Compare {
        repo: PathBuf,
        base: String,
        head: String,
        generation: u64,
        result: Result<elk_core::model::CompareInfo, String>,
    },
    Blame {
        repo: PathBuf,
        rel: String,
        generation: u64,
        result: Result<Vec<read::BlameLine>, String>,
    },
    LastMessage {
        repo: PathBuf,
        generation: u64,
        result: Result<String, String>,
    },
}

/// Something the pages should surface as a toast.
pub enum Notice {
    /// This many repositories were added by a directory scan.
    AddedRepos(usize),
    /// The git engine could not start.
    EngineError(String),
    /// Workspace or settings file could not be read.
    ConfigError(String),
    /// A save to disk failed.
    SaveError(String),
    /// File watching is unavailable; interval refresh is used instead.
    WatchUnavailable,
}

impl Notice {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Notice::AddedRepos(n) => lang.text(
                format_args!("已添加 {n} 个仓库"),
                format_args!("{n} repositories added"),
            ),
            Notice::EngineError(err) | Notice::ConfigError(err) | Notice::SaveError(err) => {
                err.clone()
            }
            Notice::WatchUnavailable => lang
                .pick(
                    "无法监听文件变化，已改为定时刷新。",
                    "File watching is unavailable; using timed refresh.",
                )
                .to_owned(),
        }
    }

    pub fn error(&self) -> bool {
        matches!(
            self,
            Notice::EngineError(_) | Notice::ConfigError(_) | Notice::SaveError(_)
        )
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
    pub diff_errors: HashMap<(PathBuf, String, Side), String>,
    pub history_errors: HashMap<PathBuf, String>,
    pub history_exhausted: HashSet<PathBuf>,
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
    identities: HashMap<PathBuf, String>,
    worktrees: HashMap<PathBuf, Vec<elk_core::model::WorktreeInfo>>,
    nested_dirs: HashMap<(PathBuf, String), Vec<String>>,
    conflict_texts: HashMap<(PathBuf, String), String>,
    compares: HashMap<(PathBuf, String, String), elk_core::model::CompareInfo>,
    blames: HashMap<(PathBuf, String), Vec<read::BlameLine>>,
    last_messages: HashMap<PathBuf, String>,
    diff_used: HashMap<(PathBuf, String, Side), u64>,
    commit_diff_used: HashMap<(PathBuf, String, String), u64>,
    cache_tick: u64,
    pub compare_alert: Option<String>,
    pub blame_preview: Option<String>,
    /// Repositories pinned to the top of the dashboard.
    pub pinned: HashSet<PathBuf>,
    /// Running and finished tasks, in submission order.
    pub tasks: Vec<Task>,
    pub commit_outcomes: HashMap<u64, bool>,
    pub notices: Vec<Notice>,
    pub last_refresh: Option<SystemTime>,
    pub git_version: String,
    /// Command templates from `config.toml` [external].
    pub editor: String,
    pub diff_tool: String,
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
    /// When workspaces.toml failed to parse, refuse to overwrite it.
    pub workspaces_locked: bool,
    pub workspaces_error: Option<String>,
    watcher: Option<RepoWatcher>,
    watch_enabled: bool,
    scan_depth: usize,
    read_gen: HashMap<PathBuf, u64>,
    loading: HashSet<String>,
    opened: HashSet<PathBuf>,
    git_executable: String,
    scan_concurrency: usize,
    task_concurrency: usize,
    pub clone_url: String,
    pub clone_dest: String,
    pub batch_branch: String,
    pub batch_create: String,
    pub batch_tag: String,
    history_keys: HashMap<PathBuf, HistoryQuery>,
    /// Diffs the user asked to load despite the size gate.
    force_diffs: HashSet<(PathBuf, String, Side)>,
    /// Latest failed task, shown as a toast by the shell.
    pub task_alert: Option<String>,
    /// Hide repository directory trees in the sidebar.
    pub hide_repo_dirs: bool,
}

const HISTORY_PAGE: usize = 200;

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

#[derive(PartialEq, Eq)]
pub struct TabSession {
    pub open: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    pub closed: Vec<PathBuf>,
    pub order: Vec<String>,
    pub dashboard_open: bool,
}

impl Data {
    /// The workspaces of `workspaces.toml`, without the engine yet. [`Self::start`]
    /// attaches the scan pool and the task queue once the app can wake.
    pub fn load(store: &ConfigStore) -> Self {
        let mut data = Data {
            pinned: store.load_ui_state().pinned_repos.into_iter().collect(),
            store: Some(ConfigStore::new(store.dir.clone())),
            scan_depth: store.load_ui_state().scan_depth.max(1),
            hide_repo_dirs: store.load_ui_state().hide_repo_dirs,
            ..Data::empty()
        };
        match store.load_workspaces() {
            Ok(file) => {
                data.apply_workspaces(&file);
            }
            Err(err) => {
                data.workspaces_locked = true;
                data.workspaces_error = Some(err.to_string());
                data.notices.push(Notice::ConfigError(err.to_string()));
            }
        }
        data
    }

    fn apply_workspaces(&mut self, file: &WorkspacesFile) {
        self.workspaces.clear();
        for (index, workspace) in file.workspaces.iter().enumerate() {
            let id = self.next_id;
            self.next_id += 1;
            self.workspaces.push(Workspace {
                id,
                name: workspace.name.clone(),
                icon: parse_icon(&workspace.icon).unwrap_or_else(|| workspace_icon(index)),
                color: parse_color(&workspace.color)
                    .unwrap_or(CATEGORY_COLORS[index % CATEGORY_COLORS.len()]),
                repos: workspace
                    .repos
                    .iter()
                    .map(|repo| expand_path(&repo.to_string_lossy()))
                    .collect(),
            });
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
            diff_errors: HashMap::new(),
            history_errors: HashMap::new(),
            history_exhausted: HashSet::new(),
            commit_details: HashMap::new(),
            commit_diffs: HashMap::new(),
            commit_stats: HashMap::new(),
            commit_branches: HashMap::new(),
            dirs: HashMap::new(),
            identities: HashMap::new(),
            worktrees: HashMap::new(),
            nested_dirs: HashMap::new(),
            conflict_texts: HashMap::new(),
            compares: HashMap::new(),
            blames: HashMap::new(),
            last_messages: HashMap::new(),
            diff_used: HashMap::new(),
            commit_diff_used: HashMap::new(),
            cache_tick: 0,
            compare_alert: None,
            blame_preview: None,
            pinned: HashSet::new(),
            tasks: Vec::new(),
            commit_outcomes: HashMap::new(),
            notices: Vec::new(),
            last_refresh: None,
            git_version: String::new(),
            editor: String::new(),
            diff_tool: String::new(),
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
            workspaces_locked: false,
            workspaces_error: None,
            watcher: None,
            watch_enabled: true,
            scan_depth: 3,
            read_gen: HashMap::new(),
            loading: HashSet::new(),
            opened: HashSet::new(),
            git_executable: String::new(),
            scan_concurrency: 6,
            task_concurrency: 3,
            clone_url: String::new(),
            clone_dest: String::new(),
            batch_branch: String::new(),
            batch_create: String::new(),
            batch_tag: String::new(),
            history_keys: HashMap::new(),
            force_diffs: HashSet::new(),
            task_alert: None,
            hide_repo_dirs: false,
        }
    }

    /// Spawns the scan pool and the task queue. No-op when already running.
    pub fn start(
        &mut self,
        waker: Waker,
        scan_concurrency: usize,
        task_concurrency: usize,
        git: &str,
        watch: bool,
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
        self.watch_enabled = watch;
        self.git_executable = git.to_owned();
        self.scan_concurrency = scan_concurrency;
        self.task_concurrency = task_concurrency;
        if let Some(store) = &self.store {
            let cache = SnapshotCache::new(&store.cache_dir());
            if self.snapshots.is_empty() {
                self.snapshots = cache.load();
            }
        }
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
        self.restart_watcher();
        self.refresh_all();
    }

    /// Recreate the scan pool and task queue after Git or concurrency settings change.
    pub fn reconfigure(
        &mut self,
        scan_concurrency: usize,
        task_concurrency: usize,
        git: &str,
        watch: bool,
    ) {
        if self.sample {
            return;
        }
        if scan_concurrency != self.scan_concurrency {
            if let Some(scanner) = &self.scanner {
                scanner.set_concurrency(scan_concurrency);
            }
            self.scan_concurrency = scan_concurrency;
        }
        if self.git_executable != git {
            match GitCli::detect(git) {
                Ok(cli) => {
                    self.git_version = capture_version(&cli);
                    if let Some(queue) = &self.queue {
                        queue.reconfigure(Some(cli), task_concurrency);
                    } else if let Some(waker) = self.waker.clone() {
                        let (tx, rx) = mpsc::channel();
                        spawn_bridge(rx, self.events.clone(), waker, Event::Task);
                        self.queue = Some(TaskQueue::new(cli, task_concurrency, tx));
                    }
                }
                Err(err) => self
                    .notices
                    .push(Notice::EngineError(format!("git: {err}"))),
            }
            self.git_executable = git.to_owned();
        }
        if task_concurrency != self.task_concurrency {
            if let Some(queue) = &self.queue {
                queue.reconfigure(None, task_concurrency);
            }
            self.task_concurrency = task_concurrency;
        }
        if self.watch_enabled != watch {
            self.watch_enabled = watch;
            self.restart_watcher();
        }
    }

    fn restart_watcher(&mut self) {
        self.watcher = None;
        if self.sample || !self.watch_enabled {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel::<PathBuf>();
        match RepoWatcher::new(&self.repo_paths(), DEBOUNCE, tx) {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                let events = Arc::clone(&self.events);
                std::thread::Builder::new()
                    .name("elk-watch-bridge".to_owned())
                    .spawn(move || {
                        while let Ok(path) = rx.recv() {
                            if let Ok(mut queue) = events.lock() {
                                queue.push(Event::Watch(path));
                            }
                            waker.wake();
                        }
                    })
                    .ok();
            }
            Err(err) => {
                tracing::warn!("file watch: {err}");
                self.notices.push(Notice::WatchUnavailable);
            }
        }
    }

    /// Requests a scan of every known repository. Open detail views get a full scan.
    pub fn refresh_all(&mut self) {
        self.last_refresh = Some(SystemTime::now());
        for repo in self.repo_paths() {
            if self.opened.contains(&repo) || self.full_scanned.contains(&repo) {
                self.invalidate_repo(&repo);
                if let Some(scanner) = &self.scanner {
                    scanner.request(repo.clone(), ScanLevel::Full, false);
                }
            } else {
                self.request_light(&repo);
            }
        }
    }

    /// Refresh the repository the user is looking at, e.g. after the window focuses.
    pub fn refresh_focused(&mut self, repo: Option<&Path>) {
        if let Some(repo) = repo {
            self.refresh_repo(repo);
        } else {
            self.refresh_all();
        }
    }

    pub fn mark_opened(&mut self, repo: &Path) {
        self.opened.insert(repo.to_path_buf());
    }

    pub fn mark_closed(&mut self, repo: &Path) {
        self.opened.remove(repo);
        self.invalidate_repo(repo);
        self.statuses.remove(repo);
        self.status_errors.remove(repo);
        self.full_scanned.remove(repo);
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
        if self.sample {
            return;
        }
        self.opened.insert(repo.to_path_buf());
        if self.full_scanned.contains(repo) {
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
        if let Some(queue) = &self.queue {
            let ids = self
                .tasks
                .iter()
                .filter(|task| task.finished_at.is_some())
                .map(|task| task.id)
                .collect();
            queue.clear_finished(&ids);
        }
        self.tasks.retain(|task| task.finished_at.is_none());
    }

    /// Consumes the engine events collected since the last call.
    pub fn drain(&mut self) {
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        let mut cache_changed = false;
        for event in events {
            match event {
                Event::Scan(ScanEvent::Snapshot { path, result }) => {
                    if !self
                        .workspaces
                        .iter()
                        .any(|workspace| workspace.repos.contains(&path))
                    {
                        continue;
                    }
                    match result {
                        Ok(snapshot) => {
                            self.snapshots.insert(path.clone(), snapshot);
                            self.scan_errors.remove(&path);
                            cache_changed = true;
                        }
                        Err(err) => {
                            cache_changed |= self.snapshots.remove(&path).is_some();
                            self.scan_errors.insert(path, err);
                        }
                    }
                }
                Event::Scan(ScanEvent::Status { path, result }) => {
                    if !self.opened.contains(&path) {
                        continue;
                    }
                    match result {
                        Ok(status) => {
                            self.statuses.insert(path.clone(), status);
                            self.status_errors.remove(&path);
                            self.invalidate_diffs(&path);
                        }
                        Err(err) => {
                            self.statuses.remove(&path);
                            self.status_errors.insert(path, err);
                        }
                    }
                }
                Event::Task(TaskEvent::Created(task)) => {
                    if let Some(existing) = self.tasks.iter_mut().find(|item| item.id == task.id) {
                        *existing = task;
                    } else {
                        self.tasks.push(task);
                    }
                }
                Event::Task(TaskEvent::SubState {
                    task_id,
                    repo,
                    state,
                }) => {
                    if let TaskState::Failed(reason) = &state {
                        self.task_alert = Some(format!("{}: {reason}", repo_name(&repo)));
                    }
                    if let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id)
                        && let Some(sub) = task.subtasks.iter_mut().find(|sub| sub.repo == repo)
                    {
                        sub.state = state.clone();
                    }
                    if state.is_finished() && self.repo_paths().contains(&repo) {
                        self.refresh_repo(&repo);
                    }
                }
                Event::Task(TaskEvent::Log {
                    task_id,
                    repo,
                    line,
                }) => {
                    if let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id)
                        && let Some(sub) = task.subtasks.iter_mut().find(|sub| sub.repo == repo)
                    {
                        sub.log.push(line);
                    }
                }
                Event::Task(TaskEvent::Finished(fresh)) => {
                    let task_id = fresh.id;
                    if matches!(fresh.kind, TaskKind::Commit { .. }) {
                        let committed = fresh.subtasks.iter().any(|sub| {
                            sub.steps.iter().any(|step| {
                                step.key == "commit" && step.state == TaskState::Success
                            })
                        });
                        self.commit_outcomes.insert(task_id, committed);
                    }
                    if matches!(fresh.kind, TaskKind::Clone { .. } | TaskKind::InitRepo)
                        && fresh.state() == TaskState::Success
                    {
                        let workspace = self.default_workspace();
                        self.add_repos_to(
                            workspace,
                            fresh.subtasks.iter().map(|sub| sub.repo.clone()).collect(),
                        );
                    }
                    if let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id) {
                        *task = fresh;
                    }
                }
                Event::Watch(path) => {
                    self.refresh_repo(&path);
                }
                Event::Read(result) => self.apply_read(result),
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
        if cache_changed
            && let Some(store) = &self.store
            && let Err(err) = SnapshotCache::new(&store.cache_dir()).save(&self.snapshots)
        {
            tracing::warn!("snapshot cache: {err}");
        }
        if self.tasks.is_empty()
            && let Some(queue) = &self.queue
        {
            self.tasks = queue.tasks_snapshot();
            self.tasks.sort_by_key(|task| task.id);
        }
    }

    pub fn preview_discover(&self, root: PathBuf) -> Vec<PathBuf> {
        discover::scan_for_repos(&root, self.scan_depth)
    }

    pub fn sync_scan_depth(&mut self) {
        if let Some(store) = &self.store {
            self.scan_depth = store.load_ui_state().scan_depth.max(1);
        }
    }

    /// Adds repositories to a workspace, skipping ones already known anywhere.
    pub fn add_repos_to(&mut self, workspace: u64, repos: Vec<PathBuf>) {
        let mut known: HashSet<PathBuf> = self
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
            if !known.contains(&normalize_path(&repo))
                && !target.repos.contains(&repo)
                && (self.sample || read::open_repo(&repo).is_ok())
            {
                known.insert(normalize_path(&repo));
                target.repos.push(repo);
                added += 1;
            }
        }
        if added > 0 {
            self.save();
            self.restart_watcher();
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
    pub fn save(&mut self) {
        if self.workspaces_locked {
            self.notices.push(Notice::SaveError(
                "workspaces.toml could not be read; refusing to overwrite it".to_owned(),
            ));
            return;
        }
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
                    icon: format!("{:?}", workspace.icon),
                    color: color_hex(workspace.color),
                })
                .collect(),
        };
        if let Err(err) = store.save_workspaces(&file) {
            tracing::warn!("failed to save workspaces: {err}");
            self.notices
                .push(Notice::SaveError(format!("workspaces: {err}")));
        }
    }

    /// Reload workspaces after the user repaired the file.
    pub fn reload_workspaces(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.load_workspaces() {
            Ok(file) => {
                self.workspaces_locked = false;
                self.workspaces_error = None;
                self.apply_workspaces(&file);
                self.restart_watcher();
                self.refresh_all();
            }
            Err(err) => {
                self.workspaces_locked = true;
                self.workspaces_error = Some(err.to_string());
                self.notices.push(Notice::ConfigError(err.to_string()));
            }
        }
    }

    pub fn restore_workspaces_backup(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        match store.restore_workspaces_backup() {
            Ok(file) => {
                self.workspaces_locked = false;
                self.workspaces_error = None;
                self.apply_workspaces(&file);
                self.restart_watcher();
                self.refresh_all();
            }
            Err(err) => self.notices.push(Notice::ConfigError(err.to_string())),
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
            self.save();
        }
    }

    pub fn set_color(&mut self, id: u64, color: Color) {
        if let Some(at) = self.workspace_index(id) {
            self.workspaces[at].color = color;
            self.save();
        }
    }

    /// Remove a repository from its workspace. The files on disk stay.
    pub fn remove_repo(&mut self, repo: &Path) {
        for workspace in &mut self.workspaces {
            workspace.repos.retain(|path| path != repo);
        }
        self.pinned.remove(repo);
        self.mark_closed(repo);
        self.snapshots.remove(repo);
        self.scan_errors.remove(repo);
        self.save();
        self.restart_watcher();
    }

    /// Delete a category. Repositories move to the first remaining category.
    pub fn delete_workspace(&mut self, id: u64) {
        let Some(at) = self.workspace_index(id) else {
            return;
        };
        let removed = self.workspaces.remove(at);
        if self.workspaces.is_empty() {
            self.default_workspace();
        }
        if let Some(target) = self.workspaces.first_mut() {
            for repo in removed.repos {
                if !target.repos.contains(&repo) {
                    target.repos.push(repo);
                }
            }
        }
        self.save();
    }

    /// Point a registered repository at a new folder.
    pub fn relocate_repo(&mut self, old: &Path, new: PathBuf) {
        for workspace in &mut self.workspaces {
            for repo in &mut workspace.repos {
                if repo == old {
                    *repo = new.clone();
                }
            }
        }
        if self.pinned.remove(old) {
            self.pinned.insert(new.clone());
        }
        self.mark_closed(old);
        self.snapshots.remove(old);
        self.scan_errors.remove(old);
        self.save();
        self.refresh_repo(&new);
        self.restart_watcher();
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
        self.dirs.insert(repo.to_path_buf(), dirs.clone());
        dirs
    }

    /// Nested directories of `repo/rel`, loaded on demand and cached.
    pub fn nested_dirs(&mut self, repo: &Path, rel: &str) -> Vec<String> {
        let key = (repo.to_path_buf(), rel.to_owned());
        if let Some(dirs) = self.nested_dirs.get(&key) {
            return dirs.clone();
        }
        let root = if rel.is_empty() {
            repo.to_path_buf()
        } else {
            repo.join(rel)
        };
        let mut dirs: Vec<String> = std::fs::read_dir(root)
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
        self.nested_dirs.insert(key, dirs.clone());
        dirs
    }

    // ---- cached page data ----
    //
    // Each kind has a "load" step that fills the cache on first use (blocking,
    // once) and a borrow-only getter, so the pages read the data in place and
    // never clone it per frame. Failures cache an empty result instead of
    // retrying the disk every frame.

    fn generation_of(&self, repo: &Path) -> u64 {
        self.read_gen.get(repo).copied().unwrap_or(0)
    }

    fn bump_gen(&mut self, repo: &Path) {
        *self.read_gen.entry(repo.to_path_buf()).or_insert(0) += 1;
    }

    fn spawn_read(&mut self, key: String, work: impl FnOnce() -> ReadResult + Send + 'static) {
        if !self.loading.insert(key.clone()) {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            self.loading.remove(&key);
            self.apply_read(work());
            return;
        };
        let events = Arc::clone(&self.events);
        std::thread::Builder::new()
            .name("elk-read".to_owned())
            .spawn(move || {
                let result = work();
                if let Ok(mut queue) = events.lock() {
                    queue.push(Event::Read(result));
                }
                waker.wake();
            })
            .ok();
    }

    fn apply_read(&mut self, result: ReadResult) {
        match result {
            ReadResult::Diff {
                repo,
                rel,
                side,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("diff:{}:{rel}:{side:?}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                let key = (repo, rel, side);
                match result {
                    Ok(diff) => {
                        self.diff_errors.remove(&key);
                        self.diffs.insert(key.clone(), diff);
                        self.touch_diff(&key);
                    }
                    Err(err) => {
                        self.diff_errors.insert(key, err);
                    }
                }
            }
            ReadResult::History {
                repo,
                generation,
                skip,
                query,
                result,
            } => {
                self.loading.remove(&format!("history:{}", repo.display()));
                if self.generation_of(&repo) != generation
                    || self.history_keys.get(&repo) != Some(&query)
                {
                    return;
                }
                match result {
                    Ok(entries) => {
                        self.history_errors.remove(&repo);
                        if query.reflog || entries.len() < HISTORY_PAGE {
                            self.history_exhausted.insert(repo.clone());
                        }
                        let slot = self.history.entry(repo).or_default();
                        if skip == 0 {
                            *slot = entries;
                        } else {
                            slot.extend(entries);
                        }
                    }
                    Err(err) => {
                        self.history_errors.insert(repo, err);
                    }
                }
            }
            ReadResult::Refs {
                repo,
                generation,
                result,
            } => {
                self.loading.remove(&format!("refs:{}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        self.refs.insert(repo, snapshot);
                    }
                    Err(err) => tracing::warn!("refs {}: {err}", repo.display()),
                }
            }
            ReadResult::CommitDetail {
                repo,
                oid,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("detail:{}:{oid}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(detail) => {
                        self.commit_details.insert((repo, oid), detail);
                    }
                    Err(err) => tracing::warn!("commit {oid}: {err}"),
                }
            }
            ReadResult::CommitDiff {
                repo,
                oid,
                rel,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("cdiff:{}:{oid}:{rel}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(diff) => {
                        self.commit_diffs.insert((repo, oid, rel), diff);
                    }
                    Err(err) => tracing::warn!("commit {oid} diff {rel}: {err}"),
                }
            }
            ReadResult::CommitStats {
                repo,
                oid,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("stats:{}:{oid}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(stats) => {
                        self.commit_stats.insert((repo, oid), stats);
                    }
                    Err(err) => tracing::warn!("commit {oid} stats: {err}"),
                }
            }
            ReadResult::Identity {
                repo,
                generation,
                result,
            } => {
                self.loading.remove(&format!("identity:{}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                self.identities.insert(repo, result);
            }
            ReadResult::Worktrees {
                repo,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("worktrees:{}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                self.worktrees.insert(repo, result);
            }
            ReadResult::ConflictText {
                repo,
                rel,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("conflict:{}:{rel}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                self.conflict_texts.insert((repo, rel), result);
            }
            ReadResult::Compare {
                repo,
                base,
                head,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("compare:{}:{base}:{head}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(info) => {
                        self.compare_alert = Some(format!(
                            "{head} ↑{} ↓{} · {} files",
                            info.ahead,
                            info.behind,
                            info.files.len()
                        ));
                        self.compares.insert((repo, base, head), info);
                    }
                    Err(err) => self.compare_alert = Some(err),
                }
            }
            ReadResult::Blame {
                repo,
                rel,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("blame:{}:{rel}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                match result {
                    Ok(lines) => {
                        self.blame_preview = Some(
                            lines
                                .iter()
                                .take(8)
                                .map(|line| {
                                    format!("{} {}", &line.oid[..line.oid.len().min(7)], line.line)
                                })
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                        self.blames.insert((repo, rel), lines);
                    }
                    Err(err) => self.blame_preview = Some(err),
                }
            }
            ReadResult::LastMessage {
                repo,
                generation,
                result,
            } => {
                self.loading
                    .remove(&format!("last-message:{}", repo.display()));
                if self.generation_of(&repo) != generation {
                    return;
                }
                if let Ok(message) = result {
                    self.last_messages.insert(repo, message);
                }
            }
        }
        self.trim_caches();
    }

    fn touch_diff(&mut self, key: &(PathBuf, String, Side)) {
        self.cache_tick += 1;
        self.diff_used.insert(key.clone(), self.cache_tick);
    }

    fn trim_caches(&mut self) {
        const DIFF_CAP: usize = 64;
        const BYTE_CAP: usize = 16 * 1024 * 1024;
        while self.diffs.len() > DIFF_CAP {
            let Some(oldest) = self
                .diff_used
                .iter()
                .min_by_key(|(_, tick)| *tick)
                .map(|(key, _)| key.clone())
                .or_else(|| self.diffs.keys().next().cloned())
            else {
                break;
            };
            self.diffs.remove(&oldest);
            self.diff_used.remove(&oldest);
        }
        while self.commit_diffs.len() > DIFF_CAP {
            let Some(oldest) = self
                .commit_diff_used
                .iter()
                .min_by_key(|(_, tick)| *tick)
                .map(|(key, _)| key.clone())
                .or_else(|| self.commit_diffs.keys().next().cloned())
            else {
                break;
            };
            self.commit_diffs.remove(&oldest);
            self.commit_diff_used.remove(&oldest);
        }
        loop {
            let bytes: usize = self
                .diffs
                .values()
                .map(|diff| diff.text.len())
                .sum::<usize>()
                + self
                    .commit_diffs
                    .values()
                    .map(|diff| diff.text.len())
                    .sum::<usize>();
            if bytes <= BYTE_CAP {
                break;
            }
            let worktree = self.diff_used.iter().min_by_key(|(_, age)| *age);
            let committed = self.commit_diff_used.iter().min_by_key(|(_, age)| *age);
            match (worktree, committed) {
                (Some((key, _)), None) => {
                    let key = key.clone();
                    self.diffs.remove(&key);
                    self.diff_used.remove(&key);
                }
                (Some((key, a)), Some((_, b))) if a <= b => {
                    let key = key.clone();
                    self.diffs.remove(&key);
                    self.diff_used.remove(&key);
                }
                (_, Some((key, _))) => {
                    let key = key.clone();
                    self.commit_diffs.remove(&key);
                    self.commit_diff_used.remove(&key);
                }
                (None, None) => break,
            }
        }
    }

    /// Computes and caches the diff of one file.
    pub fn load_diff(&mut self, repo: &Path, rel: &str, side: Side) {
        let key = (repo.to_path_buf(), rel.to_owned(), side);
        if self.sample || self.diff_errors.contains_key(&key) {
            return;
        }
        if self.diffs.contains_key(&key) {
            self.touch_diff(&key);
            return;
        }
        let diff_side = match side {
            Side::Staged => read::DiffSide::Staged,
            Side::Unstaged => read::DiffSide::Unstaged,
            Side::Untracked => read::DiffSide::Untracked,
        };
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let rel_owned = rel.to_owned();
        let force = self.force_diffs.contains(&key);
        self.spawn_read(
            format!("diff:{}:{rel}:{side:?}", repo.display()),
            move || ReadResult::Diff {
                result: read::diff_file_limited(&path, Path::new(&rel_owned), diff_side, force)
                    .map_err(|err| err.to_string()),
                repo: path,
                rel: rel_owned,
                side,
                generation,
            },
        );
    }

    /// Reloads a too-large diff after the user asks for it.
    pub fn force_load_diff(&mut self, repo: &Path, rel: &str, side: Side) {
        let key = (repo.to_path_buf(), rel.to_owned(), side);
        self.force_diffs.insert(key.clone());
        self.diffs.remove(&key);
        self.diff_errors.remove(&key);
        self.load_diff(repo, rel, side);
    }

    /// The cached diff of one file, once the load step has run.
    pub fn diff(&self, repo: &Path, rel: &str, side: Side) -> Option<&read::FileDiff> {
        self.diffs.get(&(repo.to_path_buf(), rel.to_owned(), side))
    }

    pub fn diff_error(&self, repo: &Path, rel: &str, side: Side) -> Option<&str> {
        self.diff_errors
            .get(&(repo.to_path_buf(), rel.to_owned(), side))
            .map(String::as_str)
    }

    pub fn load_history(&mut self, repo: &Path, branch: &str, file: &str, reflog: bool) {
        if self.sample {
            return;
        }
        let query = HistoryQuery {
            branch: branch.to_owned(),
            file: file.to_owned(),
            reflog,
        };
        if self.history_keys.get(repo) != Some(&query) {
            self.history.remove(repo);
            self.history_errors.remove(repo);
            self.history_exhausted.remove(repo);
            self.history_keys.insert(repo.to_path_buf(), query);
        }
        if !self.history.contains_key(repo) && !self.history_errors.contains_key(repo) {
            self.load_more_history(repo);
        }
    }

    pub fn load_more_history(&mut self, repo: &Path) {
        if self.sample || self.history_exhausted.contains(repo) {
            return;
        }
        let Some(query) = self.history_keys.get(repo).cloned() else {
            return;
        };
        let skip = self.history.get(repo).map_or(0, Vec::len);
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        self.spawn_read(format!("history:{}", repo.display()), move || {
            let result = if query.reflog {
                read::reflog(&path, HISTORY_PAGE)
            } else if !query.file.is_empty() {
                read::file_history_page(
                    &path,
                    &query.branch,
                    Path::new(&query.file),
                    skip,
                    HISTORY_PAGE,
                )
            } else {
                read::history_from(&path, &query.branch, skip, HISTORY_PAGE)
            };
            ReadResult::History {
                result: result.map_err(|err| err.to_string()),
                repo: path,
                generation,
                skip,
                query,
            }
        });
    }

    pub fn export_workspaces(&self, dest: &Path) -> Result<(), String> {
        let Some(store) = &self.store else {
            return Err("no config store".to_owned());
        };
        std::fs::copy(store.workspaces_path(), dest).map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn import_workspaces(&mut self, src: &Path) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let imported =
            ConfigStore::read_workspaces_file(src).and_then(|file| store.save_workspaces(&file));
        if let Err(err) = imported {
            self.notices
                .push(Notice::ConfigError(format!("import: {err}")));
            return;
        }
        self.reload_workspaces();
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
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        self.spawn_read(format!("refs:{}", repo.display()), move || {
            ReadResult::Refs {
                result: read::refs_snapshot(&path).map_err(|err| err.to_string()),
                repo: path,
                generation,
            }
        });
    }

    /// The cached references, once the load step has run.
    pub fn refs(&self, repo: &Path) -> Option<&RefSnapshot> {
        self.refs.get(repo)
    }

    /// Git identity for the commit panel, cached per repository.
    pub fn identity(&mut self, repo: &Path) -> &str {
        if self.sample {
            return "Sample <sample@elk>";
        }
        if !self.identities.contains_key(repo) {
            self.load_identity(repo);
        }
        self.identities.get(repo).map(String::as_str).unwrap_or("")
    }

    fn load_identity(&mut self, repo: &Path) {
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        self.spawn_read(format!("identity:{}", repo.display()), move || {
            ReadResult::Identity {
                result: read::identity(&path).unwrap_or_default(),
                repo: path,
                generation,
            }
        });
    }

    /// Linked worktrees, cached until the repository is invalidated.
    pub fn worktrees(&mut self, repo: &Path) -> &[elk_core::model::WorktreeInfo] {
        if !self.sample && !self.worktrees.contains_key(repo) {
            self.load_worktrees(repo);
        }
        self.worktrees.get(repo).map(Vec::as_slice).unwrap_or(&[])
    }

    fn load_worktrees(&mut self, repo: &Path) {
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        self.spawn_read(format!("worktrees:{}", repo.display()), move || {
            ReadResult::Worktrees {
                result: read::worktrees_snapshot(&path).unwrap_or_default(),
                repo: path,
                generation,
            }
        });
    }

    pub fn load_conflict_text(&mut self, repo: &Path, rel: &str) {
        let key = (repo.to_path_buf(), rel.to_owned());
        if self.sample || self.conflict_texts.contains_key(&key) {
            return;
        }
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let rel_owned = rel.to_owned();
        self.spawn_read(format!("conflict:{}:{rel}", repo.display()), move || {
            ReadResult::ConflictText {
                result: std::fs::read_to_string(path.join(&rel_owned)).unwrap_or_default(),
                repo: path,
                rel: rel_owned,
                generation,
            }
        });
    }

    pub fn conflict_text(&self, repo: &Path, rel: &str) -> Option<&str> {
        self.conflict_texts
            .get(&(repo.to_path_buf(), rel.to_owned()))
            .map(String::as_str)
    }

    pub fn load_compare(&mut self, repo: &Path, base: &str, head: &str) {
        let key = (repo.to_path_buf(), base.to_owned(), head.to_owned());
        if self.sample || self.compares.contains_key(&key) {
            if let Some(info) = self.compares.get(&key) {
                self.compare_alert = Some(format!(
                    "{head} ↑{} ↓{} · {} files",
                    info.ahead,
                    info.behind,
                    info.files.len()
                ));
            }
            return;
        }
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let base_owned = base.to_owned();
        let head_owned = head.to_owned();
        self.spawn_read(
            format!("compare:{}:{base}:{head}", repo.display()),
            move || ReadResult::Compare {
                result: read::compare_summary(&path, &base_owned, &head_owned)
                    .map_err(|err| err.to_string()),
                repo: path,
                base: base_owned,
                head: head_owned,
                generation,
            },
        );
    }

    pub fn compare(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
    ) -> Option<&elk_core::model::CompareInfo> {
        self.compares
            .get(&(repo.to_path_buf(), base.to_owned(), head.to_owned()))
    }

    pub fn load_blame(&mut self, repo: &Path, rel: &str) {
        let key = (repo.to_path_buf(), rel.to_owned());
        if self.sample || self.blames.contains_key(&key) {
            if let Some(lines) = self.blames.get(&key) {
                self.blame_preview = Some(
                    lines
                        .iter()
                        .take(8)
                        .map(|line| format!("{} {}", &line.oid[..line.oid.len().min(7)], line.line))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            return;
        }
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let rel_owned = rel.to_owned();
        self.spawn_read(format!("blame:{}:{rel}", repo.display()), move || {
            ReadResult::Blame {
                result: read::blame_file(&path, Path::new(&rel_owned))
                    .map_err(|err| err.to_string()),
                repo: path,
                rel: rel_owned,
                generation,
            }
        });
    }

    pub fn load_last_message(&mut self, repo: &Path) {
        if self.sample || self.last_messages.contains_key(repo) {
            return;
        }
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        self.spawn_read(format!("last-message:{}", repo.display()), move || {
            ReadResult::LastMessage {
                result: read::last_commit_message(&path).map_err(|err| err.to_string()),
                repo: path,
                generation,
            }
        });
    }

    pub fn last_message(&self, repo: &Path) -> Option<&str> {
        self.last_messages.get(repo).map(String::as_str)
    }

    pub fn history_state(&self, repo: &Path) -> LoadState<&[CommitEntry]> {
        if let Some(err) = self.history_errors.get(repo) {
            return LoadState::Failed(err.clone());
        }
        if self
            .loading
            .contains(&format!("history:{}", repo.display()))
        {
            return LoadState::Loading;
        }
        match self.history.get(repo) {
            Some(entries) if entries.is_empty() => LoadState::Empty,
            Some(entries) => LoadState::Ready(entries),
            None => LoadState::Idle,
        }
    }

    /// Caches one commit's detail: message, parents and changed files.
    pub fn load_commit_detail(&mut self, repo: &Path, oid: &str) {
        let key = (repo.to_path_buf(), oid.to_owned());
        if self.sample || self.commit_details.contains_key(&key) {
            return;
        }
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let oid_owned = oid.to_owned();
        self.spawn_read(format!("detail:{}:{oid}", repo.display()), move || {
            ReadResult::CommitDetail {
                result: read::commit_detail(&path, &oid_owned).map_err(|err| err.to_string()),
                repo: path,
                oid: oid_owned,
                generation,
            }
        });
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
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let oid_owned = oid.to_owned();
        let rel_owned = rel.to_owned();
        self.spawn_read(format!("cdiff:{}:{oid}:{rel}", repo.display()), move || {
            ReadResult::CommitDiff {
                result: read::diff_commit_file(&path, &oid_owned, Path::new(&rel_owned))
                    .map_err(|err| err.to_string()),
                repo: path,
                oid: oid_owned,
                rel: rel_owned,
                generation,
            }
        });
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
        let generation = self.generation_of(repo);
        let path = repo.to_path_buf();
        let oid_owned = oid.to_owned();
        self.spawn_read(format!("stats:{}:{oid}", repo.display()), move || {
            ReadResult::CommitStats {
                result: read::commit_file_stats(&path, &oid_owned).map_err(|err| err.to_string()),
                repo: path,
                oid: oid_owned,
                generation,
            }
        });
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
        self.diff_errors.retain(|(path, _, _), _| path != repo);
        self.diff_used.retain(|(path, _, _), _| path != repo);
    }

    /// Drops the cached detail data of `repo` so the pages re-read it.
    fn invalidate_repo(&mut self, repo: &Path) {
        self.bump_gen(repo);
        self.invalidate_diffs(repo);
        self.history.remove(repo);
        self.history_errors.remove(repo);
        self.history_exhausted.remove(repo);
        self.refs.remove(repo);
        self.dirs.remove(repo);
        self.identities.remove(repo);
        self.worktrees.remove(repo);
        self.nested_dirs.retain(|(path, _), _| path != repo);
        self.conflict_texts.retain(|(path, _), _| path != repo);
        self.compares.retain(|(path, _, _), _| path != repo);
        self.blames.retain(|(path, _), _| path != repo);
        self.last_messages.remove(repo);
        self.commit_details.retain(|(path, _), _| path != repo);
        self.commit_diffs.retain(|(path, _, _), _| path != repo);
        self.commit_diff_used.retain(|(path, _, _), _| path != repo);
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
            if snapshot.ahead.is_some_and(|n| n > 0) {
                counts.ahead += 1;
            }
            if snapshot.behind.is_some_and(|n| n > 0) {
                counts.behind += 1;
            }
            if snapshot.ahead.is_some_and(|n| n > 0) || snapshot.behind.is_some_and(|n| n > 0) {
                counts.diverged += 1;
            }
            if snapshot.ahead.is_none() {
                counts.no_upstream += 1;
            }
            if snapshot.state.marker().is_some() {
                counts.in_progress += 1;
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

    pub fn open_in_terminal(&self, repo: &Path) -> bool {
        open_external(&self.terminal, repo)
    }

    pub fn open_diff_tool(&self, path: &Path, tool: &str) -> bool {
        open_external(tool, path)
    }

    pub fn load_draft(&self, repo: &Path) -> elk_core::config::CommitDraft {
        self.store
            .as_ref()
            .map(|store| {
                store
                    .load_ui_state()
                    .commit_drafts
                    .get(&repo.to_string_lossy().into_owned())
                    .cloned()
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    pub fn save_draft(&self, repo: &Path, title: &str, body: &str, amend: bool) {
        let Some(store) = &self.store else {
            return;
        };
        let mut state = store.load_ui_state();
        let key = repo.to_string_lossy().into_owned();
        if title.is_empty() && body.is_empty() && !amend {
            state.commit_drafts.remove(&key);
        } else {
            state.commit_drafts.insert(
                key,
                elk_core::config::CommitDraft {
                    title: title.to_owned(),
                    body: body.to_owned(),
                    amend,
                },
            );
        }
        let _ = store.save_ui_state(&state);
    }

    pub fn persist_tabs(&mut self, session: &TabSession) {
        let Some(store) = &self.store else {
            return;
        };
        let mut state = store.load_ui_state();
        state.open_tabs.clone_from(&session.open);
        state.active_tab.clone_from(&session.active);
        state.closed_tabs.clone_from(&session.closed);
        state.tab_order.clone_from(&session.order);
        state.dashboard_open = session.dashboard_open;
        if let Err(err) = store.save_ui_state(&state) {
            self.notices.push(Notice::SaveError(err.to_string()));
        }
    }

    pub fn set_hide_repo_dirs(&mut self, hide: bool) {
        self.hide_repo_dirs = hide;
        if let Some(store) = &self.store {
            let mut state = store.load_ui_state();
            state.hide_repo_dirs = hide;
            let _ = store.save_ui_state(&state);
        }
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
    pub ahead: usize,
    pub behind: usize,
    pub no_upstream: usize,
    pub conflicts: usize,
    pub missing: usize,
    pub in_progress: usize,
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
    let mut parts = split_command(template).into_iter();
    let Some(program) = parts.next() else {
        return false;
    };
    let mut substituted = false;
    let mut args: Vec<_> = parts
        .map(|part| {
            if part.contains("{path}") {
                substituted = true;
                if part == "{path}" {
                    return path.as_os_str().to_owned();
                }
                return part.replace("{path}", &path.to_string_lossy()).into();
            }
            part.into()
        })
        .collect();
    if !substituted {
        args.push(path.as_os_str().to_owned());
    }
    let cwd = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    match std::process::Command::new(program)
        .args(args)
        .current_dir(cwd)
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(err) => {
            tracing::warn!("open external: {err}");
            false
        }
    }
}

fn split_command(command: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote = None::<char>;
    for ch in command.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn color_hex(color: Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (color.r * 255.0).round() as u8,
        (color.g * 255.0).round() as u8,
        (color.b * 255.0).round() as u8
    )
}

fn parse_color(text: &str) -> Option<Color> {
    let hex = text.strip_prefix('#')?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(Color::hex(value))
}

fn parse_icon(name: &str) -> Option<IconName> {
    Some(match name {
        "Folders" => IconName::Folders,
        "Folder" => IconName::Folder,
        "Home" => IconName::Home,
        "Building" => IconName::Building,
        "Code" => IconName::Code,
        "GitBranch" => IconName::GitBranch,
        "Cloud" => IconName::Cloud,
        "Flame" => IconName::Flame,
        "Heart" => IconName::Heart,
        "Star" => IconName::Star,
        "Rocket" => IconName::Rocket,
        "Worktree" => IconName::Worktree,
        _ => return None,
    })
}

/// Opens a file with the platform default application.
pub fn open_path(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "path not found",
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
        TaskKind::PushCommit { .. } => ("重试推送", "Retry push"),
        TaskKind::Stage { .. } => ("暂存", "Stage"),
        TaskKind::Unstage { .. } => ("取消暂存", "Unstage"),
        TaskKind::Discard { .. } => ("丢弃更改", "Discard"),
        TaskKind::Commit { push: true, .. } => ("提交并推送", "Commit and push"),
        TaskKind::Commit { .. } => ("提交", "Commit"),
        TaskKind::SwitchBranch { .. } => ("切换分支", "Switch branch"),
        TaskKind::CreateBranch { .. } => ("新建分支", "Create branch"),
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
        TaskKind::CherryPick { .. } => ("拣选提交", "Cherry-pick"),
        TaskKind::Revert { .. } => ("还原提交", "Revert"),
        TaskKind::Clone { .. } => ("克隆", "Clone"),
        TaskKind::InitRepo => ("初始化仓库", "Init repository"),
        TaskKind::Reset { .. } => ("重置", "Reset"),
    };
    lang.text(zh, en)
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
