//! Task queue and batch semantics (docs/plan/03 "任务队列与批量语义"):
//! bounded concurrency, per-repository write serialization, failure
//! isolation, pre-flight checks and cancellation.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc::Sender};

use crate::cli::{CancelToken, GitCli, OutputLine};
use crate::model::{SubTask, Task, TaskKind, TaskState};
use crate::ops;
use crate::read;

/// Everything the UI needs to render the task panel.
#[derive(Debug, Clone)]
pub enum TaskEvent {
    Created(Task),
    SubState {
        task_id: u64,
        repo: PathBuf,
        state: TaskState,
    },
    Log {
        task_id: u64,
        repo: PathBuf,
        line: String,
    },
    Finished {
        task_id: u64,
    },
}

struct Job {
    task_id: u64,
    repo: PathBuf,
}

struct QueueState {
    tasks: HashMap<u64, Task>,
    order: Vec<u64>,
    jobs: VecDeque<Job>,
    tokens: HashMap<(u64, PathBuf), CancelToken>,
}

struct Shared {
    cli: GitCli,
    tx: Sender<TaskEvent>,
    state: Mutex<QueueState>,
    cond: Condvar,
    repo_locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    next_id: AtomicU64,
    shutdown: std::sync::atomic::AtomicBool,
}

/// Handle used to submit and control tasks; cheap to clone.
#[derive(Clone)]
pub struct TaskQueue {
    shared: Arc<Shared>,
}

impl TaskQueue {
    /// Spawn `concurrency` workers (docs/plan/02: default 3).
    pub fn new(cli: GitCli, concurrency: usize, tx: Sender<TaskEvent>) -> Self {
        let shared = Arc::new(Shared {
            cli,
            tx,
            state: Mutex::new(QueueState {
                tasks: HashMap::new(),
                order: Vec::new(),
                jobs: VecDeque::new(),
                tokens: HashMap::new(),
            }),
            cond: Condvar::new(),
            repo_locks: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            shutdown: std::sync::atomic::AtomicBool::new(false),
        });
        let workers = concurrency.clamp(1, 32);
        for i in 0..workers {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name(format!("elk-task-{i}"))
                .spawn(move || worker_loop(shared))
                .expect("spawn task worker");
        }
        TaskQueue { shared }
    }

    /// Queue `kind` for every repo; one batch task with one subtask per repo.
    pub fn submit(&self, kind: TaskKind, repos: Vec<PathBuf>) -> u64 {
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let task = Task {
            id,
            kind: kind.clone(),
            subtasks: repos
                .iter()
                .map(|repo| SubTask {
                    repo: repo.clone(),
                    state: TaskState::Queued,
                    log: Vec::new(),
                })
                .collect(),
            started_at: None,
            finished_at: None,
        };
        {
            let mut state = self.shared.state.lock().unwrap();
            for repo in &repos {
                state.jobs.push_back(Job {
                    task_id: id,
                    repo: repo.clone(),
                });
                state.tokens.insert((id, repo.clone()), CancelToken::new());
            }
            state.order.push(id);
            state.tasks.insert(id, task.clone());
        }
        let _ = self.shared.tx.send(TaskEvent::Created(task));
        self.shared.cond.notify_all();
        id
    }

