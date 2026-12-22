//! Stage-5 tests (docs/plan/05): conflict reading/resolution, merge continue /
//! abort, hunk-level staging, worktrees and submodules.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::Fixture;
use elk_core::cli::GitCli;
use elk_core::model::TaskKind;
use elk_core::ops;
use elk_core::read::{self, DiffSide};
use elk_core::task::TaskQueue;

fn collect_queue() -> (
    TaskQueue,
    std::sync::mpsc::Receiver<elk_core::task::TaskEvent>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    (TaskQueue::new(GitCli::detect("").unwrap(), 1, tx), rx)
}

fn wait_finished(queue: &TaskQueue, id: u64) -> elk_core::model::Task {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let task = queue.task(id).unwrap();
        if task.finished_at.is_some() {
            return task;
        }
        assert!(std::time::Instant::now() < deadline, "task stuck: {task:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Repo with an in-progress merge conflict on file.txt.
fn conflicted_repo(fixture: &Fixture) -> PathBuf {
    let repo = fixture.init_repo("conflict");
    fixture.write(&repo, "file.txt", "base\n");
    fixture.commit(&repo, "base");
    fixture.git_in(&repo, &["checkout", "-q", "-b", "feature"]);
    fixture.write(&repo, "file.txt", "feature change\n");
    fixture.commit(&repo, "feature");
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    fixture.write(&repo, "file.txt", "main change\n");
    fixture.commit(&repo, "main");
    let (ok, _) = fixture.git_in_allow_fail(&repo, &["merge", "feature"]);
    assert!(!ok, "merge must conflict");
    repo
}

#[test]
fn conflict_files_expose_ours_and_theirs() {
    let fixture = Fixture::new();
    let repo = conflicted_repo(&fixture);

    let conflicts = read::conflict_files(&repo).unwrap();
    assert_eq!(conflicts.len(), 1);
    let file = &conflicts[0];
    assert_eq!(file.path, PathBuf::from("file.txt"));
    assert_eq!(file.ours.as_deref(), Some(b"main change\n".as_slice()));
    assert_eq!(file.theirs.as_deref(), Some(b"feature change\n".as_slice()));
    assert_eq!(file.base.as_deref(), Some(b"base\n".as_slice()));

    // The worktree file carries markers for the manual path.
    let worktree = std::fs::read_to_string(repo.join("file.txt")).unwrap();
    let blocks = elk_core::conflict::parse_conflict_markers(&worktree);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].ours, vec!["main change"]);
    assert_eq!(blocks[0].theirs, vec!["feature change"]);
}

#[test]
fn resolve_with_theirs_then_merge_continue() {
    let fixture = Fixture::new();
    let repo = conflicted_repo(&fixture);
    let (queue, _rx) = collect_queue();

    let id = queue.submit(
        TaskKind::ResolveTheirs {
            paths: vec![PathBuf::from("file.txt")],
        },
        vec![repo.clone()],
    );
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");
    // Conflict stages cleared and worktree content is theirs.
    assert!(read::conflict_files(&repo).unwrap().is_empty());
    assert_eq!(
        std::fs::read_to_string(repo.join("file.txt")).unwrap(),
        "feature change\n"
    );

    let id = queue.submit(TaskKind::ConflictContinue, vec![repo.clone()]);
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.state, elk_core::model::RepoState::Clean);
    assert_eq!(snapshot.counts.conflicted, 0);
    assert_eq!(
        snapshot.last_commit.unwrap().summary,
        "Merge branch 'feature'"
    );
}

#[test]
fn resolve_with_ours_and_abort_flow() {
    let fixture = Fixture::new();
    let repo = conflicted_repo(&fixture);
    let (queue, _rx) = collect_queue();

    // "Use ours" on the conflict file.
    let id = queue.submit(
        TaskKind::ResolveOurs {
            paths: vec![PathBuf::from("file.txt")],
        },
        vec![repo.clone()],
    );
    wait_finished(&queue, id);
    assert_eq!(
        std::fs::read_to_string(repo.join("file.txt")).unwrap(),
        "main change\n"
    );

    // Abort the merge entirely: back to main with no merge commit.
    let id = queue.submit(TaskKind::ConflictAbort, vec![repo.clone()]);
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.state, elk_core::model::RepoState::Clean);
    assert_eq!(snapshot.last_commit.unwrap().summary, "main");
}

#[test]
fn mark_resolved_accepts_manual_edits() {
    let fixture = Fixture::new();
    let repo = conflicted_repo(&fixture);
    let (queue, _rx) = collect_queue();

    // Manual resolution: rewrite the file without markers.
    std::fs::write(repo.join("file.txt"), "merged by hand\n").unwrap();
    let id = queue.submit(
        TaskKind::MarkResolved {
            paths: vec![PathBuf::from("file.txt")],
        },
        vec![repo.clone()],
    );
    wait_finished(&queue, id);
    assert!(read::conflict_files(&repo).unwrap().is_empty());

    let id = queue.submit(TaskKind::ConflictContinue, vec![repo.clone()]);
    wait_finished(&queue, id);
    assert_eq!(
        read::light_snapshot(&repo)
            .unwrap()
            .last_commit
            .unwrap()
            .summary,
        "Merge branch 'feature'"
    );
}

