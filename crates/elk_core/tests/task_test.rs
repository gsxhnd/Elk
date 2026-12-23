//! Task queue semantics (docs/plan/02 "测试策略" core·task): batch execution,
//! failure isolation, pre-flight skips, retry and cancellation.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::Fixture;
use elk_core::cli::GitCli;
use elk_core::model::{TaskKind, TaskState};
use elk_core::read;
use elk_core::task::TaskQueue;

fn cli() -> GitCli {
    GitCli::detect("").expect("git on PATH")
}

fn collect_queue(
    concurrency: usize,
) -> (
    TaskQueue,
    std::sync::mpsc::Receiver<elk_core::task::TaskEvent>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    (TaskQueue::new(cli(), concurrency, tx), rx)
}

fn wait_finished(queue: &TaskQueue, id: u64, timeout: Duration) -> elk_core::model::Task {
    let deadline = Instant::now() + timeout;
    loop {
        let task = queue.task(id).expect("task exists");
        if task.finished_at.is_some() {
            return task;
        }
        assert!(
            Instant::now() < deadline,
            "task {id} did not finish: {task:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn batch_fetch_success_and_failure_isolation() {
    let fixture = Fixture::new();
    let mut good = Vec::new();
    for name in ["r1", "r2", "r3"] {
        let repo = fixture.init_repo(name);
        let remote = fixture.init_remote(&format!("{name}.git"));
        fixture.git_in(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        good.push(repo);
    }
    let (queue, _rx) = collect_queue(3);
    let mut repos = good.clone();
    repos.push(PathBuf::from("/no/such/repo"));

    let id = queue.submit(TaskKind::Fetch, repos);
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    let counts = task.counts();
    assert_eq!(counts.success, 3, "three good repos fetch: {task:?}");
    assert_eq!(counts.failed, 1, "one bad repo fails: {task:?}");
    assert!(matches!(task.state(), TaskState::Failed(_)));

    for repo in &good {
        assert!(
            read::light_snapshot(repo).unwrap().last_fetched.is_some(),
            "FETCH_HEAD written for {}",
            repo.display()
        );
    }
}

#[test]
fn dirty_and_mid_state_pulls_are_skipped() {
    let fixture = Fixture::new();
    let remote = fixture.init_remote("origin.git");
    let origin = fixture.init_repo("origin");
    fixture.git_in(
        &origin,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fixture.write(&origin, "f.txt", "base\n");
    fixture.commit(&origin, "init");
    fixture.git_in(&origin, &["push", "-q", "-u", "origin", "main"]);

    // Clone A: dirty -> skipped.
    let clone_a = fixture.path("clone-a");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            clone_a.to_str().unwrap(),
        ],
    );
    fixture.git_in(&clone_a, &["config", "user.name", "Elk Test"]);
    fixture.git_in(&clone_a, &["config", "user.email", "elk@test.local"]);
    fixture.write(&clone_a, "f.txt", "dirty\n");

    // Clone B: clean -> pulled.
    let clone_b = fixture.path("clone-b");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            clone_b.to_str().unwrap(),
        ],
    );
    fixture.git_in(&clone_b, &["config", "user.name", "Elk Test"]);
    fixture.git_in(&clone_b, &["config", "user.email", "elk@test.local"]);

    // Clone C: mid-merge -> skipped.
    let clone_c = fixture.path("clone-c");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            clone_c.to_str().unwrap(),
        ],
    );
    fixture.git_in(&clone_c, &["config", "user.name", "Elk Test"]);
    fixture.git_in(&clone_c, &["config", "user.email", "elk@test.local"]);
    fixture.git_in(&clone_c, &["checkout", "-q", "-b", "feature"]);
    fixture.write(&clone_c, "f.txt", "feature\n");
    fixture.commit(&clone_c, "feature change");
    fixture.git_in(&clone_c, &["checkout", "-q", "main"]);
    fixture.write(&clone_c, "f.txt", "main\n");
    fixture.commit(&clone_c, "main change");
    let (ok, _) = fixture.git_in_allow_fail(&clone_c, &["merge", "feature"]);
    assert!(!ok);

    // Remote advances once for all clones.
    fixture.write(&origin, "g.txt", "new\n");
    fixture.commit(&origin, "add g");
    fixture.git_in(&origin, &["push", "-q", "origin", "main"]);

    let (queue, _rx) = collect_queue(3);
    let id = queue.submit(
        TaskKind::Pull,
        vec![clone_a.clone(), clone_b.clone(), clone_c.clone()],
    );
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    let by_repo = |repo: &PathBuf| {
        task.subtasks
            .iter()
            .find(|s| s.repo == *repo)
            .map(|s| s.state.clone())
            .unwrap()
    };
    match by_repo(&clone_a) {
        TaskState::Skipped(reason) => assert!(reason.contains("skip.dirty"), "{reason}"),
        other => panic!("clone-a should be skipped: {other:?}"),
    }
    match by_repo(&clone_c) {
        TaskState::Skipped(reason) => assert!(reason.contains("skip.state"), "{reason}"),
        other => panic!("clone-c should be skipped: {other:?}"),
    }
    assert_eq!(by_repo(&clone_b), TaskState::Success);

    // The clean clone actually fast-forwarded.
    let snapshot = read::light_snapshot(&clone_b).unwrap();
    assert_eq!(snapshot.last_commit.unwrap().summary, "add g");
}