    /// Cancel one repository's subtask, or the whole task when `repo` is None.
    /// Pending subtasks are canceled immediately; running ones are killed.
    pub fn cancel(&self, task_id: u64, repo: Option<&Path>) {
        let mut state = self.shared.state.lock().unwrap();
        let repos: Vec<PathBuf> = match repo {
            Some(repo) => vec![repo.to_path_buf()],
            None => state
                .tasks
                .get(&task_id)
                .map(|t| t.subtasks.iter().map(|s| s.repo.clone()).collect())
                .unwrap_or_default(),
        };
        for repo in repos {
            state
                .jobs
                .retain(|job| !(job.task_id == task_id && job.repo == repo));
            if let Some(token) = state.tokens.get(&(task_id, repo.clone())) {
                token.cancel();
            }
            if let Some(task) = state.tasks.get_mut(&task_id)
                && let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == repo)
                && !sub.state.is_finished()
            {
                sub.state = TaskState::Canceled;
                let _ = self.shared.tx.send(TaskEvent::SubState {
                    task_id,
                    repo: repo.clone(),
                    state: TaskState::Canceled,
                });
            }
        }
        drop(state);
        self.maybe_finish(task_id);
    }

    /// Resubmit only the failed / canceled subtasks of a finished task.
    /// Returns the new task id, or None when there is nothing to retry.
    pub fn retry_failed(&self, task_id: u64) -> Option<u64> {
        let (kind, repos) = {
            let state = self.shared.state.lock().unwrap();
            let task = state.tasks.get(&task_id)?;
            let repos: Vec<PathBuf> = task
                .subtasks
                .iter()
                .filter(|s| matches!(s.state, TaskState::Failed(_) | TaskState::Canceled))
                .map(|s| s.repo.clone())
                .collect();
            if repos.is_empty() {
                return None;
            }
            (task.kind.clone(), repos)
        };
        Some(self.submit(kind, repos))
    }

    /// Immutable snapshot of a task for rendering.
    pub fn tasks_snapshot(&self) -> Vec<Task> {
        self.shared
            .state
            .lock()
            .unwrap()
            .tasks
            .values()
            .cloned()
            .collect()
    }

    pub fn task(&self, task_id: u64) -> Option<Task> {
        self.shared
            .state
            .lock()
            .unwrap()
            .tasks
            .get(&task_id)
            .cloned()
    }

    pub fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.cond.notify_all();
    }

    fn maybe_finish(&self, task_id: u64) {
        let finished = {
            let mut state = self.shared.state.lock().unwrap();
            let Some(task) = state.tasks.get_mut(&task_id) else {
                return;
            };
            if !task.subtasks.iter().all(|s| s.state.is_finished()) {
                return;
            }
            task.finished_at = Some(std::time::SystemTime::now());
            state.tokens.retain(|(id, _), _| *id != task_id);
            true
        };
        if finished {
            let _ = self.shared.tx.send(TaskEvent::Finished { task_id });
        }
    }
}

impl Drop for TaskQueue {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap();
            loop {
                if shared.shutdown.load(Ordering::SeqCst) {
                    return;
                }
                match state.jobs.pop_front() {
                    Some(job) => break job,
                    None => {
                        state = shared
                            .cond
                            .wait(state)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
            }
        };

        // Mark running and grab the per-repo write lock (docs/plan/03:
        // writes to the same repository are serialized).
        let (kind, token) = {
            let mut state = shared.state.lock().unwrap();
            let Some(task) = state.tasks.get_mut(&job.task_id) else {
                continue;
            };
            if let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == job.repo) {
                if sub.state == TaskState::Queued {
                    sub.state = TaskState::Running;
                } else {
                    // Canceled while queued.
                    continue;
                }
            } else {
                continue;
            }
            if task.started_at.is_none() {
                task.started_at = Some(std::time::SystemTime::now());
            }
            let kind = task.kind.clone();
            let token = state
                .tokens
                .get(&(job.task_id, job.repo.clone()))
                .cloned()
                .unwrap_or_default();
            let _ = shared.tx.send(TaskEvent::SubState {
                task_id: job.task_id,
                repo: job.repo.clone(),
                state: TaskState::Running,
            });
            (kind, token)
        };

        let repo_lock = {
            let mut locks = shared.repo_locks.lock().unwrap();
            locks
                .entry(job.repo.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = repo_lock.lock();

        if token.is_canceled() {
            set_state(&shared, &job, TaskState::Canceled);
            shared.maybe_finish_local(job.task_id);
            continue;
        }

        let final_state = execute(&shared, &job, &kind, &token);
        set_state(&shared, &job, final_state);
        shared.maybe_finish_local(job.task_id);
    }
}

impl Shared {
    fn maybe_finish_local(self: &Arc<Self>, task_id: u64) {
        let finished = {
            let mut state = self.state.lock().unwrap();
            let Some(task) = state.tasks.get_mut(&task_id) else {
                return;
            };
            if !task.subtasks.iter().all(|s| s.state.is_finished()) {
                return;
            }
            task.finished_at = Some(std::time::SystemTime::now());
            state.tokens.retain(|(id, _), _| *id != task_id);
            true
        };
        if finished {
            let _ = self.tx.send(TaskEvent::Finished { task_id });
        }
    }
}

fn set_state(shared: &Arc<Shared>, job: &Job, state: TaskState) {
    {
        let mut guard = shared.state.lock().unwrap();
        if let Some(task) = guard.tasks.get_mut(&job.task_id)
            && let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == job.repo)
        {
            sub.state = state.clone();
        }
    }
    let _ = shared.tx.send(TaskEvent::SubState {
        task_id: job.task_id,
        repo: job.repo.clone(),
        state,
    });
}

