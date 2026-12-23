//! History / references tests (docs/plan/05 阶段 4): revwalk pagination,
//! commit detail with per-file diffs, and the refs snapshot.

mod common;

use common::Fixture;
use elk_core::read::{self, DiffSide};

#[test]
fn history_is_topological_and_paginated() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("hist");
    // A linear spine of 8 commits...
    for i in 0..8 {
        fixture.write(&repo, "f.txt", &format!("v{i}\n"));
        fixture.commit(&repo, &format!("commit {i}"));
    }
    // ...plus a merged side branch.
    fixture.git_in(&repo, &["checkout", "-q", "-b", "side", "HEAD~3"]);
    fixture.write(&repo, "side.txt", "side\n");
    fixture.commit(&repo, "side work");
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    let (ok, _) = fixture.git_in_allow_fail(
        &repo,
        &["merge", "--no-ff", "-q", "side", "-m", "merge side"],
    );
    assert!(ok);

    // Page size 4 over 10 commits: 3 pages.
    let page1 = read::history_page(&repo, 0, 4).unwrap();
    let page2 = read::history_page(&repo, 4, 4).unwrap();
    let page3 = read::history_page(&repo, 8, 4).unwrap();
    assert_eq!(page1.len(), 4);
    assert_eq!(page2.len(), 4);
    assert_eq!(page3.len(), 2);

    // Newest first: the merge commit leads.
    assert_eq!(page1[0].summary, "merge side");
    assert_eq!(page1[0].parents.len(), 2, "merge has two parents");

    // Topological: every parent appears after its child across pages.
    let all: Vec<_> = page1
        .iter()
        .chain(page2.iter())
        .chain(page3.iter())
        .map(|c| (c.oid.clone(), c.parents.clone()))
        .collect();
    let position = |oid: &str| all.iter().position(|(o, _)| o == oid);
    for (oid, parents) in &all {
        for parent in parents {
            let (ci, pi) = (position(oid).unwrap(), position(parent).unwrap());
            assert!(ci < pi, "child {oid} must precede parent {parent}");
        }
    }

    // Side branch commit carries its decoration once merged branch is listed.
    let with_refs: Vec<_> = all
        .iter()
        .zip(page1.iter().chain(page2.iter()).chain(page3.iter()))
        .filter(|(_, c)| c.summary == "merge side")
        .map(|(_, c)| c.refs.clone())
        .collect();
    assert!(
        !with_refs[0].is_empty(),
        "merge commit is decorated (HEAD -> main)"
    );
}

#[test]
fn commit_detail_and_commit_diff() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("detail");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "first");
    fixture.write(&repo, "a.txt", "two\n");
    fixture.write(&repo, "b.txt", "new\n");
    fixture.commit(&repo, "second\n\nlong body");

    let history = read::history_page(&repo, 0, 10).unwrap();
    let oid = &history[0].oid;
    let detail = read::commit_detail(&repo, oid).unwrap();
    assert_eq!(detail.summary, "second");
    assert!(detail.message.contains("long body"));
    assert_eq!(detail.parents.len(), 1);
    let files: Vec<String> = detail
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().to_string())
        .collect();
    assert_eq!(files, vec!["a.txt", "b.txt"]);

    let diff = read::diff_commit_file(&repo, oid, std::path::Path::new("a.txt")).unwrap();
    assert!(diff.text.contains("+two"));
    assert!(diff.text.contains("-one"));
    assert!(diff.additions >= 1 && diff.deletions >= 1);

    // Root commit diff is against the empty tree.
    let root = &history[history.len() - 1];
    let root_diff =
        read::diff_commit_file(&repo, &root.oid, std::path::Path::new("a.txt")).unwrap();
    assert!(root_diff.text.contains("+one"));
}