#[test]
fn retry_failed_resubmits_only_failures() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("retry");
    let remote = fixture.init_remote("retry.git");
    fixture.git_in(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    let (queue, _rx) = collect_queue(2);
    let id = queue.submit(
        TaskKind::Fetch,
        vec![repo.clone(), PathBuf::from("/no/such/repo")],
    );
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    assert_eq!(task.counts().failed, 1);

    let retry_id = queue.retry_failed(id).expect("retry exists");
    let retry = wait_finished(&queue, retry_id, Duration::from_secs(30));
    assert_eq!(retry.subtasks.len(), 1);
    assert_eq!(retry.subtasks[0].repo, PathBuf::from("/no/such/repo"));
    assert!(matches!(retry.subtasks[0].state, TaskState::Failed(_)));

    // Nothing left to retry after a successful run.
    let ok_id = queue.submit(TaskKind::Fetch, vec![repo]);
    wait_finished(&queue, ok_id, Duration::from_secs(30));
    assert!(queue.retry_failed(ok_id).is_none());
}

#[test]
fn cancel_kills_running_commit_hook() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("cancel");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");

    // Hook sleeps long enough that the commit is guaranteed to be running.
    let hook = repo.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nsleep 30\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fixture.write(&repo, "a.txt", "two\n");
    let (queue, _rx) = collect_queue(1);
    let id = queue.submit(
        TaskKind::Commit {
            message: "should be canceled".to_string(),
            amend: false,
            push: false,
            signoff: false,
            branch: None,
        },
        vec![repo.clone()],
    );

    // Wait until the subtask is actually running (hook sleeping).
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let task = queue.task(id).unwrap();
        if task.subtasks[0].state == TaskState::Running {
            break;
        }
        assert!(Instant::now() < deadline, "commit never started");
        std::thread::sleep(Duration::from_millis(10));
    }

    queue.cancel(id, Some(&repo));
    let task = wait_finished(&queue, id, Duration::from_secs(15));
    assert_eq!(task.subtasks[0].state, TaskState::Canceled);

    // The commit must not have happened.
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.last_commit.unwrap().summary, "init");
}

#[test]
fn batch_same_branch_creates_or_checks_out() {
    let fixture = Fixture::new();
    // repo A already has "release"; repo B does not.
    let a = fixture.init_repo("has-branch");
    fixture.write(&a, "a.txt", "a\n");
    fixture.commit(&a, "init a");
    fixture.git_in(&a, &["branch", "release"]);

    let b = fixture.init_repo("no-branch");
    fixture.write(&b, "b.txt", "b\n");
    fixture.commit(&b, "init b");

    let (queue, _rx) = collect_queue(2);
    let id = queue.submit(
        TaskKind::SwitchBranch {
            name: "release".to_string(),
            create_from: Some(String::new()), // create from HEAD when missing
        },
        vec![a.clone(), b.clone()],
    );
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    assert_eq!(task.counts().success, 2, "{task:?}");

    for repo in [&a, &b] {
        let snapshot = read::light_snapshot(repo).unwrap();
        assert_eq!(
            snapshot.head,
            elk_core::model::HeadState::Branch {
                name: "release".to_string(),
                upstream: None
            },
            "repo {} should be on release",
            repo.display()
        );
    }
}

