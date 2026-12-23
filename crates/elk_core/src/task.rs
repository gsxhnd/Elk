//! Task queue and batch semantics (docs/plan/03 "任务队列与批量语义"):
//! bounded concurrency, per-repository write serialization, failure
//! isolation, pre-flight checks and cancellation.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc::Sender};

use crate::cli::{CancelToken, GitCli, OutputLine};
use crate::model::{SubTask, Task, TaskKind, TaskState, TaskStep};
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
    Finished(Task),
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
    running_repos: HashSet<PathBuf>,
    cli: GitCli,
    concurrency: usize,
    workers: usize,
}

struct Shared {
    tx: Sender<TaskEvent>,
    state: Mutex<QueueState>,
    cond: Condvar,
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
            tx,
            state: Mutex::new(QueueState {
                tasks: HashMap::new(),
                order: Vec::new(),
                jobs: VecDeque::new(),
                tokens: HashMap::new(),
                running_repos: HashSet::new(),
                cli,
                concurrency: 0,
                workers: 0,
            }),
            cond: Condvar::new(),
            next_id: AtomicU64::new(1),
            shutdown: std::sync::atomic::AtomicBool::new(false),
        });
        let queue = TaskQueue { shared };
        queue.reconfigure(None, concurrency);
        queue
    }

    /// Update future jobs without interrupting Git processes already running.
    pub fn reconfigure(&self, cli: Option<GitCli>, concurrency: usize) {
        let concurrency = concurrency.clamp(1, 32);
        let mut state = self.shared.state.lock().unwrap();
        if let Some(cli) = cli {
            state.cli = cli;
        }
        state.concurrency = concurrency;
        while state.workers < concurrency {
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name(format!("elk-task-{}", state.workers))
                .spawn(move || worker_loop(shared))
                .expect("spawn task worker");
            state.workers += 1;
        }
        self.shared.cond.notify_all();
    }

    /// Queue `kind` for every repo; one batch task with one subtask per repo.
    pub fn submit(&self, kind: TaskKind, repos: Vec<PathBuf>) -> u64 {
        let mut seen = HashSet::new();
        let repos: Vec<_> = repos
            .into_iter()
            .filter(|repo| seen.insert(repo.clone()))
            .collect();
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
                    steps: Vec::new(),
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
            let _ = self.shared.tx.send(TaskEvent::Created(task));
        }
        self.shared.cond.notify_all();
        id
    }

    /// Cancel one repository's subtask, or the whole task when `repo` is None.
    /// Pending subtasks are canceled immediately; running ones enter Canceling
    /// until the git process exits.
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
            if let Some(token) = state.tokens.get(&(task_id, repo.clone())) {
                token.cancel();
            }
            let running = state.running_repos.contains(&repo)
                && state.tasks.get(&task_id).is_some_and(|task| {
                    task.subtasks.iter().any(|sub| {
                        sub.repo == repo
                            && matches!(sub.state, TaskState::Running | TaskState::Canceling)
                    })
                });
            if running {
                if let Some(task) = state.tasks.get_mut(&task_id)
                    && let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == repo)
                    && !sub.state.is_finished()
                {
                    sub.state = TaskState::Canceling;
                    let _ = self.shared.tx.send(TaskEvent::SubState {
                        task_id,
                        repo: repo.clone(),
                        state: TaskState::Canceling,
                    });
                }
            } else {
                state
                    .jobs
                    .retain(|job| !(job.task_id == task_id && job.repo == repo));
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
        }
        drop(state);
        self.maybe_finish(task_id);
    }

    /// Resubmit only the failed / canceled subtasks of a finished task.
    /// Composite commit-and-push retries only the unfinished step.
    /// Returns the new task id, or None when there is nothing to retry.
    pub fn retry_failed(&self, task_id: u64) -> Option<u64> {
        let retries = {
            let state = self.shared.state.lock().unwrap();
            let task = state.tasks.get(&task_id)?;
            task.finished_at?;
            let mut retries: Vec<(TaskKind, PathBuf)> = Vec::new();
            for sub in &task.subtasks {
                if !matches!(sub.state, TaskState::Failed(_) | TaskState::Canceled) {
                    continue;
                }
                if let Some(kind) = retry_kind(&task.kind, sub) {
                    retries.push((kind, sub.repo.clone()));
                }
            }
            retries
        };
        if retries.is_empty() {
            return None;
        }
        let mut last = None;
        let mut grouped: Vec<(TaskKind, Vec<PathBuf>)> = Vec::new();
        for (kind, repo) in retries {
            if let Some((_, repos)) = grouped.iter_mut().find(|(existing, _)| existing == &kind) {
                repos.push(repo);
            } else {
                grouped.push((kind, vec![repo]));
            }
        }
        for (kind, repos) in grouped {
            last = Some(self.submit(kind, repos));
        }
        last
    }

    /// Drop finished tasks from the queue so the panel stays in sync.
    pub fn clear_finished(&self, ids: &HashSet<u64>) {
        let mut state = self.shared.state.lock().unwrap();
        let finished: Vec<u64> = state
            .tasks
            .iter()
            .filter(|(id, task)| ids.contains(id) && task.finished_at.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in finished {
            state.tasks.remove(&id);
            state.order.retain(|existing| *existing != id);
            state.tokens.retain(|(task_id, _), _| *task_id != id);
        }
    }

    /// Immutable snapshot of a task for rendering.
    pub fn tasks_snapshot(&self) -> Vec<Task> {
        let state = self.shared.state.lock().unwrap();
        state
            .order
            .iter()
            .filter_map(|id| state.tasks.get(id).cloned())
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
        let state = self.shared.state.lock().unwrap();
        self.shared.shutdown.store(true, Ordering::SeqCst);
        for token in state.tokens.values() {
            token.cancel();
        }
        self.shared.cond.notify_all();
    }

    fn maybe_finish(&self, task_id: u64) {
        self.shared.maybe_finish_local(task_id);
    }
}