fn execute(shared: &Arc<Shared>, job: &Job, kind: &TaskKind, cancel: &CancelToken) -> TaskState {
    let repo = job.repo.as_path();

    // Pre-flight for pull / merge / rebase (docs/plan/03 "前置检查").
    if matches!(
        kind,
        TaskKind::Pull | TaskKind::Merge { .. } | TaskKind::Rebase { .. }
    ) {
        match read::light_snapshot(repo) {
            Ok(snapshot) => {
                let dirty = snapshot.counts.staged > 0
                    || snapshot.counts.unstaged > 0
                    || snapshot.counts.conflicted > 0;
                let marker = snapshot.state.marker();
                if let Err(reason) = ops::pull_precheck(dirty, marker) {
                    let detail = if reason.detail.is_empty() {
                        reason.key.to_string()
                    } else {
                        format!("{}: {}", reason.key, reason.detail)
                    };
                    return TaskState::Skipped(detail);
                }
            }
            Err(err) => return TaskState::Failed(err.to_string()),
        }
    }

    let cmd = match build_command(shared, repo, kind) {
        Ok(cmd) => cmd,
        Err(state) => return state,
    };

    let mut sink = |line: OutputLine| {
        let _ = shared.tx.send(TaskEvent::Log {
            task_id: job.task_id,
            repo: job.repo.clone(),
            line: line.text,
        });
    };
    let first = shared.cli.run(&cmd, cancel, &mut sink);

    // Batch "same branch everywhere": checkout, creating it when missing.
    if let TaskKind::SwitchBranch {
        name,
        create_from: Some(start),
    } = kind
        && let Err(crate::error::GitCliError::Exit { .. }) = &first
    {
        let create = ops::create_branch(repo, name, Some(start.as_str()));
        return match shared.cli.run(&create, cancel, &mut sink) {
            Ok(_) => TaskState::Success,
            Err(crate::error::GitCliError::Canceled) => TaskState::Canceled,
            Err(err) => TaskState::Failed(err.to_string()),
        };
    }

    match first {
        Ok(_) => {
            // "Use ours/theirs": checkout is followed by `git add` in the
            // same subtask to clear the conflict stages.
            if let TaskKind::ResolveOurs { paths } | TaskKind::ResolveTheirs { paths } = kind {
                let add = ops::mark_resolved(&shared.cli, repo, paths);
                return match shared.cli.run(&add, cancel, &mut sink) {
                    Ok(_) => TaskState::Success,
                    Err(crate::error::GitCliError::Canceled) => TaskState::Canceled,
                    Err(err) => TaskState::Failed(err.to_string()),
                };
            }
            // "Commit & push": push runs in the same subtask so it can never
            // race ahead of the commit (docs/plan/04 commit box).
            if let TaskKind::Commit { push: true, .. } = kind {
                let push_cmd = ops::push(repo, None);
                return match shared.cli.run(&push_cmd, cancel, &mut sink) {
                    Ok(_) => TaskState::Success,
                    Err(crate::error::GitCliError::Canceled) => TaskState::Canceled,
                    Err(err) => TaskState::Failed(err.to_string()),
                };
            }
            TaskState::Success
        }
        Err(crate::error::GitCliError::Canceled) => TaskState::Canceled,
        Err(err) => TaskState::Failed(err.to_string()),
    }
}