#[test]
fn hunk_level_staging_applies_selected_hunks() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("hunks");
    let mut content = String::new();
    for i in 0..40 {
        content.push_str(&format!("line {i}\n"));
    }
    fixture.write(&repo, "big.txt", &content);
    fixture.commit(&repo, "init");

    // Two separated edits -> two hunks.
    let mut edited = content.clone();
    edited = edited.replace("line 5\n", "line five\n");
    edited = edited.replace("line 30\n", "line thirty\n");
    fixture.write(&repo, "big.txt", &edited);

    let hunks =
        read::diff_hunks(&repo, std::path::Path::new("big.txt"), DiffSide::Unstaged).unwrap();
    assert_eq!(hunks.hunks.len(), 2, "two separated edits = two hunks");

    // Stage only the first hunk via git apply --cached.
    let patch = hunks.patch_of(&hunks.hunks[..1]);
    let (queue, _rx) = collect_queue();
    let id = queue.submit(
        TaskKind::StageHunks {
            patch,
            reverse: false,
        },
        vec![repo.clone()],
    );
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");

    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.staged.len(), 1, "partially staged");
    assert_eq!(status.unstaged.len(), 1, "second hunk still unstaged");
    let staged_diff =
        read::diff_file(&repo, std::path::Path::new("big.txt"), DiffSide::Staged).unwrap();
    assert!(staged_diff.text.contains("+line five"));
    assert!(!staged_diff.text.contains("+line thirty"));
    let unstaged_diff =
        read::diff_file(&repo, std::path::Path::new("big.txt"), DiffSide::Unstaged).unwrap();
    assert!(unstaged_diff.text.contains("+line thirty"));
    assert!(!unstaged_diff.text.contains("+line five"));

    // Reverse-apply the same hunk back out of the index.
    let hunks2 =
        read::diff_hunks(&repo, std::path::Path::new("big.txt"), DiffSide::Staged).unwrap();
    let patch2 = hunks2.full_text();
    let id = queue.submit(
        TaskKind::StageHunks {
            patch: patch2,
            reverse: true,
        },
        vec![repo.clone()],
    );
    wait_finished(&queue, id);
    let status = read::full_status(&repo).unwrap();
    assert!(status.staged.is_empty(), "index restored by reverse apply");
}

#[test]
fn worktree_list_add_remove() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("wt");
    fixture.write(&repo, "a.txt", "a\n");
    fixture.commit(&repo, "init");

    let (queue, _rx) = collect_queue();
    let wt_path = fixture.path("wt-feature");
    let id = queue.submit(
        TaskKind::WorktreeAdd {
            path: wt_path.clone(),
            branch: Some("feature".to_string()),
        },
        vec![repo.clone()],
    );
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");

    let worktrees = read::worktrees_snapshot(&repo).unwrap();
    assert_eq!(worktrees.len(), 2);
    assert!(worktrees[0].is_main);
    assert_eq!(
        worktrees[1].path,
        elk_core::config::normalize_path(&wt_path),
        "worktree paths are normalized"
    );
    assert_eq!(worktrees[1].branch.as_deref(), Some("feature"));

    let id = queue.submit(
        TaskKind::WorktreeRemove {
            path: wt_path.clone(),
        },
        vec![repo.clone()],
    );
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");
    assert_eq!(read::worktrees_snapshot(&repo).unwrap().len(), 1);
}

#[test]
fn submodule_update_and_status() {
    let fixture = Fixture::new();
    let lib = fixture.init_repo("lib");
    fixture.write(&lib, "lib.txt", "lib\n");
    fixture.commit(&lib, "lib init");

    let app = fixture.init_repo("app");
    fixture.write(&app, "app.txt", "app\n");
    fixture.commit(&app, "app init");
    // Local-path submodule clones need the file transport explicitly allowed
    // (git >= 2.38.1 security default); `-c` propagates to the child clone.
    fixture.git_in(
        &app,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            lib.to_str().unwrap(),
            "vendor/lib",
        ],
    );
    fixture.commit(&app, "add submodule");

    // Fresh clone: submodule uninitialized until update --init.
    let clone = fixture.path("app-clone");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            app.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    // The task runs plain git, so allow the file transport process-wide for
    // this test (only affects test-process git children).
    unsafe {
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "protocol.file.allow");
        std::env::set_var("GIT_CONFIG_VALUE_0", "always");
    }
    let subs = read::submodules_snapshot(&clone).unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].name, "vendor/lib");
    assert_eq!(subs[0].status, "uninitialized");

    let (queue, _rx) = collect_queue();
    let id = queue.submit(TaskKind::SubmoduleUpdate, vec![clone.clone()]);
    let task = wait_finished(&queue, id);
    assert_eq!(task.counts().success, 1, "{task:?}");
    let subs = read::submodules_snapshot(&clone).unwrap();
    assert_eq!(subs[0].status, "ok", "initialized and clean: {subs:?}");
}

#[test]
fn interactive_rebase_todo_lists_commits() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("todo");
    fixture.write(&repo, "a.txt", "1\n");
    fixture.commit(&repo, "first");
    fixture.write(&repo, "a.txt", "2\n");
    fixture.commit(&repo, "second");

    let history = read::history_page(&repo, 0, 500).unwrap();
    let todo = ops::interactive_rebase_todo(&history);
    assert!(todo.starts_with("pick "));
    assert!(todo.contains("second"));
    assert!(todo.lines().filter(|l| l.starts_with("pick ")).count() == 2);
    assert_eq!(
        ops::interactive_rebase_command("main"),
        "git rebase -i main"
    );
}

#[test]
fn gitignore_add_appends_patterns() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("ignore");
    std::fs::write(repo.join(".gitignore"), "target").unwrap();
    ops::gitignore_add(&repo, "*.log").unwrap();
    let content = std::fs::read_to_string(repo.join(".gitignore")).unwrap();
    assert_eq!(content, "target\n*.log\n");
}

#[test]
fn precheck_skips_merge_on_dirty() {
    // Covered by merge skip in task_test; assert ops-level precheck here.
    let err = ops::ref_op_precheck(true, None).unwrap_err();
    assert_eq!(err.key, "skip.dirty");
}