impl Drop for TaskQueue {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Whether the finished task has any steps that can be retried without asking again.
pub fn can_retry(task: &Task) -> bool {
    task.finished_at.is_some()
        && task.subtasks.iter().any(|sub| {
            matches!(sub.state, TaskState::Failed(_) | TaskState::Canceled)
                && retry_kind(&task.kind, sub).is_some()
        })
}

fn retry_kind(kind: &TaskKind, sub: &SubTask) -> Option<TaskKind> {
    match kind {
        TaskKind::Commit { push: true, .. } => {
            let commit = sub.steps.iter().find(|step| {
                step.key == "commit" && step.state == TaskState::Success && !step.detail.is_empty()
            })?;
            let reference = sub.steps.iter().find(|step| step.key == "commit-ref")?;
            Some(TaskKind::PushCommit {
                reference: reference.detail.clone(),
                oid: commit.detail.clone(),
            })
        }
        // Let the user confirm the current branch and staged changes before trying again.
        TaskKind::Commit { .. } | TaskKind::Discard { .. } | TaskKind::Reset { .. } => None,
        _ => Some(kind.clone()),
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
                if state.running_repos.len() < state.concurrency
                    && let Some(job) = take_ready_job(&mut state)
                {
                    state.running_repos.insert(job.repo.clone());
                    break job;
                }
                state = shared
                    .cond
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };

        let (kind, token, cli) = {
            let mut state = shared.state.lock().unwrap();
            let Some(task) = state.tasks.get_mut(&job.task_id) else {
                state.running_repos.remove(&job.repo);
                shared.cond.notify_all();
                continue;
            };
            if let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == job.repo) {
                if sub.state == TaskState::Queued {
                    sub.state = TaskState::Running;
                } else {
                    state.running_repos.remove(&job.repo);
                    shared.cond.notify_all();
                    continue;
                }
            } else {
                state.running_repos.remove(&job.repo);
                shared.cond.notify_all();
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
            (kind, token, state.cli.clone())
        };

        if token.is_canceled() {
            set_state(&shared, &job, TaskState::Canceled);
            finish_job(&shared, &job);
            continue;
        }

        let final_state = execute(&shared, &job, &cli, &kind, &token);
        let final_state = if token.is_canceled() && !matches!(final_state, TaskState::Success) {
            TaskState::Canceled
        } else {
            final_state
        };
        set_state(&shared, &job, final_state);
        finish_job(&shared, &job);
    }
}