fn build_command(
    shared: &Arc<Shared>,
    repo: &Path,
    kind: &TaskKind,
) -> Result<crate::cli::GitCommand, TaskState> {
    let cli = &shared.cli;
    Ok(match kind {
        TaskKind::Fetch => ops::fetch_all(repo),
        TaskKind::Pull => ops::pull_ff_only(repo),
        TaskKind::Push { set_upstream } => {
            let branch = if *set_upstream {
                match read::light_snapshot(repo) {
                    Ok(snapshot) => match snapshot.head {
                        crate::model::HeadState::Branch { name, .. } => Some(name),
                        _ => None,
                    },
                    Err(err) => return Err(TaskState::Failed(err.to_string())),
                }
            } else {
                None
            };
            ops::push(repo, branch.as_deref())
        }
        TaskKind::Stage { paths } => ops::stage(cli, repo, paths),
        TaskKind::Unstage { paths } => ops::unstage(cli, repo, paths),
        TaskKind::Discard { tracked, untracked } => {
            // Untracked removal first: `restore` cannot cover it, and a failure
            // there should not block restoring tracked files.
            if !untracked.is_empty() {
                let clean = ops::discard_untracked(cli, repo, untracked);
                if let Err(err) = shared.cli.run(&clean, &CancelToken::new(), &mut |_| {}) {
                    return Err(TaskState::Failed(err.to_string()));
                }
            }
            if tracked.is_empty() {
                return Err(TaskState::Success);
            }
            ops::discard_tracked(cli, repo, tracked)
        }
        TaskKind::Commit {
            message,
            amend,
            push: _,
        } => ops::commit(repo, message, *amend),
        TaskKind::SwitchBranch {
            name,
            create_from: _,
        } => ops::checkout(repo, name),
        TaskKind::RenameBranch { old, new } => ops::rename_branch(repo, old, new),
        TaskKind::DeleteBranch { name, force } => ops::delete_branch(repo, name, *force),
        TaskKind::Merge { branch } => ops::merge(repo, branch),
        TaskKind::Rebase { upstream } => ops::rebase(repo, upstream),
        TaskKind::SetUpstream { branch, upstream } => ops::set_upstream(repo, branch, upstream),
        TaskKind::CreateTag { name, message } => {
            ops::create_tag(repo, name, message.as_deref(), None)
        }
        TaskKind::DeleteTag { name } => ops::delete_tag(repo, name),
        TaskKind::StashPush { message } => ops::stash_push(repo, message.as_deref()),
        TaskKind::StashPop { index } => ops::stash_pop(repo, *index),
        TaskKind::StashDrop { index } => ops::stash_drop(repo, *index),
        TaskKind::RemoteAdd { name, url } => ops::remote_add(repo, name, url),
        TaskKind::RemoteRemove { name } => ops::remote_remove(repo, name),
        TaskKind::ResolveOurs { paths } => ops::checkout_side(repo, ops::OursOrTheirs::Ours, paths),
        TaskKind::ResolveTheirs { paths } => {
            ops::checkout_side(repo, ops::OursOrTheirs::Theirs, paths)
        }
        TaskKind::MarkResolved { paths } => ops::mark_resolved(cli, repo, paths),
        TaskKind::ConflictContinue => {
            let marker = read::light_snapshot(repo)
                .ok()
                .and_then(|s| s.state.marker().map(str::to_string))
                .unwrap_or_default();
            match ops::conflict_continue(repo, &marker) {
                Some(cmd) => cmd,
                None => return Err(TaskState::Failed("nothing to continue".to_string())),
            }
        }
        TaskKind::ConflictAbort => {
            let marker = read::light_snapshot(repo)
                .ok()
                .and_then(|s| s.state.marker().map(str::to_string))
                .unwrap_or_default();
            match ops::conflict_abort(repo, &marker) {
                Some(cmd) => cmd,
                None => return Err(TaskState::Failed("nothing to abort".to_string())),
            }
        }
        TaskKind::ConflictSkip => ops::conflict_skip(repo),
        TaskKind::StageHunks { patch, reverse } => ops::apply_hunks(repo, patch, *reverse),
        TaskKind::WorktreeAdd { path, branch } => ops::worktree_add(repo, path, branch.as_deref()),
        TaskKind::WorktreeRemove { path } => ops::worktree_remove(repo, path),
        TaskKind::WorktreePrune => ops::worktree_prune(repo),
        TaskKind::SubmoduleUpdate => ops::submodule_update(repo),
    })
}