#[test]
fn batch_tag_and_reference_ops() {
    let fixture = Fixture::new();
    let a = fixture.init_repo("tag-a");
    fixture.write(&a, "a.txt", "a\n");
    fixture.commit(&a, "init a");
    let b = fixture.init_repo("tag-b");
    fixture.write(&b, "b.txt", "b\n");
    fixture.commit(&b, "init b");

    let (queue, _rx) = collect_queue(2);

    // Batch tag both repos with an annotated tag.
    let id = queue.submit(
        TaskKind::CreateTag {
            name: "v1.0".to_string(),
            message: Some("release 1.0".to_string()),
            target: None,
        },
        vec![a.clone(), b.clone()],
    );
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    assert_eq!(task.counts().success, 2, "{task:?}");
    for repo in [&a, &b] {
        let refs = read::refs_snapshot(repo).unwrap();
        let tag = refs.tags.iter().find(|t| t.name == "v1.0").unwrap();
        assert!(tag.annotated);
    }

    // Branch rename + delete through the queue.
    let id = queue.submit(
        TaskKind::RenameBranch {
            old: "main".to_string(),
            new: "trunk".to_string(),
        },
        vec![a.clone()],
    );
    wait_finished(&queue, id, Duration::from_secs(30));
    let refs = read::refs_snapshot(&a).unwrap();
    assert!(refs.local_branches.iter().any(|b| b.name == "trunk"));
    assert!(!refs.local_branches.iter().any(|b| b.name == "main"));

    // Delete the tag again.
    let id = queue.submit(
        TaskKind::DeleteTag {
            name: "v1.0".to_string(),
        },
        vec![a.clone()],
    );
    wait_finished(&queue, id, Duration::from_secs(30));
    let refs = read::refs_snapshot(&a).unwrap();
    assert!(!refs.tags.iter().any(|t| t.name == "v1.0"));
}

#[test]
fn merge_on_dirty_repo_is_skipped() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("merge-skip");
    fixture.write(&repo, "a.txt", "a\n");
    fixture.commit(&repo, "init");
    fixture.git_in(&repo, &["branch", "side"]);
    fixture.write(&repo, "a.txt", "dirty\n");

    let (queue, _rx) = collect_queue(1);
    let id = queue.submit(
        TaskKind::Merge {
            branch: "side".to_string(),
        },
        vec![repo.clone()],
    );
    let task = wait_finished(&queue, id, Duration::from_secs(30));
    match &task.subtasks[0].state {
        TaskState::Skipped(reason) => assert!(reason.contains("skip.dirty"), "{reason}"),
        other => panic!("merge should be skipped: {other:?}"),
    }
}

#[test]
fn stash_push_pop_roundtrip() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("stash");
    fixture.write(&repo, "a.txt", "a\n");
    fixture.commit(&repo, "init");

    let (queue, _rx) = collect_queue(1);
    fixture.write(&repo, "a.txt", "stashed\n");
    let id = queue.submit(
        TaskKind::StashPush {
            message: Some("wip".to_string()),
        },
        vec![repo.clone()],
    );
    wait_finished(&queue, id, Duration::from_secs(30));
    let status = read::full_status(&repo).unwrap();
    assert!(status.is_clean(), "worktree clean after stash");
    let refs = read::refs_snapshot(&repo).unwrap();
    assert_eq!(refs.stashes.len(), 1);

    let id = queue.submit(TaskKind::StashPop { index: 0 }, vec![repo.clone()]);
    wait_finished(&queue, id, Duration::from_secs(30));
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.unstaged.len(), 1, "change restored from stash");
    let refs = read::refs_snapshot(&repo).unwrap();
    assert!(refs.stashes.is_empty());
}
#[test]
fn per_repo_writes_are_serialized() {
    // Two identical stage tasks on the same repo run back-to-back without
    // interfering (second one sees the first's result).
    let fixture = Fixture::new();
    let repo = fixture.init_repo("serial");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");
    fixture.write(&repo, "a.txt", "two\n");

    let (queue, _rx) = collect_queue(4);
    let id1 = queue.submit(
        TaskKind::Stage {
            paths: vec![PathBuf::from("a.txt")],
        },
        vec![repo.clone()],
    );
    let id2 = queue.submit(
        TaskKind::Stage {
            paths: vec![PathBuf::from("a.txt")],
        },
        vec![repo.clone()],
    );
    wait_finished(&queue, id1, Duration::from_secs(15));
    wait_finished(&queue, id2, Duration::from_secs(15));
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.staged.len(), 1);
}