fn take_ready_job(state: &mut QueueState) -> Option<Job> {
    let at = state
        .jobs
        .iter()
        .position(|job| !state.running_repos.contains(&job.repo))?;
    state.jobs.remove(at)
}

fn finish_job(shared: &Arc<Shared>, job: &Job) {
    {
        let mut state = shared.state.lock().unwrap();
        state.running_repos.remove(&job.repo);
    }
    shared.cond.notify_all();
    shared.maybe_finish_local(job.task_id);
}

impl Shared {
    fn maybe_finish_local(&self, task_id: u64) {
        let mut state = self.state.lock().unwrap();
        let Some(task) = state.tasks.get_mut(&task_id) else {
            return;
        };
        if task.finished_at.is_some() || !task.subtasks.iter().all(|sub| sub.state.is_finished()) {
            return;
        }
        task.finished_at = Some(std::time::SystemTime::now());
        let _ = self.tx.send(TaskEvent::Finished(task.clone()));
        state.tokens.retain(|(id, _), _| *id != task_id);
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

fn set_step(shared: &Arc<Shared>, job: &Job, key: &str, state: TaskState, detail: String) {
    let mut guard = shared.state.lock().unwrap();
    if let Some(task) = guard.tasks.get_mut(&job.task_id)
        && let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == job.repo)
    {
        if let Some(step) = sub.steps.iter_mut().find(|step| step.key == key) {
            step.state = state;
            step.detail = detail;
        } else {
            sub.steps.push(TaskStep {
                key: key.to_owned(),
                state,
                detail,
            });
        }
    }
}

fn append_log(shared: &Arc<Shared>, job: &Job, line: String) {
    let line = redact(&line);
    {
        let mut guard = shared.state.lock().unwrap();
        if let Some(task) = guard.tasks.get_mut(&job.task_id)
            && let Some(sub) = task.subtasks.iter_mut().find(|s| s.repo == job.repo)
        {
            sub.log.push(line.clone());
        }
    }
    let _ = shared.tx.send(TaskEvent::Log {
        task_id: job.task_id,
        repo: job.repo.clone(),
        line,
    });
}

fn redact(line: &str) -> String {
    let mut out = line.to_owned();
    if let Some(at) = out.find("://")
        && let Some(rest) = out.get(at + 3..)
        && let Some(colon) = rest.find(':')
        && let Some(at_sign) = rest.find('@')
        && colon < at_sign
    {
        let start = at + 3 + colon + 1;
        let end = at + 3 + at_sign;
        if start < end && end <= out.len() {
            out.replace_range(start..end, "***");
        }
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
        if let Some(at) = out.find(prefix) {
            let end = out[at..]
                .find(|c: char| c.is_whitespace())
                .map(|n| at + n)
                .unwrap_or(out.len());
            out.replace_range(at..end, "***");
        }
    }
    out
}

fn run_cmd(
    shared: &Arc<Shared>,
    job: &Job,
    cli: &GitCli,
    cmd: &crate::cli::GitCommand,
    cancel: &CancelToken,
) -> Result<crate::cli::CommandResult, crate::error::GitCliError> {
    let mut sink = |line: OutputLine| {
        append_log(shared, job, line.text);
    };
    cli.run(cmd, cancel, &mut sink)
}

fn cli_state(err: crate::error::GitCliError) -> TaskState {
    match err {
        crate::error::GitCliError::Canceled => TaskState::Canceled,
        err => TaskState::Failed(redact(&err.to_string())),
    }
}

fn execute(
    shared: &Arc<Shared>,
    job: &Job,
    cli: &GitCli,
    kind: &TaskKind,
    cancel: &CancelToken,
) -> TaskState {
    let repo = job.repo.as_path();

    if matches!(
        kind,
        TaskKind::Pull
            | TaskKind::Merge { .. }
            | TaskKind::Rebase { .. }
            | TaskKind::CherryPick { .. }
            | TaskKind::Revert { .. }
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

    if let TaskKind::Discard { tracked, untracked } = kind {
        if !untracked.is_empty()
            && let Err(err) = ops::trash_untracked(repo, untracked)
        {
            return TaskState::Failed(err);
        }
        if tracked.is_empty() {
            return TaskState::Success;
        }
        let cmd = ops::discard_tracked(cli, repo, tracked);
        return match run_cmd(shared, job, cli, &cmd, cancel) {
            Ok(_) => TaskState::Success,
            Err(err) => cli_state(err),
        };
    }

    if let TaskKind::MarkResolved { paths } = kind {
        for path in paths {
            if ops::has_conflict_markers(repo, path) {
                return TaskState::Failed(format!(
                    "{} still contains conflict markers",
                    path.display()
                ));
            }
        }
    }

    if let TaskKind::Commit {
        message,
        amend,
        push,
        signoff,
        branch,
    } = kind
    {
        if let Some(branch) = branch {
            let create = ops::create_branch(repo, branch, None);
            let state = run_cmd(shared, job, cli, &create, cancel)
                .map_or_else(cli_state, |_| TaskState::Success);
            set_step(shared, job, "branch", state.clone(), branch.clone());
            if state != TaskState::Success {
                return state;
            }
        }
        let commit = ops::commit_with(repo, message, *amend, *signoff);
        return execute_commit(shared, job, cli, &commit, *push, cancel);
    }

    let cmd = match build_command(cli, repo, kind) {
        Ok(cmd) => cmd,
        Err(state) => return state,
    };

    let first = run_cmd(shared, job, cli, &cmd, cancel);

    if let TaskKind::SwitchBranch {
        name,
        create_from: Some(start),
    } = kind
        && let Err(crate::error::GitCliError::Exit { .. }) = &first
    {
        let create = ops::create_branch(repo, name, Some(start.as_str()));
        return match run_cmd(shared, job, cli, &create, cancel) {
            Ok(_) => TaskState::Success,
            Err(err) => cli_state(err),
        };
    }

    match first {
        Ok(_) => {
            if let TaskKind::ResolveOurs { paths } | TaskKind::ResolveTheirs { paths } = kind {
                let add = ops::mark_resolved(cli, repo, paths);
                return match run_cmd(shared, job, cli, &add, cancel) {
                    Ok(_) => TaskState::Success,
                    Err(err) => cli_state(err),
                };
            }
            TaskState::Success
        }
        Err(err) => cli_state(err),
    }
}

fn execute_commit(
    shared: &Arc<Shared>,
    job: &Job,
    cli: &GitCli,
    cmd: &crate::cli::GitCommand,
    push: bool,
    cancel: &CancelToken,
) -> TaskState {
    let repo = job.repo.as_path();
    match run_cmd(shared, job, cli, cmd, cancel) {
        Ok(_) => {
            let head = current_head(repo);
            let oid = head
                .as_ref()
                .map(|(_, oid)| oid.clone())
                .unwrap_or_default();
            set_step(shared, job, "commit", TaskState::Success, oid);
            if let Some((reference, _)) = head {
                set_step(shared, job, "commit-ref", TaskState::Success, reference);
            }
        }
        Err(err) => {
            let state = cli_state(err);
            set_step(
                shared,
                job,
                "commit",
                state.clone(),
                match &state {
                    TaskState::Failed(reason) => reason.clone(),
                    _ => String::new(),
                },
            );
            return state;
        }
    }
    if !push {
        return TaskState::Success;
    }
    let push_cmd = push_command(repo, true);
    match run_cmd(shared, job, cli, &push_cmd, cancel) {
        Ok(_) => {
            set_step(shared, job, "push", TaskState::Success, String::new());
            TaskState::Success
        }
        Err(err) => {
            let state = cli_state(err);
            set_step(
                shared,
                job,
                "push",
                state.clone(),
                match &state {
                    TaskState::Failed(reason) => reason.clone(),
                    _ => String::new(),
                },
            );
            state
        }
    }
}

fn current_head(repo: &Path) -> Option<(String, String)> {
    let repo = read::open_repo(repo).ok()?;
    let head = repo.head().ok()?;
    Some((head.name().ok()?.to_owned(), head.target()?.to_string()))
}

fn push_command(repo: &Path, set_upstream_if_missing: bool) -> crate::cli::GitCommand {
    let branch = set_upstream_if_missing
        .then(|| read::light_snapshot(repo).ok())
        .flatten()
        .and_then(|snapshot| match snapshot.head {
            crate::model::HeadState::Branch {
                name,
                upstream: None,
            } => Some(name),
            _ => None,
        });
    ops::push(repo, branch.as_deref())
}

fn build_command(
    cli: &GitCli,
    repo: &Path,
    kind: &TaskKind,
) -> Result<crate::cli::GitCommand, TaskState> {
    Ok(match kind {
        TaskKind::Fetch => ops::fetch_all(repo),
        TaskKind::Pull => ops::pull_ff_only(repo),
        TaskKind::Push { set_upstream } => push_command(repo, *set_upstream),
        TaskKind::PushCommit { reference, oid } => {
            if !current_head(repo).is_some_and(|(head, tip)| head == *reference && tip == *oid) {
                return Err(TaskState::Skipped(
                    "HEAD changed since the commit; review the branch before pushing".to_owned(),
                ));
            }
            push_command(repo, true)
        }
        TaskKind::Stage { paths } => ops::stage(cli, repo, paths),
        TaskKind::Unstage { paths } => ops::unstage(cli, repo, paths),
        TaskKind::Discard { .. } => {
            return Err(TaskState::Failed("discard handled separately".to_string()));
        }
        TaskKind::Commit { .. } => {
            return Err(TaskState::Failed("commit handled separately".to_string()));
        }
        TaskKind::SwitchBranch {
            name,
            create_from: _,
        } => ops::checkout(repo, name),
        TaskKind::CreateBranch { name, start } => {
            ops::create_branch(repo, name, (!start.is_empty()).then_some(start.as_str()))
        }
        TaskKind::RenameBranch { old, new } => ops::rename_branch(repo, old, new),
        TaskKind::DeleteBranch { name, force } => ops::delete_branch(repo, name, *force),
        TaskKind::Merge { branch } => ops::merge(repo, branch),
        TaskKind::Rebase { upstream } => ops::rebase(repo, upstream),
        TaskKind::SetUpstream { branch, upstream } => ops::set_upstream(repo, branch, upstream),
        TaskKind::CreateTag {
            name,
            message,
            target,
        } => ops::create_tag(repo, name, message.as_deref(), target.as_deref()),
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
        TaskKind::CherryPick { oid } => ops::cherry_pick(repo, oid),
        TaskKind::Revert { oid } => ops::revert_commit(repo, oid),
        TaskKind::Clone { url, dest } => ops::clone_repo(url, dest),
        TaskKind::InitRepo => ops::init_repo(repo),
        TaskKind::Reset { oid, mode } => ops::reset(repo, oid, mode),
    })
}