#[test]
fn refs_snapshot_lists_everything() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("refs");
    fixture.write(&repo, "a.txt", "one\n");
    fixture.commit(&repo, "init");

    fixture.git_in(&repo, &["branch", "feature"]);
    fixture.git_in(&repo, &["tag", "v0.1"]);
    fixture.git_in(&repo, &["tag", "-a", "v0.2", "-m", "release two"]);
    let remote = fixture.init_remote("origin.git");
    fixture.git_in(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fixture.git_in(&repo, &["push", "-q", "-u", "origin", "main"]);
    fixture.git_in(&repo, &["fetch", "-q", "origin"]);

    fixture.write(&repo, "a.txt", "dirty\n");
    fixture.git_in(&repo, &["stash", "push", "-q", "-m", "wip stuff"]);

    let refs = read::refs_snapshot(&repo).unwrap();

    let local: Vec<&str> = refs
        .local_branches
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(local, vec!["feature", "main"]);
    let main = refs
        .local_branches
        .iter()
        .find(|b| b.name == "main")
        .unwrap();
    assert!(main.is_head);
    assert_eq!(main.summary, "init");

    assert!(
        refs.remote_branches
            .iter()
            .any(|b| b.name.starts_with("origin/"))
    );

    assert_eq!(refs.tags.len(), 2);
    let annotated = refs.tags.iter().find(|t| t.name == "v0.2").unwrap();
    assert!(annotated.annotated);
    assert!(
        annotated
            .message
            .as_deref()
            .unwrap()
            .contains("release two")
    );
    let light = refs.tags.iter().find(|t| t.name == "v0.1").unwrap();
    assert!(!light.annotated);

    assert_eq!(refs.remotes.len(), 1);
    assert_eq!(refs.remotes[0].name, "origin");

    assert_eq!(refs.stashes.len(), 1);
    assert!(refs.stashes[0].message.contains("wip stuff"));
}

#[test]
fn history_of_empty_repo_is_empty() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("empty");
    let page = read::history_page(&repo, 0, 500).unwrap();
    assert!(page.is_empty());
    let _ = DiffSide::Staged; // silence unused import when combined
}

#[test]
fn compare_refs_reports_ahead_behind_and_files() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("cmp");
    fixture.write(&repo, "shared.txt", "s\n");
    fixture.commit(&repo, "base");
    fixture.git_in(&repo, &["checkout", "-q", "-b", "feature"]);
    fixture.write(&repo, "feature-only.txt", "f\n");
    fixture.commit(&repo, "feature work");
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    fixture.write(&repo, "main-only.txt", "m\n");
    fixture.commit(&repo, "main work");

    // feature vs main: 1 commit each side.
    let cmp = read::compare_summary(&repo, "main", "feature").unwrap();
    assert_eq!(cmp.ahead, 1, "feature has one commit main lacks");
    assert_eq!(cmp.behind, 1, "main has one commit feature lacks");
    let files: Vec<String> = cmp
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().to_string())
        .collect();
    assert_eq!(files, vec!["feature-only.txt", "main-only.txt"]);

    // Per-file diff between the two refs.
    let diff = read::diff_compare_file(
        &repo,
        "main",
        "feature",
        std::path::Path::new("main-only.txt"),
    )
    .unwrap();
    assert!(diff.text.contains("-m"), "file exists only on main side");

    // Same ref compares clean.
    let cmp = read::compare_summary(&repo, "main", "main").unwrap();
    assert_eq!((cmp.ahead, cmp.behind), (0, 0));
    assert!(cmp.files.is_empty());
}

#[test]
fn file_history_pages_stay_on_the_requested_branch() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("file-history");
    fixture.write(&repo, "file.txt", "initial\n");
    fixture.commit(&repo, "initial");
    fixture.git_in(&repo, &["switch", "-c", "feature"]);
    fixture.write(&repo, "file.txt", "feature\n");
    fixture.commit(&repo, "feature file");
    fixture.write(&repo, "other.txt", "unrelated\n");
    fixture.commit(&repo, "unrelated file");
    fixture.git_in(&repo, &["switch", "main"]);
    fixture.write(&repo, "file.txt", "main\n");
    fixture.commit(&repo, "main file");

    let page =
        read::file_history_page(&repo, "feature", std::path::Path::new("file.txt"), 0, 1).unwrap();
    assert_eq!(page[0].summary, "feature file");
    let next =
        read::file_history_page(&repo, "feature", std::path::Path::new("file.txt"), 1, 1).unwrap();
    assert_eq!(next[0].summary, "initial");
}
