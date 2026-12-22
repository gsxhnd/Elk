//! Write operations through the real git CLI: stage / unstage / discard /
//! commit (with hooks) / amend / push (docs/plan/03 "命令行写操作",
//! docs/plan/01 acceptance: "暂存 → 提交 → 推送 全流程可用，hooks 正常触发").

mod common;

use std::path::Path;

use common::Fixture;
use elk_core::cli::{CancelToken, GitCli};
use elk_core::{ops, read};

fn cli() -> GitCli {
    GitCli::detect("").expect("git on PATH")
}

fn run_ok(cli: &GitCli, cmd: &elk_core::cli::GitCommand) {
    let mut log = Vec::new();
    let result = cli.run(cmd, &CancelToken::new(), &mut |l| log.push(l.text));
    assert!(
        result.is_ok(),
        "command {:?} failed: {:?}\nlog: {log:#?}",
        cmd.args,
        result.err()
    );
}

#[test]
fn stage_unstage_roundtrip() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("stage");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");
    let cli = cli();

    fixture.write(&repo, "a.txt", "two\n");
    run_ok(
        &cli,
        &ops::stage(&cli, &repo, &[Path::new("a.txt").to_path_buf()]),
    );
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.staged.len(), 1);
    assert!(status.unstaged.is_empty());

    run_ok(
        &cli,
        &ops::unstage(&cli, &repo, &[Path::new("a.txt").to_path_buf()]),
    );
    let status = read::full_status(&repo).unwrap();
    assert!(status.staged.is_empty());
    assert_eq!(status.unstaged.len(), 1);
}

#[test]
fn stage_all_and_discard() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("discard");
    fixture.write(&repo, "tracked.txt", "original\n");
    fixture.commit(&repo, "init");
    let cli = cli();

    fixture.write(&repo, "tracked.txt", "changed\n");
    fixture.write(&repo, "new.txt", "new\n");
    run_ok(&cli, &ops::stage_all(&repo));
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.staged.len(), 2);

    // Unstage everything, then discard tracked changes and clean untracked.
    run_ok(&cli, &ops::unstage(&cli, &repo, &[]));
    run_ok(
        &cli,
        &ops::discard_tracked(&cli, &repo, &[Path::new("tracked.txt").to_path_buf()]),
    );
    run_ok(
        &cli,
        &ops::discard_untracked(&cli, &repo, &[Path::new("new.txt").to_path_buf()]),
    );
    let status = read::full_status(&repo).unwrap();
    assert!(status.is_clean(), "worktree restored: {status:?}");
}

#[test]
fn commit_runs_hooks_and_push_updates_remote() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("commit");
    let remote = fixture.init_remote("origin.git");
    fixture.git_in(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");
    fixture.git_in(&repo, &["push", "-q", "-u", "origin", "main"]);
    let cli = cli();

    // pre-commit hook writes a marker: proof hooks are not bypassed.
    let hook = repo.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho ran > .hook-marker\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fixture.write(&repo, "b.txt", "bee\n");
    run_ok(&cli, &ops::stage_all(&repo));
    run_ok(&cli, &ops::commit(&repo, "add b\n\nbody line", false));

    assert!(
        repo.join(".hook-marker").exists(),
        "pre-commit hook must run on cli commit"
    );
    let snapshot = read::light_snapshot(&repo).unwrap();
    let commit = snapshot.last_commit.unwrap();
    assert_eq!(commit.summary, "add b");
    assert_eq!(snapshot.ahead, Some(1));

    // Push with upstream setup and verify divergence resets.
    run_ok(&cli, &ops::push(&repo, Some("main")));
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.ahead, Some(0));
    assert_eq!(snapshot.behind, Some(0));
}

#[test]
fn amend_keeps_or_rewrites_message() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("amend");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "first");
    let cli = cli();

    fixture.write(&repo, "b.txt", "bee\n");
    run_ok(&cli, &ops::stage_all(&repo));
    run_ok(&cli, &ops::commit(&repo, "", true)); // --amend --no-edit
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.last_commit.unwrap().summary, "first");

    run_ok(&cli, &ops::commit(&repo, "rewritten", true));
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.last_commit.unwrap().summary, "rewritten");
}

#[test]
fn commit_rejects_empty_message() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("empty-msg");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");
    let cli = cli();
    fixture.write(&repo, "a.txt", "two\n");
    run_ok(&cli, &ops::stage_all(&repo));
    let mut sink = |_| {};
    let result = cli.run(
        &ops::commit(&repo, "", false),
        &CancelToken::new(),
        &mut sink,
    );
    assert!(result.is_err(), "empty message must be rejected");
    // HEAD unchanged.
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.last_commit.unwrap().summary, "init");
}

#[test]
fn pull_ff_only_and_precheck() {
    let fixture = Fixture::new();
    let remote = fixture.init_remote("origin.git");
    let origin = fixture.init_repo("origin");
    fixture.git_in(
        &origin,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fixture.write(&origin, "a.txt", "one\n");
    fixture.commit(&origin, "init");
    fixture.git_in(&origin, &["push", "-q", "-u", "origin", "main"]);

    let clone = fixture.path("clone");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    fixture.git_in(&clone, &["config", "user.name", "Elk Test"]);
    fixture.git_in(&clone, &["config", "user.email", "elk@test.local"]);
    let cli = cli();

    // Remote advances.
    fixture.write(&origin, "b.txt", "bee\n");
    fixture.commit(&origin, "add b");
    fixture.git_in(&origin, &["push", "-q", "origin", "main"]);

    // Dirty clone: precheck refuses before running the command.
    fixture.write(&clone, "a.txt", "dirty\n");
    let snapshot = read::light_snapshot(&clone).unwrap();
    assert!(snapshot.counts.unstaged > 0);
    let err = ops::pull_precheck(true, None).unwrap_err();
    assert_eq!(err.key, "skip.dirty");

    // Clean clone: pull --ff-only lands the new commit.
    fixture.write(&clone, "a.txt", "one\n");
    run_ok(&cli, &ops::fetch_all(&clone));
    run_ok(&cli, &ops::pull_ff_only(&clone));
    let snapshot = read::light_snapshot(&clone).unwrap();
    assert_eq!(snapshot.behind, Some(0));
    assert_eq!(snapshot.last_commit.unwrap().summary, "add b");
}