#[test]
fn commit_on_new_branch_does_not_advance_the_original_branch() {
    let fixture = Fixture::new();
    let repo = common::clean_repo(&fixture, "commit-on-branch");
    let original = fixture.git_in(&repo, &["rev-parse", "main"]);
    fixture.write(&repo, "new.txt", "work\n");
    fixture.git_in(&repo, &["add", "new.txt"]);

    let (queue, _rx) = collect_queue(2);
    let task = queue.submit(
        TaskKind::Commit {
            message: "New work".into(),
            amend: false,
            push: false,
            signoff: false,
            branch: Some("feature/new-work".into()),
        },
        vec![repo.clone()],
    );
    assert_eq!(
        wait_finished(&queue, task, Duration::from_secs(5)).state(),
        TaskState::Success
    );
    assert_eq!(fixture.git_in(&repo, &["rev-parse", "main"]), original);
    assert_eq!(
        fixture.git_in(&repo, &["branch", "--show-current"]).trim(),
        "feature/new-work"
    );
    assert_eq!(
        fixture.git_in(&repo, &["log", "-1", "--format=%s"]).trim(),
        "New work"
    );
}

#[test]
fn failed_push_retries_only_the_original_commit_without_committing_staged_changes() {
    let fixture = Fixture::new();
    let repo = common::clean_repo(&fixture, "commit-push");
    fixture.write(&repo, "first.txt", "first\n");
    fixture.git_in(&repo, &["add", "first.txt"]);
    let (queue, _rx) = collect_queue(1);
    let task = queue.submit(
        TaskKind::Commit {
            message: "First".into(),
            amend: false,
            push: true,
            signoff: false,
            branch: None,
        },
        vec![repo.clone()],
    );
    assert!(matches!(
        wait_finished(&queue, task, Duration::from_secs(5)).state(),
        TaskState::Failed(_)
    ));
    let committed = fixture.git_in(&repo, &["rev-parse", "HEAD"]);
    fixture.write(&repo, "later.txt", "later\n");
    fixture.git_in(&repo, &["add", "later.txt"]);
    let remote = fixture.init_remote("origin.git");
    fixture.git_in(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );

    let retry = queue.retry_failed(task).unwrap();
    assert_eq!(
        wait_finished(&queue, retry, Duration::from_secs(5)).state(),
        TaskState::Success
    );
    assert_eq!(fixture.git_in(&repo, &["rev-parse", "HEAD"]), committed);
    assert_eq!(fixture.git_in(&remote, &["rev-parse", "main"]), committed);
    assert_eq!(
        fixture
            .git_in(&repo, &["diff", "--cached", "--name-only"])
            .trim(),
        "later.txt"
    );

    fixture.git_in(&repo, &["switch", "-c", "unrelated"]);
    let retry = queue.retry_failed(task).unwrap();
    assert!(matches!(
        wait_finished(&queue, retry, Duration::from_secs(5)).state(),
        TaskState::Skipped(_)
    ));
}

#[test]
fn reconfiguring_workers_keeps_queued_work_and_task_history() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("reconfigure");
    let (queue, _rx) = collect_queue(1);
    fixture.write(&repo, "a.txt", "first\n");
    fixture.write(&repo, "b.txt", "second\n");
    let first = queue.submit(
        TaskKind::Stage {
            paths: vec!["a.txt".into()],
        },
        vec![repo.clone()],
    );
    let second = queue.submit(
        TaskKind::Stage {
            paths: vec!["b.txt".into()],
        },
        vec![repo.clone(), repo.clone()],
    );
    queue.reconfigure(Some(cli()), 3);
    assert_eq!(
        wait_finished(&queue, first, Duration::from_secs(5)).state(),
        TaskState::Success
    );
    let finished = wait_finished(&queue, second, Duration::from_secs(5));
    assert_eq!(finished.state(), TaskState::Success);
    assert_eq!(finished.subtasks.len(), 1);
    assert_eq!(read::full_status(&repo).unwrap().staged.len(), 2);
}
